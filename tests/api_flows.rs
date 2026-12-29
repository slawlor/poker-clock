//! End-to-end API flow tests.
//!
//! Each test spawns the real binary on an ephemeral port with an in-memory
//! database and drives full tournament lifecycles over HTTP, asserting the
//! money and state at every step. These complement the unit tests, which
//! cover the pool/points math in isolation but cannot catch a broken
//! workflow (registration -> busts -> re-entry -> finalize -> CSV).
//!
//! The HTTP client is hand-rolled over `TcpStream` so the suite needs no
//! extra dependencies beyond serde_json (already a runtime dependency).

use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

// ---------------------------------------------------------------------------
// Server harness
// ---------------------------------------------------------------------------

struct Server {
    child: Child,
    port: u16,
    cookie: Option<String>,
}

impl Server {
    fn start(admin_pin: Option<&str>) -> Server {
        Self::start_args(admin_pin, &[])
    }

    /// Server with the optional credit module enabled (--credit).
    fn start_credit(admin_pin: Option<&str>) -> Server {
        Self::start_args(admin_pin, &["--credit"])
    }

    fn start_args(admin_pin: Option<&str>, extra_args: &[&str]) -> Server {
        let mut command = Command::new(env!("CARGO_BIN_EXE_poker-clock"));
        command
            .args([
                "--no-config",
                "--ephemeral",
                "--bind",
                "127.0.0.1",
                "--port",
                "0",
            ])
            .args(extra_args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // Scrub every env var the binary reads, so a developer/CI
        // environment cannot change what a test spawns (e.g. TLS=1
        // would turn this plain-HTTP harness into an HTTPS server).
        for key in [
            "ADMIN_PIN",
            "PORT",
            "BIND_ADDRESS",
            "DATABASE_PATH",
            "TLS",
            "TLS_CERT",
            "TLS_KEY",
            "TLS_DIR",
            "HTTP_PORT",
            "HTTP_ADMIN",
            "MDNS_NAME",
            "NO_MDNS",
            "CREDIT_ENABLED",
            "TOURNAMENTS_ENABLED",
            "CASH_ENABLED",
            "SEASONS_ENABLED",
            "CASTING_ENABLED",
            "POKER_CLOCK_CONFIG",
            "MDNS_ENABLED",
            "LOG_LEVEL",
            "LOG_FILE",
            "LOG_FORMAT",
            "RUST_LOG",
        ] {
            command.env_remove(key);
        }
        if let Some(pin) = admin_pin {
            command.env("ADMIN_PIN", pin);
        }
        let mut child = command.spawn().expect("spawn poker-clock");
        // First stdout line: "poker-clock listening on http://127.0.0.1:PORT ..."
        let stdout = child.stdout.take().expect("stdout piped");
        let mut lines = BufReader::new(stdout).lines();
        let first = lines
            .next()
            .expect("server prints a listening line")
            .expect("read listening line");
        let port: u16 = first
            .split("listening on http://127.0.0.1:")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|p| p.parse().ok())
            .unwrap_or_else(|| panic!("cannot parse port from: {first}"));
        // Drain remaining stdout so the pipe never blocks the server.
        std::thread::spawn(move || for _ in lines {});
        let server = Server {
            child,
            port,
            cookie: None,
        };
        // Poll to a deadline, tolerating connect/read failures: the
        // listening line is printed after bind but before serve, and
        // under parallel CI load startup can take far longer than a
        // fixed iteration count allows. A probe must never panic —
        // panicking on the first refused connection defeats polling.
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            if let Some((200, _, _)) = server.try_raw("GET", "/health", None, "application/json") {
                return server;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "server did not become healthy on port {port} within 30s"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    /// Raw HTTP request. Returns (status, headers, body bytes).
    fn raw(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        content_type: &str,
    ) -> (u16, HashMap<String, String>, Vec<u8>) {
        self.raw_headers(method, path, body, content_type, &[])
    }

    /// Non-panicking raw request for readiness polling: `None` on
    /// any connect/write/read/parse failure.
    fn try_raw(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        content_type: &str,
    ) -> Option<(u16, HashMap<String, String>, Vec<u8>)> {
        Self::try_raw_headers(
            self.port,
            self.cookie.as_deref(),
            method,
            path,
            body,
            content_type,
            &[],
        )
    }

    /// Raw HTTP request with extra headers (a `Host` entry overrides
    /// the default). Returns (status, headers, body bytes).
    fn raw_headers(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        content_type: &str,
        extra: &[(&str, &str)],
    ) -> (u16, HashMap<String, String>, Vec<u8>) {
        Self::try_raw_headers(
            self.port,
            self.cookie.as_deref(),
            method,
            path,
            body,
            content_type,
            extra,
        )
        .unwrap_or_else(|| panic!("{method} {path} on port {} failed", self.port))
    }

    fn try_raw_headers(
        port: u16,
        cookie: Option<&str>,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        content_type: &str,
        extra: &[(&str, &str)],
    ) -> Option<(u16, HashMap<String, String>, Vec<u8>)> {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .ok()?;
        let host = extra
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("host"))
            .map(|(_, value)| *value)
            .unwrap_or("127.0.0.1");
        let mut request =
            format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
        for (name, value) in extra {
            if !name.eq_ignore_ascii_case("host") {
                request.push_str(&format!("{name}: {value}\r\n"));
            }
        }
        if let Some(cookie) = cookie {
            request.push_str(&format!("Cookie: {cookie}\r\n"));
        }
        if let Some(body) = body {
            request.push_str(&format!(
                "Content-Type: {content_type}\r\nContent-Length: {}\r\n",
                body.len()
            ));
        }
        request.push_str("\r\n");
        // Send headers and body together. An early response can otherwise
        // close the connection between writes on endpoints that need no body.
        let mut bytes = request.into_bytes();
        bytes.extend_from_slice(body.unwrap_or_default());
        stream.write_all(&bytes).ok()?;
        let mut response = Vec::new();
        stream.read_to_end(&mut response).ok()?;
        let split = response.windows(4).position(|w| w == b"\r\n\r\n")?;
        let head = String::from_utf8_lossy(&response[..split]).into_owned();
        let mut body = response[split + 4..].to_vec();
        let mut lines = head.lines();
        let status: u16 = lines
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse().ok())?;
        let mut headers = HashMap::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                headers.insert(name.trim().to_lowercase(), value.trim().to_string());
            }
        }
        if headers
            .get("transfer-encoding")
            .is_some_and(|v| v.contains("chunked"))
        {
            body = decode_chunked(&body);
        }
        Some((status, headers, body))
    }

    fn json(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let bytes = body.map(|b| serde_json::to_vec(&b).unwrap());
        let (status, _, body) = self.raw(method, path, bytes.as_deref(), "application/json");
        let value = if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&body)
                .unwrap_or_else(|_| panic!("{method} {path} -> {status}: non-JSON body"))
        };
        (status, value)
    }

    fn get(&self, path: &str) -> Value {
        let (status, value) = self.json("GET", path, None);
        assert_eq!(status, 200, "GET {path}: {value}");
        value
    }

    fn post(&self, path: &str, body: Value) -> Value {
        let (status, value) = self.json("POST", path, Some(body));
        assert_eq!(status, 200, "POST {path}: {value}");
        value
    }

    // -- Domain helpers -----------------------------------------------------

    fn add_players(&self, names: &[&str]) -> Vec<i64> {
        names
            .iter()
            .map(|name| {
                let player = self.post("/api/players", json!({ "name": name }));
                player["player"]["id"].as_i64().unwrap()
            })
            .collect()
    }

    fn profile_id(&self, name: &str) -> i64 {
        let profiles = self.get("/api/profiles");
        profiles["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == name)
            .unwrap_or_else(|| panic!("seed profile {name:?} exists"))["id"]
            .as_i64()
            .unwrap()
    }

    /// Create a tournament from a seed profile, register players, start clock.
    fn start_tournament(&self, profile_name: &str, players: &[i64], season_id: Option<i64>) -> i64 {
        let mut body = json!({
            "profile_id": self.profile_id(profile_name),
            "name": format!("{profile_name} (test)"),
        });
        if let Some(season_id) = season_id {
            body["season_id"] = json!(season_id);
        }
        let created = self.post("/api/tournaments", body);
        let tid = created["tournament"]["id"].as_i64().unwrap();
        for player_id in players {
            self.post(
                &format!("/api/tournaments/{tid}/register"),
                json!({ "player_id": player_id }),
            );
        }
        self.clock(tid, json!({ "action": "start" }));
        tid
    }

    fn state(&self, tid: i64) -> Value {
        self.get(&format!("/api/tournaments/{tid}/state"))
    }

    fn clock(&self, tid: i64, body: Value) -> Value {
        self.post(&format!("/api/tournaments/{tid}/clock"), body)
    }

    fn bust(&self, tid: i64, player_id: i64, eliminated_by: i64) {
        self.post(
            &format!("/api/tournaments/{tid}/bust"),
            json!({ "player_id": player_id, "eliminated_by_player_id": eliminated_by }),
        );
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn decode_chunked(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = body;
    loop {
        let line_end = rest
            .windows(2)
            .position(|w| w == b"\r\n")
            .expect("chunk size");
        let size =
            usize::from_str_radix(std::str::from_utf8(&rest[..line_end]).unwrap().trim(), 16)
                .expect("chunk size hex");
        rest = &rest[line_end + 2..];
        if size == 0 {
            return out;
        }
        out.extend_from_slice(&rest[..size]);
        rest = &rest[size + 2..];
    }
}

fn player(state: &Value, player_id: i64) -> Value {
    state["players"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["player_id"] == player_id)
        .unwrap_or_else(|| panic!("player {player_id} in state"))
        .clone()
}

fn cents(value: &Value) -> i64 {
    value.as_i64().expect("integer cents")
}

/// One player's row in the event-credit overview.
fn event_credit_row(ledger: &Value, player_id: i64) -> Value {
    ledger["players"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["player_id"] == player_id)
        .unwrap_or_else(|| panic!("player {player_id} in event-credit overview: {ledger}"))
        .clone()
}

/// Create an event-credit tournament ($5 per funded entry),
/// register the players and start the clock. Accruals are
/// pending until the tournament is finalized.
fn start_event_credit(server: &Server, players: &[i64]) -> i64 {
    server.start_tournament("NLHE $100 Event Credit", players, None)
}

/// Bust everyone but the winner and finalize, vesting the
/// tournament's pending event credit.
fn finish_tournament(server: &Server, tid: i64, winner: i64, others: &[i64]) {
    for player_id in others {
        server.bust(tid, *player_id, winner);
    }
    let done = server.post(&format!("/api/tournaments/{tid}/finalize"), json!({}));
    assert_eq!(done["status"], "finished");
}

// ---------------------------------------------------------------------------
// Flows
// ---------------------------------------------------------------------------

#[test]
fn standard_bounty_tournament_lifecycle() {
    let server = Server::start(None);
    let season = server.post("/api/seasons", json!({ "name": "2027 Season" }));
    let season_id = season["season"]["id"].as_i64().unwrap();
    let players = server.add_players(&["Ann", "Ben", "Cat", "Dan", "Eli", "Fay", "Gil", "Hal"]);
    let (ann, hal) = (players[0], players[7]);

    // NLHE $100 Bounty: $70 prize + $25 bounty + $5 promo per entry.
    let tid = server.start_tournament("NLHE $100 Bounty", &players, Some(season_id));
    let state = server.state(tid);
    assert_eq!(state["status"], "running");
    assert_eq!(cents(&state["prize_pool_cents"]), 56_000);
    assert_eq!(cents(&state["bounty_pool_cents"]), 20_000);
    assert_eq!(cents(&state["promo_pool_cents"]), 4_000);
    assert_eq!(state["players_remaining"], 8);
    assert_eq!(state["reentry_open"], true);

    // Bust Hal (Ann collects the $25 bounty), then Hal re-enters.
    server.bust(tid, hal, ann);
    let state = server.state(tid);
    assert_eq!(state["players_remaining"], 7);
    assert_eq!(cents(&player(&state, ann)["bounty_cents"]), 2_500);
    assert_eq!(player(&state, hal)["finish_position"], 8);

    server.post(
        &format!("/api/tournaments/{tid}/entries"),
        json!({ "player_id": hal, "kind": "reentry" }),
    );
    let state = server.state(tid);
    assert_eq!(state["players_remaining"], 8);
    assert_eq!(state["total_entries"], 9);
    assert_eq!(cents(&state["prize_pool_cents"]), 63_000);
    assert_eq!(cents(&state["bounty_pool_cents"]), 22_500);
    assert_eq!(cents(&state["promo_pool_cents"]), 4_500);
    assert_eq!(player(&state, hal)["finish_position"], Value::Null);
    assert_eq!(cents(&player(&state, hal)["spent_cents"]), 20_000);

    // Clock: pause, resume, advance a level.
    let state = server.clock(tid, json!({ "action": "pause" }));
    assert_eq!(state["status"], "paused");
    let state = server.clock(tid, json!({ "action": "resume" }));
    assert_eq!(state["status"], "running");
    let state = server.clock(tid, json!({ "action": "next_level" }));
    assert_eq!(state["current_play_level"], 2);

    // Jump past the re-entry window (through play level 7): a late
    // re-entry is rejected with 409.
    let state = server.clock(tid, json!({ "action": "set_level", "level": 10 }));
    assert_eq!(state["current_play_level"], 8);
    assert_eq!(state["reentry_open"], false);
    server.bust(tid, hal, ann);
    let (status, error) = server.json(
        "POST",
        &format!("/api/tournaments/{tid}/entries"),
        Some(json!({ "player_id": hal, "kind": "reentry" })),
    );
    assert_eq!(status, 409, "{error}");

    // Ann busts everyone else and wins.
    for &player_id in &players[1..7] {
        server.bust(tid, player_id, ann);
    }
    let state = server.state(tid);
    assert_eq!(state["players_remaining"], 1);

    let state = server.post(&format!("/api/tournaments/{tid}/finalize"), json!({}));
    assert_eq!(state["status"], "finished");
    let payouts: i64 = state["players"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| cents(&p["payout_cents"]))
        .sum();
    assert_eq!(payouts, 63_000, "payouts exhaust the prize pool");
    let bounties: i64 = state["players"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| cents(&p["bounty_cents"]))
        .sum();
    // The whole bounty pool pays out: the winner also collects their
    // own head, so no bounty money is left unaccounted.
    assert_eq!(bounties, 22_500);
    let winner = player(&state, ann);
    assert_eq!(winner["finish_position"], 1);
    assert_eq!(cents(&winner["payout_cents"]), 31_500);
    assert_eq!(winner["bounties_won"], 8);
    assert_eq!(cents(&winner["bounty_cents"]), 22_500);
    assert_eq!(winner["points"].as_f64().unwrap(), 31.0);
    assert!(player(&state, players[1])["points"].as_f64().unwrap() < 31.0);

    // Results CSV matches the final state.
    let (status, headers, body) = server.raw(
        "GET",
        &format!("/api/tournaments/{tid}/results.csv"),
        None,
        "text/csv",
    );
    assert_eq!(status, 200);
    assert!(headers["content-type"].starts_with("text/csv"));
    let csv = String::from_utf8(body).unwrap();
    let mut lines = csv.lines();
    assert_eq!(
        lines.next().unwrap(),
        "\u{feff}finish,player,entries,spent,prize,bounties_won,bounty_amount,points,net"
    );
    assert_eq!(
        lines.next().unwrap(),
        "1,Ann,1,100.00,315.00,8,225.00,31,440.00"
    );
    assert_eq!(csv.lines().count(), 9, "header + 8 players");

    // Season standings reflect the result.
    let standings = server.get(&format!("/api/seasons/{season_id}/standings"));
    let top = &standings["standings"][0];
    assert_eq!(top["name"], "Ann");
    assert_eq!(top["wins"], 1);
    assert_eq!(top["points"].as_f64().unwrap(), 31.0);
    assert_eq!(cents(&top["net_cents"]), 44_000);
}

#[test]
fn christmas_pko_surrender_and_mystery_rejection() {
    let server = Server::start(None);
    let players = server.add_players(&["Ann", "Ben", "Cat", "Dan"]);
    let (ann, ben, cat, dan) = (players[0], players[1], players[2], players[3]);

    // Christmas Progressive Bounty: $37 prize + $24 PKO head + $39 promo.
    let tid = server.start_tournament("Christmas Progressive Bounty", &players, None);
    let state = server.state(tid);
    assert_eq!(cents(&state["prize_pool_cents"]), 14_800);
    assert_eq!(cents(&state["bounty_pool_cents"]), 9_600);
    assert_eq!(cents(&state["promo_pool_cents"]), 15_600);

    // PKO: Ann busts Dan — half his $24 head in cash, half onto her head.
    server.bust(tid, dan, ann);
    let state = server.state(tid);
    let ann_state = player(&state, ann);
    assert_eq!(cents(&ann_state["bounty_cents"]), 1_200);
    assert_eq!(cents(&ann_state["head_cents"]), 3_600);

    // Ben surrenders in the window: fresh stack, another entry in the
    // pools, and his $24 head moves to the prize pool (the seeded
    // profile's default surrender disposition).
    server.post(
        &format!("/api/tournaments/{tid}/entries"),
        json!({ "player_id": ben, "kind": "surrender" }),
    );
    let state = server.state(tid);
    assert_eq!(state["total_entries"], 5);
    assert_eq!(state["surrenders"], 1);
    assert_eq!(cents(&state["prize_pool_cents"]), 20_900);
    assert_eq!(cents(&state["bounty_pool_cents"]), 9_600);
    assert_eq!(cents(&state["promo_pool_cents"]), 19_500);
    let ben_state = player(&state, ben);
    assert_eq!(ben_state["entries"], 2);
    assert_eq!(cents(&ben_state["spent_cents"]), 20_000);
    assert_eq!(ben_state["chip_count"], 25_000);

    // Ann surrenders her grown head: it resets to the $24 base, and the
    // surrendered $36 head joins Ben's in the prize pool.
    server.post(
        &format!("/api/tournaments/{tid}/entries"),
        json!({ "player_id": ann, "kind": "surrender" }),
    );
    let state = server.state(tid);
    assert_eq!(cents(&player(&state, ann)["head_cents"]), 2_400);
    assert_eq!(
        cents(&player(&state, ann)["bounty_cents"]),
        1_200,
        "cash kept"
    );
    assert_eq!(cents(&state["surrendered_bounty_cents"]), 6_000);
    assert_eq!(cents(&state["prize_pool_cents"]), 28_200);
    assert_eq!(cents(&state["bounty_pool_cents"]), 8_400);

    // Outside the window, surrender is rejected.
    server.clock(tid, json!({ "action": "set_level", "level": 10 }));
    let (status, error) = server.json(
        "POST",
        &format!("/api/tournaments/{tid}/entries"),
        Some(json!({ "player_id": cat, "kind": "surrender" })),
    );
    assert_eq!(status, 409, "{error}");

    // Mystery bounties: surrender would strand an envelope, so it is refused.
    let bounty_profile = server.get(&format!(
        "/api/profiles/{}",
        server.profile_id("NLHE $100 Bounty")
    ));
    let mut mystery = bounty_profile["profile"].clone();
    mystery["name"] = json!("Mystery Test");
    mystery["options"]["mystery"] = json!(true);
    mystery["options"]["mystery_prizes_cents"] = json!([1000, 4000]);
    let created = server.post("/api/profiles", mystery);
    let mystery_profile_id = created["profile"]["id"].as_i64().unwrap();
    let created = server.post(
        "/api/tournaments",
        json!({ "profile_id": mystery_profile_id, "name": "Mystery (test)" }),
    );
    let mtid = created["tournament"]["id"].as_i64().unwrap();
    for &player_id in &players[..3] {
        server.post(
            &format!("/api/tournaments/{mtid}/register"),
            json!({ "player_id": player_id }),
        );
    }
    server.clock(mtid, json!({ "action": "start" }));
    let (status, error) = server.json(
        "POST",
        &format!("/api/tournaments/{mtid}/entries"),
        Some(json!({ "player_id": ann, "kind": "surrender" })),
    );
    assert_eq!(status, 409, "{error}");
}

#[test]
fn hand_for_hand_freezes_clock() {
    let server = Server::start(None);
    let players = server.add_players(&["Ann", "Ben", "Cat", "Dan"]);
    let tid = server.start_tournament("NLHE $100 Re-Entry", &players, None);

    let state = server.clock(tid, json!({ "action": "hand_for_hand_on" }));
    assert_eq!(state["hand_for_hand"], true);
    assert_eq!(state["status"], "paused");
    let frozen = state["seconds_remaining"].as_i64().unwrap();

    std::thread::sleep(Duration::from_millis(1_200));
    let state = server.state(tid);
    assert_eq!(
        state["seconds_remaining"].as_i64().unwrap(),
        frozen,
        "timer stays frozen during hand-for-hand"
    );

    let state = server.clock(tid, json!({ "action": "next_hand" }));
    assert_eq!(state["h4h_hands"], 1);
    assert_eq!(state["seconds_remaining"].as_i64().unwrap(), frozen);

    // Resume is blocked while hand-for-hand is on.
    let (status, error) = server.json(
        "POST",
        &format!("/api/tournaments/{tid}/clock"),
        Some(json!({ "action": "resume" })),
    );
    assert_eq!(status, 409, "{error}");

    // Turning it off resumes the clock (it was running when enabled).
    let state = server.clock(tid, json!({ "action": "hand_for_hand_off" }));
    assert_eq!(state["hand_for_hand"], false);
    assert_eq!(state["status"], "running");
    assert_eq!(state["h4h_hands"], 1);
}

#[test]
fn chip_counts_and_icm_deal() {
    let server = Server::start(None);
    let players = server.add_players(&["Ann", "Ben", "Cat", "Dan"]);
    let (ann, ben, cat, dan) = (players[0], players[1], players[2], players[3]);

    let tid = server.start_tournament("NLHE $100 Re-Entry", &players, None);
    server.bust(tid, dan, ann);
    server.post(
        &format!("/api/tournaments/{tid}/chip_counts"),
        json!({ "counts": [
            { "player_id": ann, "chips": 50_000 },
            { "player_id": ben, "chips": 30_000 },
            { "player_id": cat, "chips": 20_000 },
        ]}),
    );
    let state = server.state(tid);
    assert_eq!(state["counted_players"], 3);
    assert_eq!(state["counted_chips"], 100_000);
    assert_eq!(cents(&state["prize_pool_cents"]), 38_000);

    let deal = server.get(&format!("/api/tournaments/{tid}/deal"));
    assert_eq!(deal["can_apply"], true);
    assert_eq!(cents(&deal["remaining_pool_cents"]), 38_000);
    let icm: Vec<i64> = deal["players"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| cents(&p["icm_cents"]))
        .collect();
    assert_eq!(icm.iter().sum::<i64>(), 38_000, "ICM exhausts the pool");
    // Chip leader gets the most, but less than the $247 first prize.
    assert_eq!(icm, vec![16_900, 12_400, 8_700]);

    // Another operator moves chips without changing their sum.
    server.post(&format!("/api/tournaments/{tid}/chip_counts"),json!({"counts":[
        {"player_id":ann,"chips":30000},{"player_id":ben,"chips":50000},{"player_id":cat,"chips":20000}
    ]}));
    let apply = format!("/api/tournaments/{tid}/deal/apply");
    for request in [
        json!({"method":"icm"}),
        json!({"method":"icm","proposal_id":deal["proposal_id"]}),
    ] {
        assert_eq!(server.json("POST", &apply, Some(request)).0, 409);
    }
    server.post(&format!("/api/tournaments/{tid}/chip_counts"),json!({"counts":[
        {"player_id":ann,"chips":50000},{"player_id":ben,"chips":30000},{"player_id":cat,"chips":20000}
    ]}));
    // Applying finalizes with positions by chip count.
    let state = server.post(
        &format!("/api/tournaments/{tid}/deal/apply"),
        json!({ "method": "icm", "proposal_id":deal["proposal_id"] }),
    );
    assert_eq!(state["status"], "finished");
    assert_eq!(state["places_paid"], 3);
    assert_eq!(
        state["payouts"],
        json!([{"place":1,"amount_cents":16900},{"place":2,"amount_cents":12400},{"place":3,"amount_cents":8700}])
    );
    for (player_id, finish, payout) in [(ann, 1, 16_900), (ben, 2, 12_400), (cat, 3, 8_700)] {
        let p = player(&state, player_id);
        assert_eq!(p["finish_position"], finish);
        assert_eq!(cents(&p["payout_cents"]), payout);
    }
    assert_eq!(player(&state, dan)["finish_position"], 4);

    // PKO: calculator only — applying is refused.
    let tid = server.start_tournament("Christmas Progressive Bounty", &players[..3], None);
    server.post(
        &format!("/api/tournaments/{tid}/chip_counts"),
        json!({ "counts": [
            { "player_id": ann, "chips": 40_000 },
            { "player_id": ben, "chips": 20_000 },
            { "player_id": cat, "chips": 15_000 },
        ]}),
    );
    let deal = server.get(&format!("/api/tournaments/{tid}/deal"));
    assert_eq!(deal["can_apply"], false);
    assert_eq!(deal["bounties_excluded"], true);
    let (status, error) = server.json(
        "POST",
        &format!("/api/tournaments/{tid}/deal/apply"),
        Some(json!({ "method": "icm" })),
    );
    assert_eq!(status, 409, "{error}");
    assert_eq!(
        server.state(tid)["status"],
        "running",
        "tournament untouched"
    );
}

#[test]
fn logo_upload_serve_replace_remove_and_export_import() {
    let server = Server::start(None);
    // 1x1 transparent PNG.
    let png: Vec<u8> = [
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60,
        0x00, 0x00, 0x00, 0x02, 0x00, 0x01, 0xe2, 0x21, 0xbc, 0x33, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ]
    .to_vec();

    assert_eq!(server.get("/api/branding")["has_logo"], false);
    let (status, _, _) = server.raw("GET", "/api/branding/logo", None, "image/png");
    assert_eq!(status, 404);

    let (status, _, body) = server.raw("POST", "/api/branding/logo", Some(&png), "image/png");
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let (status, headers, body) = server.raw("GET", "/api/branding/logo", None, "image/png");
    assert_eq!(status, 200);
    assert_eq!(headers["content-type"], "image/png");
    assert!(headers.contains_key("etag"), "ETag served: {headers:?}");
    assert_eq!(body, png);

    // Invalid content is rejected by sniffing, whatever the header claims.
    let (status, _, _) = server.raw(
        "POST",
        "/api/branding/logo",
        Some(b"not an image"),
        "image/png",
    );
    assert_eq!(status, 400);
    assert_eq!(server.get("/api/branding")["content_type"], "image/png");

    // Replace with an SVG.
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"#;
    let (status, _, _) = server.raw("POST", "/api/branding/logo", Some(svg), "image/svg+xml");
    assert_eq!(status, 200);
    let (status, headers, body) = server.raw("GET", "/api/branding/logo", None, "image/svg+xml");
    assert_eq!(status, 200);
    assert_eq!(headers["content-type"], "image/svg+xml");
    assert_eq!(body, svg.to_vec());

    // Export carries the logo; removing then re-importing restores it.
    let export = server.get("/api/data/export?scope=all");
    assert_eq!(export["branding"]["content_type"], "image/svg+xml");
    assert!(!export["branding"]["data_base64"]
        .as_str()
        .unwrap()
        .is_empty());
    let (status, _) = server.json("POST", "/api/data/import?apply=false", Some(export.clone()));
    assert_eq!(status, 200, "import preview");

    let (status, _, _) = server.raw("DELETE", "/api/branding/logo", None, "application/json");
    assert_eq!(status, 200);
    assert_eq!(server.get("/api/branding")["has_logo"], false);
    let (status, _, _) = server.raw("GET", "/api/branding/logo", None, "image/svg+xml");
    assert_eq!(status, 404);

    let (status, _) = server.json("POST", "/api/data/import?apply=true", Some(export));
    assert_eq!(status, 200, "import apply");
    let branding = server.get("/api/branding");
    assert_eq!(branding["has_logo"], true);
    assert_eq!(branding["content_type"], "image/svg+xml");
}

#[test]
fn custom_sounds_upload_assign_serve_export_delete_and_auth() {
    // Minimal MP3: ID3 tag + frame header + padding.
    let mut mp3 = b"ID3\x04\x00\x00\x00\x00\x00\x00".to_vec();
    mp3.extend([0xFF, 0xFB, 0x90, 0x00]);
    mp3.resize(512, 0);

    let mut server = Server::start(Some("4242"));
    // Library listing and mutations are admin-only; serving is
    // public because clock screens are.
    let (status, _, _) = server.raw("GET", "/api/sounds", None, "application/json");
    assert_eq!(status, 401, "sound list requires admin");
    let (status, _, _) = server.raw(
        "POST",
        "/api/sounds?name=Air%20horn",
        Some(&mp3),
        "audio/mpeg",
    );
    assert_eq!(status, 401, "sound upload requires admin");
    let (status, _, _) = server.raw("DELETE", "/api/sounds/1", None, "application/json");
    assert_eq!(status, 401, "sound delete requires admin");
    let (status, headers, _) = server.raw("GET", "/admin/sounds", None, "text/html");
    assert_eq!(status, 303, "sounds page redirects to login");
    // Copy endpoints are admin-only mutations too.
    let (status, _) = server.json("POST", "/api/tournaments/1/duplicate", Some(json!({})));
    assert_eq!(status, 401, "tournament copy requires admin");
    let (status, _) = server.json("POST", "/api/profiles/1/duplicate", Some(json!({})));
    assert_eq!(status, 401, "profile copy requires admin");
    assert!(headers["location"].ends_with("/admin/login"));

    // Log in and upload.
    let (status, headers, _) = server.raw(
        "POST",
        "/admin/login",
        Some(br#"{"pin":"4242"}"#),
        "application/json",
    );
    assert_eq!(status, 200);
    server.cookie = Some(headers["set-cookie"].split(';').next().unwrap().to_string());
    let (status, _, body) = server.raw(
        "POST",
        "/api/sounds?name=Air%20horn",
        Some(&mp3),
        "audio/mpeg",
    );
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let uploaded: Value = serde_json::from_slice(&body).unwrap();
    let sound_id = uploaded["sound"]["id"].as_i64().unwrap();
    assert_eq!(uploaded["sound"]["content_type"], "audio/mpeg");
    // Claimed type does not save a non-audio file.
    let (status, _, _) = server.raw(
        "POST",
        "/api/sounds?name=Fake",
        Some(b"not audio at all"),
        "audio/mpeg",
    );
    assert_eq!(status, 400, "sniffing rejects non-audio");
    let list = server.get("/api/sounds");
    assert_eq!(list["sounds"].as_array().unwrap().len(), 1);
    assert_eq!(list["sounds"][0]["name"], "Air horn");

    // Assign it and confirm the clock state carries the assignment.
    let created = server.post(
        "/api/tournaments",
        json!({ "profile_id": 1, "options": {
            "sounds": { "level_change": sound_id, "winner": sound_id },
            "sound_voice_mode": "sound_only" } }),
    );
    let tid = created["tournament"]["id"].as_i64().unwrap();
    let state = server.state(tid);
    assert_eq!(state["options"]["sounds"]["level_change"], sound_id);
    // Legacy sound_only migrated to per-event custom modes.
    assert_eq!(state["options"]["sound_modes"]["level_change"], "custom");
    assert_eq!(state["options"]["sound_modes"]["winner"], "custom");
    assert_eq!(state["options"]["sound_modes"]["bubble"], "tone_voice");
    assert!(state["options"].get("sound_voice_mode").is_none());

    // Copying the tournament duplicates settings/options into a
    // fresh scheduled tournament; copying a profile duplicates it.
    let copied = server.post(&format!("/api/tournaments/{tid}/duplicate"), json!({}));
    let copy_id = copied["tournament"]["id"].as_i64().unwrap();
    assert_ne!(copy_id, tid);
    assert!(copied["tournament"]["name"]
        .as_str()
        .unwrap()
        .ends_with(" (copy)"));
    assert_eq!(copied["tournament"]["status"], "scheduled");
    let copy_state = server.state(copy_id);
    assert_eq!(copy_state["total_entries"], 0);
    assert_eq!(copy_state["players"].as_array().unwrap().len(), 0);
    assert_eq!(copy_state["options"]["sounds"]["winner"], sound_id);
    assert_eq!(copy_state["options"]["sound_modes"]["winner"], "custom");
    let copied_profile = server.post("/api/profiles/1/duplicate", json!({}));
    assert!(copied_profile["profile"]["name"]
        .as_str()
        .unwrap()
        .ends_with(" (copy)"));

    // Public serving with range support, no cookie needed.
    server.cookie = None;
    let (status, headers, body) = server.raw(
        "GET",
        &format!("/api/sounds/{sound_id}"),
        None,
        "audio/mpeg",
    );
    assert_eq!(status, 200, "sound serving is public");
    assert_eq!(headers["content-type"], "audio/mpeg");
    assert_eq!(headers["accept-ranges"], "bytes");
    assert_eq!(body, mp3);
    let (status, headers, body) = server.raw_headers(
        "GET",
        &format!("/api/sounds/{sound_id}"),
        None,
        "audio/mpeg",
        &[("Range", "bytes=100-199")],
    );
    assert_eq!(status, 206);
    assert_eq!(headers["content-range"], "bytes 100-199/512");
    assert_eq!(body, mp3[100..200]);

    // Export carries the referenced sound; delete unassigns it.
    let (status, headers, _) = server.raw(
        "POST",
        "/admin/login",
        Some(br#"{"pin":"4242"}"#),
        "application/json",
    );
    assert_eq!(status, 200);
    server.cookie = Some(headers["set-cookie"].split(';').next().unwrap().to_string());
    let export = server.get(&format!("/api/data/export?scope=tournaments&id={tid}"));
    assert_eq!(export["sounds"].as_array().unwrap().len(), 1);
    assert_eq!(export["sounds"][0]["name"], "Air horn");
    let (status, _, body) = server.raw(
        "DELETE",
        &format!("/api/sounds/{sound_id}"),
        None,
        "application/json",
    );
    assert_eq!(status, 200);
    let deleted: Value = serde_json::from_slice(&body).unwrap();
    // Two assignments on the original tournament, two on its copy.
    assert_eq!(deleted["unassigned"], 4);
    assert_eq!(
        server.state(tid)["options"]["sounds"]["level_change"],
        Value::Null
    );
    let (status, _, _) = server.raw(
        "GET",
        &format!("/api/sounds/{sound_id}"),
        None,
        "audio/mpeg",
    );
    assert_eq!(status, 404);
    // Importing the export restores the sound to the library
    // (the tournament itself matches and is skipped, so its
    // unassigned state stands; assignment remapping on a fresh
    // install is covered by the transfer unit tests).
    let (status, report) = server.json("POST", "/api/data/import?apply=true", Some(export));
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["sounds"]["added"], 1);
    let list = server.get("/api/sounds");
    assert_eq!(list["sounds"].as_array().unwrap().len(), 1);
    assert_eq!(list["sounds"][0]["name"], "Air horn");
}

#[test]
fn structure_planner_suggests_chips_stack_and_levels() {
    let server = Server::start(None);
    let plan = server.post(
        "/api/structure/plan",
        json!({
            "entries": 20,
            "extra_entries": 5,
            "target_minutes": 300,
            "suggest_chips": true,
            "chips": [
                { "value": 0, "color": "", "inventory": 100 },
                { "value": 0, "color": "", "inventory": null }
            ]
        }),
    );
    let values: Vec<i64> = plan["chips"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| cents(&c["value"]))
        .collect();
    assert_eq!(values, vec![25, 100, 500, 1000, 5000]);
    assert_eq!(cents(&plan["starting_stack"]), 25_000);
    assert_eq!(cents(&plan["total_stacks"]), 25);
    let breakdown_sum: i64 = plan["chips"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| cents(&c["value"]) * cents(&c["per_player"]))
        .sum();
    assert_eq!(breakdown_sum, 25_000);
    assert!(cents(&plan["chips"][0]["shortfall"]) > 0);
    assert!(!plan["levels"].as_array().unwrap().is_empty());
    assert!((cents(&plan["total_minutes"]) - 300).abs() <= cents(&plan["level_minutes"]));

    // Hostile input is a clean 400, not a hang or panic.
    let (status, _) = server.json(
        "POST",
        "/api/structure/plan",
        Some(json!({ "entries": 9_999_999, "target_minutes": 300 })),
    );
    assert_eq!(status, 400);
}

#[test]
fn structure_calculator_saves_as_profile() {
    let server = Server::start(None);
    let generated = server.post(
        "/api/structure/generate",
        json!({ "starting_stack": 25_000, "entries": 20 }),
    );
    let levels = generated["levels"].as_array().unwrap();
    assert!(levels.len() > 10, "a full structure: {}", levels.len());
    let play_levels: Vec<&Value> = levels.iter().filter(|l| l["is_break"] == false).collect();
    assert!(
        play_levels
            .windows(2)
            .all(|w| cents(&w[1]["big_blind"]) > cents(&w[0]["big_blind"])),
        "big blinds strictly increase"
    );
    assert_eq!(
        cents(&generated["final_big_blind"]),
        cents(&play_levels.last().unwrap()["big_blind"])
    );

    // Save the generated levels as a profile and run a tournament from it.
    let base = server.get(&format!(
        "/api/profiles/{}",
        server.profile_id("NLHE $100 Re-Entry")
    ));
    let mut profile = base["profile"].clone();
    profile["name"] = json!("Generated Structure");
    profile["levels"] = generated["levels"].clone();
    let created = server.post("/api/profiles", profile);
    let profile_id = created["profile"]["id"].as_i64().unwrap();
    assert_eq!(
        created["profile"]["levels"].as_array().unwrap().len(),
        levels.len()
    );

    let players = server.add_players(&["Ann", "Ben"]);
    let created = server.post(
        "/api/tournaments",
        json!({ "profile_id": profile_id, "name": "Generated (test)" }),
    );
    let tid = created["tournament"]["id"].as_i64().unwrap();
    for &player_id in &players {
        server.post(
            &format!("/api/tournaments/{tid}/register"),
            json!({ "player_id": player_id }),
        );
    }
    server.clock(tid, json!({ "action": "start" }));
    let state = server.state(tid);
    assert_eq!(state["status"], "running");
    assert_eq!(
        cents(&state["current_level"]["big_blind"]),
        cents(&play_levels[0]["big_blind"])
    );
    assert_eq!(state["levels"].as_array().unwrap().len(), levels.len());
}

#[test]
fn admin_pin_gates_mutations() {
    let mut server = Server::start(Some("4242"));

    // Public surfaces stay public.
    for path in ["/", "/clock/1", "/api/dashboard", "/api/profiles"] {
        let (status, _, _) = server.raw("GET", path, None, "text/html");
        assert_eq!(status, 200, "GET {path} is public");
    }
    // Admin pages redirect to login.
    let (status, headers, _) = server.raw("GET", "/admin", None, "text/html");
    assert_eq!(status, 303);
    assert!(headers["location"].ends_with("/admin/login"));

    // Mutations and data export require the cookie.
    let (status, _) = server.json("POST", "/api/players", Some(json!({ "name": "Ann" })));
    assert_eq!(status, 401);
    let (status, _, _) = server.raw(
        "GET",
        "/api/data/export?scope=all",
        None,
        "application/json",
    );
    assert_eq!(status, 401);

    // Old-style cookie (the PIN itself) no longer authenticates.
    server.cookie = Some("admin_pin=4242".into());
    let (status, _) = server.json("POST", "/api/players", Some(json!({ "name": "Ann" })));
    assert_eq!(status, 401, "legacy admin_pin cookie rejected");
    server.cookie = None;

    // Wrong PIN rejected; right PIN issues a signed session token —
    // the PIN itself must not appear in the cookie.
    let (status, _) = server.json("POST", "/admin/login", Some(json!({ "pin": "0000" })));
    assert_eq!(status, 401);
    let (status, headers, _) = server.raw(
        "POST",
        "/admin/login",
        Some(br#"{"pin":"4242"}"#),
        "application/json",
    );
    assert_eq!(status, 200);
    let set_cookie = headers["set-cookie"].clone();
    assert!(set_cookie.contains("HttpOnly"), "{set_cookie}");
    assert!(set_cookie.contains("SameSite=Lax"), "{set_cookie}");
    assert!(
        !set_cookie.contains("Secure"),
        "plain-HTTP login gets no Secure flag: {set_cookie}"
    );
    let cookie = set_cookie.split(';').next().unwrap().to_string();
    assert!(cookie.starts_with("admin_session="), "{cookie}");
    assert!(
        cookie.len() > "admin_session=".len() + 16,
        "opaque id: {cookie}"
    );
    assert_ne!(cookie, "admin_session=4242", "PIN not the cookie value");
    server.cookie = Some(cookie.clone());

    let created = server.post("/api/players", json!({ "name": "Ann" }));
    assert_eq!(created["player"]["name"], "Ann");
    let (status, _, _) = server.raw("GET", "/admin", None, "text/html");
    assert_eq!(status, 200);

    // Tampered token rejected.
    let mut bad = cookie.clone();
    bad.replace_range(bad.len() - 2..bad.len() - 1, "A");
    if bad == cookie {
        bad.replace_range(bad.len() - 2..bad.len() - 1, "B");
    }
    server.cookie = Some(bad);
    let (status, _) = server.json("POST", "/api/players", Some(json!({ "name": "Ben" })));
    assert_eq!(status, 401, "tampered token rejected");

    // Logout flushes the session server-side: the same cookie no
    // longer authenticates.
    server.cookie = Some(cookie);
    let (status, _, _) = server.raw("POST", "/admin/logout", None, "application/json");
    assert_eq!(status, 200);
    let (status, _) = server.json("POST", "/api/players", Some(json!({ "name": "Cat" })));
    assert_eq!(status, 401, "flushed session rejected after logout");
}

#[test]
fn credit_ledger_end_to_end() {
    // Credit is admin-only: page redirects, API 401s without a session.
    let pinned = Server::start_credit(Some("4242"));
    for path in [
        "/api/credit",
        "/api/credit/players/1/statement.txt",
        "/api/credit/statements.txt",
        "/api/tournaments/1/credit",
    ] {
        let (status, _, _) = pinned.raw("GET", path, None, "application/json");
        assert_eq!(status, 401, "GET {path} requires admin");
    }
    let (status, headers, _) = pinned.raw("GET", "/admin/credit", None, "text/html");
    assert_eq!(status, 303);
    assert!(headers["location"].ends_with("/admin/login"));
    drop(pinned);

    let server = Server::start_credit(None);
    assert_eq!(server.get("/api/features")["credit"], true);
    let players = server.add_players(&["Ann", "Ben", "Cat", "Dan"]);
    let (ann, ben, cat, dan) = (players[0], players[1], players[2], players[3]);
    let txn = |pid: i64, body: Value| {
        server.json(
            "POST",
            &format!("/api/credit/players/{pid}/transactions"),
            Some(body),
        )
    };

    // Deposit / withdraw against the bank.
    let (status, v) = txn(ann, json!({"kind": "deposit", "amount_cents": 50000}));
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["balance_cents"], 50000);
    assert_eq!(v["status"], "on_deposit");
    let (status, v) = txn(ann, json!({"kind": "withdrawal", "amount_cents": 10000}));
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["balance_cents"], 40000);
    let (status, _) = txn(ann, json!({"kind": "withdrawal", "amount_cents": 40001}));
    assert_eq!(status, 400, "withdrawal beyond deposit refused");

    // A first borrow needs no buy-in history or confirmation.
    let (status, v) = txn(ben, json!({"kind": "borrow", "amount_cents": 20000}));
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["balance_cents"], -20000);
    assert_eq!(v["status"], "owes_host");
    assert!(v["reminder"].as_str().unwrap().contains("same night"));

    // Credit limit: warn mode confirms, block mode refuses.
    let (status, _) = server.json(
        "PUT",
        &format!("/api/credit/players/{ben}/account"),
        Some(json!({"credit_limit_cents": 25000})),
    );
    assert_eq!(status, 200);
    let (status, v) = txn(ben, json!({"kind": "borrow", "amount_cents": 10000}));
    assert_eq!(status, 409, "over-limit borrow warns: {v}");
    let (status, v) = txn(
        ben,
        json!({"kind": "borrow", "amount_cents": 10000, "confirm": true}),
    );
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["headroom_cents"], -5000);
    let (status, _) = server.json(
        "PUT",
        "/api/credit/settings",
        Some(json!({"credit_limit_mode": "block"})),
    );
    assert_eq!(status, 200);
    let (status, _) = txn(
        ben,
        json!({"kind": "borrow", "amount_cents": 100, "confirm": true}),
    );
    assert_eq!(status, 400, "block mode refuses over-limit borrow");
    let (status, _) = server.json(
        "PUT",
        "/api/credit/settings",
        Some(json!({"credit_limit_mode": "warn", "interest_rate_bps": 1000, "grace_days": 21})),
    );
    assert_eq!(status, 200);
    let (status, v) = txn(ben, json!({"kind": "repayment", "amount_cents": 30000}));
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["status"], "square");

    // Backdated borrow accrues interest; posting charges it once.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let (status, v) = txn(
        dan,
        json!({"kind": "borrow", "amount_cents": 36500, "created_at": now - 386 * 86400, "confirm": true}),
    );
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        v["accrued_interest_cents"], 3650,
        "10%/yr, 365 days past grace"
    );
    assert_eq!(v["overdue"], true);
    let posted = server.post(
        &format!("/api/credit/players/{dan}/post-interest"),
        json!({}),
    );
    assert_eq!(posted["posted_interest_cents"], 3650);
    assert_eq!(posted["balance_cents"], -40150);
    assert_eq!(posted["accrued_interest_cents"], 0);
    let (status, _) = server.json(
        "POST",
        &format!("/api/credit/players/{dan}/post-interest"),
        Some(json!({})),
    );
    assert_eq!(status, 400, "interest is not charged twice");

    // Statement download: filename, owed line, payment instructions.
    let (status, headers, body) = server.raw(
        "GET",
        &format!("/api/credit/players/{dan}/statement.txt"),
        None,
        "text/plain",
    );
    assert_eq!(status, 200);
    assert!(
        headers["content-disposition"].contains("Dan.txt"),
        "{headers:?}"
    );
    let text = String::from_utf8(body).unwrap();
    let detail = server.get(&format!("/api/credit/players/{dan}?tz_offset_minutes=0"));
    assert_eq!(detail["statement"], text);
    assert!(text.contains("owed to Host"), "{text}");
    assert!(text.contains("Borrowed"), "{text}");
    assert!(text.contains("Please arrange payment"), "{text}");
    assert!(text.contains("Interest of 10% per year"), "{text}");

    // Void writes an offsetting adjustment; double-void conflicts.
    let detail = server.get(&format!("/api/credit/players/{ann}"));
    let deposit_id = detail["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "deposit")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let voided = server.post(
        &format!("/api/credit/players/{ann}/transactions/{deposit_id}/void"),
        json!({}),
    );
    assert_eq!(voided["balance_cents"], -10000);
    let (status, _) = server.json(
        "POST",
        &format!("/api/credit/players/{ann}/transactions/{deposit_id}/void"),
        Some(json!({})),
    );
    assert_eq!(status, 409, "double void refused");

    // Statement import seeds an empty account, all-or-nothing.
    let statement = "\
CURRENT BALANCE: $   195.00 owed to Host


Recent Transactions:

DATE/TIME               DESCRIPTION         WITHDRAWLS      DEPOSITS               BALANCE
---------------------   ---------------    -----------   -----------        --------------
2026-10-28 02:24 AM     Paid Back                         $   840.00           -$  195.00
2026-10-28 12:14 AM     Borrowed           -$   500.00                        -$ 1,035.00
                        Prior Balance                                          -$  535.00
";
    let (status, v) = server.json(
        "POST",
        &format!("/api/credit/players/{cat}/import-statement"),
        Some(json!({"text": statement, "tz_offset_minutes": 0})),
    );
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["balance_cents"], -19500);
    assert_eq!(v["imported_transactions"], 3);
    let (status, _) = server.json(
        "POST",
        &format!("/api/credit/players/{cat}/import-statement"),
        Some(json!({"text": statement, "tz_offset_minutes": 0})),
    );
    assert_eq!(status, 409, "import into a non-empty account refused");

    // Overview totals.
    let overview = server.get("/api/credit");
    assert_eq!(
        overview["totals"]["owed_to_host_cents"],
        40150 + 10000 + 19500
    );
    assert_eq!(overview["totals"]["held_for_players_cents"], 0);

    // Control-room credit: entered players only, pools untouched.
    let tid = server.start_tournament("NLHE $100 Bounty", &[ann, ben], None);
    let pool_before = server.state(tid)["prize_pool_cents"].clone();
    let credit = server.get(&format!("/api/tournaments/{tid}/credit"));
    assert_eq!(credit["accounts"].as_array().unwrap().len(), 2);
    let (status, _) = txn(
        ann,
        json!({"kind": "borrow", "amount_cents": 5000, "tournament_id": tid, "confirm": true}),
    );
    assert_eq!(status, 200);
    assert_eq!(server.state(tid)["prize_pool_cents"], pool_before);

    // Export carries the ledger; import restores it without doubling.
    let (status, _, body) = server.raw(
        "GET",
        "/api/data/export?scope=all",
        None,
        "application/json",
    );
    assert_eq!(status, 200);
    let archive: Value = serde_json::from_slice(&body).unwrap();
    assert!(archive["credit"]["transactions"].as_array().unwrap().len() >= 8);
    let dest = Server::start_credit(None);
    let (status, report) = dest.json("POST", "/api/data/import?apply=true", Some(archive.clone()));
    assert_eq!(status, 200, "{report}");
    assert!(report["credit_transactions"]["added"].as_u64().unwrap() >= 8);
    let imported = dest.get("/api/credit");
    assert_eq!(
        imported["totals"]["owed_to_host_cents"],
        overview["totals"]["owed_to_host_cents"].as_i64().unwrap() + 5000
    );
    let (status, report) = dest.json("POST", "/api/data/import?apply=true", Some(archive));
    assert_eq!(status, 200, "{report}");
    assert_eq!(
        report["credit_transactions"]["added"], 0,
        "re-import dedupes"
    );
}

#[test]
fn credit_module_disabled_by_default() {
    // No --credit: the module is invisible and inert.
    let server = Server::start(None);
    assert_eq!(server.get("/api/features")["credit"], false);
    for path in [
        "/api/credit",
        "/api/credit/settings",
        "/api/credit/statements.txt",
        "/api/credit/players/1",
        "/api/credit/players/1/statement.txt",
        "/api/tournaments/1/credit",
        "/admin/credit",
    ] {
        let (status, _, _) = server.raw("GET", path, None, "application/json");
        assert_eq!(status, 404, "GET {path} with credit disabled");
    }
    let (status, _) = server.json(
        "POST",
        "/api/credit/players/1/transactions",
        Some(json!({"kind": "borrow", "amount_cents": 1000})),
    );
    assert_eq!(status, 404, "credit mutation with module disabled");

    // Export omits credit entirely.
    let players = server.add_players(&["Ann"]);
    let _ = players;
    let (status, _, body) = server.raw(
        "GET",
        "/api/data/export?scope=all",
        None,
        "application/json",
    );
    assert_eq!(status, 200);
    let archive: Value = serde_json::from_slice(&body).unwrap();
    assert!(
        archive.get("credit").is_none(),
        "export must omit credit while disabled: {archive}"
    );

    // Importing a file that carries credit data skips the ledger
    // cleanly (rest of the file still lands) and says so.
    let mut with_credit = archive.clone();
    with_credit["credit"] = json!({
        "settings": {},
        "accounts": [],
        "transactions": [{
            "id": 1, "player_id": archive["players"][0]["id"],
            "kind": "borrow", "amount_cents": -5000, "note": "",
            "created_at": 1700000000, "recorded_at": 1700000000
        }]
    });
    let (status, report) = server.json("POST", "/api/data/import?apply=true", Some(with_credit));
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["credit_transactions"]["added"], 0);
    assert!(
        report["skipped"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s.as_str().unwrap_or("").contains("credit module disabled")),
        "import report names the skipped credit data: {report}"
    );
    // Still nothing credit-shaped afterwards.
    let (status, _, body) = server.raw(
        "GET",
        "/api/data/export?scope=all",
        None,
        "application/json",
    );
    assert_eq!(status, 200);
    let after: Value = serde_json::from_slice(&body).unwrap();
    assert!(after.get("credit").is_none());
}

#[test]
fn modules_default_all_on_except_credit() {
    let server = Server::start(None);
    let features = server.get("/api/features");
    assert_eq!(features["tournaments"], true);
    assert_eq!(features["cash"], true);
    assert_eq!(features["credit"], false);
    assert_eq!(features["seasons"], true);
    assert_eq!(features["casting"], true);
    for path in [
        "/admin/tournaments",
        "/admin/profiles",
        "/admin/seasons",
        "/api/tournaments",
        "/api/profiles",
        "/api/seasons",
    ] {
        let (status, _, _) = server.raw("GET", path, None, "application/json");
        assert_eq!(status, 200, "GET {path} by default");
    }
}

#[test]
fn modules_tournaments_off_gates_dependents_and_transfer() {
    // A file with a tournament + season, from a default install.
    let source = Server::start(None);
    let players = source.add_players(&["Ann", "Ben"]);
    let season = source.post("/api/seasons", json!({ "name": "Winter" }));
    let season_id = season["season"]["id"].as_i64().unwrap();
    let tid = source.start_tournament("NLHE $100 Bounty", &players, Some(season_id));
    let _ = tid;
    let (status, _, body) = source.raw(
        "GET",
        "/api/data/export?scope=all",
        None,
        "application/json",
    );
    assert_eq!(status, 200);
    let archive: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(archive["tournaments"].as_array().unwrap().len(), 1);
    assert_eq!(archive["seasons"].as_array().unwrap().len(), 1);

    // Cash-only deployment: tournaments off takes seasons and
    // casting with it; cash and core stay up.
    let server = Server::start_args(None, &["--no-tournaments"]);
    let features = server.get("/api/features");
    assert_eq!(features["tournaments"], false);
    assert_eq!(features["seasons"], false, "seasons needs tournaments");
    assert_eq!(features["casting"], false, "casting needs tournaments");
    assert_eq!(features["cash"], true, "cash stands alone");
    assert_eq!(features["credit"], false);
    for path in [
        "/admin/tournaments",
        "/admin/tournaments/1",
        "/admin/profiles",
        "/admin/profiles/new",
        "/admin/seasons",
        "/admin/sounds",
        "/clock/1",
        "/seasons/1",
        "/tournaments/1/structure",
        "/api/tournaments",
        "/api/tournaments/1/state",
        "/api/profiles",
        "/api/seasons",
        "/api/seasons/1/standings",
        "/api/sounds",
    ] {
        let (status, _, _) = server.raw("GET", path, None, "application/json");
        assert_eq!(status, 404, "GET {path} with tournaments off");
    }
    let (status, _) = server.json("POST", "/api/tournaments", Some(json!({"profile_id": 1})));
    assert_eq!(status, 404, "tournament mutation with module off");
    for path in [
        "/",
        "/admin",
        "/admin/players",
        "/admin/data",
        "/api/players",
        "/api/dashboard",
        "/api/features",
        "/help",
    ] {
        let (status, _, _) = server.raw("GET", path, None, "text/html");
        assert_eq!(status, 200, "GET {path} is core");
    }
    // Dashboard carries no tournament furniture.
    let dash = server.get("/api/dashboard");
    assert!(dash["live"].as_array().unwrap().is_empty());
    assert!(dash["profiles"].as_array().unwrap().is_empty());
    assert!(dash["season"].is_null());

    // Import: players land, tournament/season/template sections
    // are skipped with notes.
    let (status, report) = server.json("POST", "/api/data/import?apply=true", Some(archive));
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["tournaments"]["added"], 0);
    assert_eq!(report["seasons"]["added"], 0);
    let skipped = report["skipped"].to_string();
    assert!(
        skipped.contains("Tournaments (tournaments module disabled"),
        "{report}"
    );
    assert!(
        skipped.contains("Seasons (seasons module disabled"),
        "{report}"
    );
    assert_eq!(
        server.get("/api/players")["players"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // Export omits the disabled sections; a module-only scope is
    // an error, not an empty file.
    let (status, _, body) = server.raw(
        "GET",
        "/api/data/export?scope=all",
        None,
        "application/json",
    );
    assert_eq!(status, 200);
    let archive: Value = serde_json::from_slice(&body).unwrap();
    assert!(archive["tournaments"].as_array().unwrap().is_empty());
    assert!(archive["profiles"].as_array().unwrap().is_empty());
    assert!(archive["seasons"].as_array().unwrap().is_empty());
    assert_eq!(archive["players"].as_array().unwrap().len(), 2);
    let (status, _) = server.json("GET", "/api/data/export?scope=tournaments", None);
    assert_eq!(status, 400, "tournaments-only export with module off");
}

#[test]
fn modules_seasons_and_casting_off_independently() {
    let server = Server::start_args(None, &["--no-seasons", "--no-casting", "--no-cash"]);
    let features = server.get("/api/features");
    assert_eq!(features["tournaments"], true);
    assert_eq!(features["seasons"], false);
    assert_eq!(features["casting"], false);
    assert_eq!(features["cash"], false);
    for path in ["/admin/seasons", "/seasons/1", "/api/seasons"] {
        let (status, _, _) = server.raw("GET", path, None, "application/json");
        assert_eq!(status, 404, "GET {path} with seasons off");
    }
    for path in ["/admin/tournaments", "/api/tournaments", "/api/profiles"] {
        let (status, _, _) = server.raw("GET", path, None, "application/json");
        assert_eq!(status, 200, "GET {path} with only seasons off");
    }
    // Season links are stripped from tournament exports while the
    // seasons module is off, so the file never dangles.
    let players = server.add_players(&["Ann", "Ben"]);
    let _ = players;
    let (status, _, body) = server.raw(
        "GET",
        "/api/data/export?scope=all",
        None,
        "application/json",
    );
    assert_eq!(status, 200);
    let archive: Value = serde_json::from_slice(&body).unwrap();
    assert!(archive["seasons"].as_array().unwrap().is_empty());
    let (status, _) = server.json("GET", "/api/data/export?scope=seasons", None);
    assert_eq!(status, 400, "seasons-only export with module off");
}

#[test]
fn casting_devices_tv_kiosk_and_qr() {
    // Casting is on by default. Discovery must answer gracefully
    // with no devices on the network (CI, multicast blocked): a
    // 200 with an empty list, never an error or a hang. On a LAN
    // with real devices the list is simply non-empty, so assert
    // the shape rather than emptiness.
    let server = Server::start(None);
    assert_eq!(server.get("/api/features")["casting"], true);
    let found = server.get("/api/cast/devices");
    let devices = found["devices"].as_array().expect("devices array");
    for device in devices {
        assert!(device["id"].is_string(), "{device}");
        assert!(device["name"].is_string(), "{device}");
        assert!(device["host"].is_string(), "{device}");
        assert!(device["port"].is_number(), "{device}");
    }
    assert!(found["current"].is_null(), "{found}");
    // Second call is served from the short-lived cache.
    let cached = server.get("/api/cast/devices");
    assert_eq!(cached["cached"], true, "{cached}");

    // Start validation happens before any device contact: unknown
    // tournament, missing device, and ambiguous targets are 4xx,
    // and an undiscovered device id is a 404 (ids resolve against
    // discovery only — never client-supplied addresses). The
    // undiscovered-id case browses once more, so it is the slow
    // one; it must still answer, not hang.
    let (status, _) = server.json(
        "POST",
        "/api/cast/start",
        Some(json!({ "device": "x", "tournament_id": 99999 })),
    );
    assert_eq!(status, 404, "unknown tournament");
    let (status, _) = server.json(
        "POST",
        "/api/cast/start",
        Some(json!({ "tournament_id": 1 })),
    );
    assert_eq!(status, 400, "missing device");
    let (status, _) = server.json(
        "POST",
        "/api/cast/start",
        Some(json!({ "device": "x", "tournament_id": 1, "tv": true })),
    );
    assert_eq!(status, 400, "ambiguous target");
    let (status, body) = server.json(
        "POST",
        "/api/cast/start",
        Some(json!({ "device": "no-such-device", "tv": true })),
    );
    assert_eq!(status, 404, "undiscovered device: {body}");

    // Stop with nothing casting is a successful no-op.
    let (status, body) = server.json("POST", "/api/cast/stop", Some(json!({})));
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["ok"], true);
    assert!(body["current"].is_null());

    // /tv kiosk page and its QR code.
    let (status, _, body) = server.raw("GET", "/tv", None, "text/html");
    assert_eq!(status, 200);
    let html = String::from_utf8_lossy(&body);
    assert!(html.contains("/api/qr.svg"), "tv page shows its QR");
    assert!(html.contains("/api/dashboard"), "tv page lists tournaments");
    let (status, headers, body) = server.raw(
        "GET",
        "/api/qr.svg?path=/tv&scheme=http",
        None,
        "image/svg+xml",
    );
    assert_eq!(status, 200);
    assert!(
        headers
            .get("content-type")
            .is_some_and(|v| v.contains("image/svg+xml")),
        "{headers:?}"
    );
    assert!(
        String::from_utf8_lossy(&body).contains("<svg"),
        "QR body is SVG"
    );
    // The QR endpoint only encodes local paths.
    for path in [
        "/api/qr.svg?path=https://example.com/",
        "/api/qr.svg?path=//example.com/",
        "/api/qr.svg?path=/tv&scheme=ftp",
    ] {
        let (status, _, _) = server.raw("GET", path, None, "image/svg+xml");
        assert_eq!(status, 400, "GET {path}");
    }

    // Casting off: cast API 404s, /tv and QR (tournaments/core)
    // keep working.
    let server = Server::start_args(None, &["--no-casting"]);
    assert_eq!(server.get("/api/features")["casting"], false);
    let (status, _, _) = server.raw("GET", "/api/cast/devices", None, "application/json");
    assert_eq!(status, 404, "cast devices with casting off");
    let (status, _) = server.json("POST", "/api/cast/start", Some(json!({})));
    assert_eq!(status, 404, "cast start with casting off");
    let (status, _) = server.json("POST", "/api/cast/stop", Some(json!({})));
    assert_eq!(status, 404, "cast stop with casting off");
    let (status, _, _) = server.raw("GET", "/tv", None, "text/html");
    assert_eq!(status, 200, "/tv needs tournaments, not casting");
    let (status, _, _) = server.raw("GET", "/api/qr.svg?path=/tv", None, "image/svg+xml");
    assert_eq!(status, 200, "QR is core");

    // Tournaments off takes /tv with it (casting already off).
    let server = Server::start_args(None, &["--no-tournaments"]);
    let (status, _, _) = server.raw("GET", "/tv", None, "text/html");
    assert_eq!(status, 404, "/tv with tournaments off");
    let (status, _, _) = server.raw("GET", "/api/cast/devices", None, "application/json");
    assert_eq!(status, 404, "cast devices with tournaments off");
}

#[test]
fn cash_session_lifecycle_waitlist_and_balancing() {
    // Cash is on by default.
    let server = Server::start(None);
    assert_eq!(server.get("/api/features")["cash"], true);
    let players = server.add_players(&["Ann", "Ben", "Cat", "Dan"]);
    let (ann, ben, cat, dan) = (players[0], players[1], players[2], players[3]);

    let session = server.post(
        "/api/cash/sessions",
        json!({
            "name": "Friday cash", "stakes_label": "1/2 NLHE",
            "small_blind_cents": 100, "big_blind_cents": 200,
            "min_buyin_cents": 5000, "max_buyin_cents": 30000, "seats": 2,
        }),
    );
    let sid = session["id"].as_i64().unwrap();
    assert_eq!(session["status"], "open");
    assert_eq!(session["totals"]["money_on_table_cents"], 0);

    // Seat two, waitlist the rest in arrival order.
    let d = server.post(
        &format!("/api/cash/sessions/{sid}/seats"),
        json!({"player_id": ann}),
    );
    assert_eq!(d["seats_list"][0]["seat_no"], 1);
    server.post(
        &format!("/api/cash/sessions/{sid}/seats"),
        json!({"player_id": ben, "seat_no": 2}),
    );
    let d = server.post(
        &format!("/api/cash/sessions/{sid}/seats"),
        json!({"player_id": cat}),
    );
    assert_eq!(d["waitlist"][0]["player_id"], cat);
    assert_eq!(d["waitlist"][0]["waitlist_pos"], 1);
    let d = server.post(
        &format!("/api/cash/sessions/{sid}/seats"),
        json!({"player_id": dan}),
    );
    assert_eq!(d["waitlist"].as_array().unwrap().len(), 2);
    assert_eq!(d["waitlist"][1]["waitlist_pos"], 2);
    // Duplicate active player and taken seat are refused.
    let (status, _) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/seats"),
        Some(json!({"player_id": ann})),
    );
    assert_eq!(status, 409);
    // Waitlisted player cannot buy in yet.
    let (status, _) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/entries"),
        Some(json!({"player_id": cat, "kind": "buyin", "amount_cents": 10000})),
    );
    assert_eq!(status, 400);

    // Buy-ins: below the minimum asks for confirmation first.
    let (status, v) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/entries"),
        Some(json!({"player_id": ann, "kind": "buyin", "amount_cents": 2000})),
    );
    assert_eq!(status, 409, "{v}");
    assert_eq!(v["requires_confirmation"], true);
    server.post(
        &format!("/api/cash/sessions/{sid}/entries"),
        json!({"player_id": ann, "kind": "buyin", "amount_cents": 10000}),
    );
    server.post(
        &format!("/api/cash/sessions/{sid}/entries"),
        json!({"player_id": ben, "kind": "buyin", "amount_cents": 10000}),
    );
    let d = server.post(
        &format!("/api/cash/sessions/{sid}/entries"),
        json!({"player_id": ann, "kind": "topup", "amount_cents": 5000}),
    );
    assert_eq!(d["totals"]["in_cents"], 25000);
    assert_eq!(d["totals"]["money_on_table_cents"], 25000);

    // Ben cashes out by chip count; Ann is still in for 15000.
    let d = server.post(
        &format!("/api/cash/sessions/{sid}/entries"),
        json!({"player_id": ben, "kind": "cashout", "amount_cents": 8000, "chips": 80}),
    );
    assert_eq!(d["totals"]["out_cents"], 8000);
    assert_eq!(d["totals"]["money_on_table_cents"], 17000);
    let ben_row = d["players"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["player_id"] == ben)
        .unwrap();
    assert_eq!(ben_row["net_cents"], -2000);

    // Ben leaves; Cat is admitted from the waitlist head, Dan moves up.
    let ben_seat = d["seats_list"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["player_id"] == ben)
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let (status, d) = server.json(
        "DELETE",
        &format!("/api/cash/sessions/{sid}/seats/{ben_seat}"),
        None,
    );
    assert_eq!(status, 200, "{d}");
    let cat_seat = d["waitlist"][0]["id"].as_i64().unwrap();
    let d = server.post(
        &format!("/api/cash/sessions/{sid}/seats/{cat_seat}/admit"),
        json!({}),
    );
    assert_eq!(d["seats_list"].as_array().unwrap().len(), 2);
    assert!(d["seats_list"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["player_id"] == cat && s["seat_no"] == 2));
    assert_eq!(d["waitlist"][0]["player_id"], dan);
    assert_eq!(d["waitlist"][0]["waitlist_pos"], 1);

    // Cat buys in; an adjustment corrects Ann's net without
    // touching the chip balance.
    server.post(
        &format!("/api/cash/sessions/{sid}/entries"),
        json!({"player_id": cat, "kind": "buyin", "amount_cents": 10000}),
    );
    let d = server.post(
        &format!("/api/cash/sessions/{sid}/entries"),
        json!({"player_id": ann, "kind": "adjustment", "amount_cents": 500,
               "note": "host covers the pizza"}),
    );
    assert_eq!(d["totals"]["in_cents"], 35000);
    assert_eq!(d["totals"]["money_on_table_cents"], 27000);

    // Edit + void recompute: fix Cat's buy-in to 9000, void the
    // adjustment, then try to edit the voided row (refused).
    let cat_buyin = d["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["player_id"] == cat && e["kind"] == "buyin")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let (status, d) = server.json(
        "PATCH",
        &format!("/api/cash/sessions/{sid}/entries/{cat_buyin}"),
        Some(json!({"amount_cents": 9000})),
    );
    assert_eq!(status, 200, "{d}");
    assert_eq!(d["totals"]["in_cents"], 34000);
    // The edit leaves an audit trail: first-recorded amount kept.
    let edited = d["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == cat_buyin)
        .unwrap();
    assert_eq!(edited["original_amount_cents"], 10000);
    assert!(edited["edited_at"].as_i64().unwrap() > 0);
    let adj = d["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "adjustment")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let d = server.post(
        &format!("/api/cash/sessions/{sid}/entries/{adj}/void"),
        json!({"note": "entered twice"}),
    );
    assert_eq!(d["totals"]["adjustment_cents"], 0);
    let (status, _) = server.json(
        "PATCH",
        &format!("/api/cash/sessions/{sid}/entries/{adj}"),
        Some(json!({"amount_cents": 600})),
    );
    assert_eq!(status, 409, "voided entries cannot be edited");
    let (status, _) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/entries/{adj}/void"),
        Some(json!({})),
    );
    assert_eq!(status, 409, "double void refused");

    // Balancing: 34000 in, 8000 out, so 26000 should be on the
    // table. A short count flags the discrepancy; closing with it
    // needs confirmation.
    let d = server.get(&format!(
        "/api/cash/sessions/{sid}?counted_chips_cents=25500"
    ));
    assert_eq!(d["balancing"]["expected_chips_cents"], 26000);
    assert_eq!(d["balancing"]["discrepancy_cents"], -500);
    assert_eq!(d["balancing"]["balanced"], false);
    let (status, v) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/close"),
        Some(json!({"counted_chips_cents": 25500})),
    );
    assert_eq!(status, 409, "{v}");
    assert_eq!(v["requires_confirmation"], true);
    assert_eq!(v["discrepancy_cents"], -500);
    // Everyone cashes out instead: Ann 15000, Cat 11000 (9000 in,
    // +2000 won; Ben lost 2000, the missing 500 was a miscount
    // that the cash-outs now absorb... totals must balance).
    server.post(
        &format!("/api/cash/sessions/{sid}/entries"),
        json!({"player_id": ann, "kind": "cashout", "amount_cents": 15000}),
    );
    let d = server.post(
        &format!("/api/cash/sessions/{sid}/entries"),
        json!({"player_id": cat, "kind": "cashout", "amount_cents": 11000}),
    );
    assert_eq!(d["totals"]["money_on_table_cents"], 0);
    let ann_row = d["players"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["player_id"] == ann)
        .unwrap();
    assert_eq!(ann_row["net_cents"], 0);
    let cat_row = d["players"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["player_id"] == cat)
        .unwrap();
    assert_eq!(cat_row["net_cents"], 2000);

    // Balanced but Ann and Cat are still seated (Dan waitlisted):
    // closing asks specifically, then marks everyone left.
    let (status, v) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/close"),
        Some(json!({"counted_chips_cents": 0})),
    );
    assert_eq!(status, 409, "{v}");
    assert_eq!(v["requires_confirmation"], true);
    assert_eq!(v["seated_count"], 2);
    assert!(v["warnings"].to_string().contains("Ann"), "{v}");
    let d = server.post(
        &format!("/api/cash/sessions/{sid}/close"),
        json!({"counted_chips_cents": 0, "confirm": true}),
    );
    assert_eq!(d["status"], "closed");
    assert_eq!(d["close_discrepancy_cents"], 0);
    assert_eq!(
        d["seats_list"].as_array().unwrap().len(),
        0,
        "nobody seated in a closed session"
    );
    assert_eq!(d["waitlist"].as_array().unwrap().len(), 0);
    assert_eq!(d["balancing"]["settle_ready"], true);
    let listed = server.get("/api/cash/sessions");
    assert_eq!(listed["sessions"][0]["seated_count"], 0);
    let (status, _) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/entries"),
        Some(json!({"player_id": ann, "kind": "topup", "amount_cents": 1000})),
    );
    assert_eq!(status, 409, "closed session refuses entries");
    // A session with entries cannot be deleted.
    let (status, _) = server.json("DELETE", &format!("/api/cash/sessions/{sid}"), None);
    assert_eq!(status, 409);
    let d = server.post(&format!("/api/cash/sessions/{sid}/reopen"), json!({}));
    assert_eq!(d["status"], "open");
    assert!(d["closed_at"].is_null());
    // Reopen clears the previous close's count/discrepancy so
    // balancing never presents it as current, and nobody's
    // seat resumes.
    assert!(d["counted_chips_cents"].is_null(), "{d}");
    assert!(d["balancing"]["counted_chips_cents"].is_null());
    assert!(d["balancing"]["discrepancy_cents"].is_null());
    assert_eq!(d["seats_list"].as_array().unwrap().len(), 0);

    // Transfer: cash travels in all-data exports and dedupes on
    // re-import.
    let (status, _, body) = server.raw(
        "GET",
        "/api/data/export?scope=all",
        None,
        "application/json",
    );
    assert_eq!(status, 200);
    let archive: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(archive["cash"]["sessions"].as_array().unwrap().len(), 1);
    assert!(archive["cash"]["entries"].as_array().unwrap().len() >= 7);
    let dest = Server::start(None);
    let (status, report) = dest.json("POST", "/api/data/import?apply=true", Some(archive.clone()));
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["cash_sessions"]["added"], 1);
    assert!(report["cash_entries"]["added"].as_u64().unwrap() >= 7);
    let imported = dest.get("/api/cash/sessions");
    assert_eq!(imported["sessions"][0]["totals"]["in_cents"], 34000);
    assert_eq!(imported["sessions"][0]["totals"]["out_cents"], 34000);
    let (status, report) = dest.json("POST", "/api/data/import?apply=true", Some(archive));
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["cash_sessions"]["added"], 0, "re-import dedupes");
    assert_eq!(report["cash_entries"]["added"], 0, "re-import dedupes");
}

#[test]
fn cash_edges_range_cashout_close_and_reopen() {
    // Dec 21 audit part1 M7/M8 + L2/L3/L4, part2 M3 + L10/L11/L12.
    let server = Server::start(None);
    let players = server.add_players(&["Ann", "Ben", "Cat", "Dan", "Eve"]);
    let (ann, ben, cat, dan, eve) = (players[0], players[1], players[2], players[3], players[4]);

    // L4: small blind above big blind is refused at create and patch.
    let (status, _) = server.json(
        "POST",
        "/api/cash/sessions",
        Some(json!({"name": "Bad blinds", "small_blind_cents": 200, "big_blind_cents": 100})),
    );
    assert_eq!(status, 400, "SB > BB refused");

    let session = server.post(
        "/api/cash/sessions",
        json!({
            "name": "Edges cash", "small_blind_cents": 100, "big_blind_cents": 200,
            "min_buyin_cents": 5000, "max_buyin_cents": 30000, "seats": 2,
        }),
    );
    let sid = session["id"].as_i64().unwrap();
    let (status, _) = server.json(
        "PATCH",
        &format!("/api/cash/sessions/{sid}"),
        Some(json!({"small_blind_cents": 300})),
    );
    assert_eq!(status, 400, "patching SB above BB refused");

    // L4: seat_no + waitlist together contradict; inactive cannot seat.
    let (status, _) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/seats"),
        Some(json!({"player_id": ann, "seat_no": 1, "waitlist": true})),
    );
    assert_eq!(status, 400, "seat_no + waitlist refused");
    let (status, _) = server.json("DELETE", &format!("/api/players/{eve}"), None);
    assert_eq!(status, 200, "deactivate Eve");
    let (status, _) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/seats"),
        Some(json!({"player_id": eve})),
    );
    assert_eq!(status, 400, "inactive player cannot be seated");

    server.post(
        &format!("/api/cash/sessions/{sid}/seats"),
        json!({"player_id": ann}),
    );
    server.post(
        &format!("/api/cash/sessions/{sid}/seats"),
        json!({"player_id": ben}),
    );
    let d = server.post(
        &format!("/api/cash/sessions/{sid}/seats"),
        json!({"player_id": cat}),
    );
    let cat_seat = d["waitlist"][0]["id"].as_i64().unwrap();

    // M8/L11: waitlist-only Cat can neither cash out nor be adjusted,
    // even after leaving the waitlist.
    for kind in ["cashout", "adjustment"] {
        let (status, _) = server.json(
            "POST",
            &format!("/api/cash/sessions/{sid}/entries"),
            Some(json!({"player_id": cat, "kind": kind, "amount_cents": 1000})),
        );
        assert_eq!(status, 400, "waitlist-only {kind} refused");
    }
    let (status, _) = server.json(
        "DELETE",
        &format!("/api/cash/sessions/{sid}/seats/{cat_seat}"),
        None,
    );
    assert_eq!(status, 200);
    for kind in ["cashout", "adjustment"] {
        let (status, _) = server.json(
            "POST",
            &format!("/api/cash/sessions/{sid}/entries"),
            Some(json!({"player_id": cat, "kind": kind, "amount_cents": 1000})),
        );
        assert_eq!(status, 400, "waitlist-then-left {kind} refused");
    }

    // M8: at-cap buy-in is fine; a huge top-up asks; a repeated
    // at-cap buy-in asks at the cumulative crossing; a small
    // top-up below the minimum does not ask.
    server.post(
        &format!("/api/cash/sessions/{sid}/entries"),
        json!({"player_id": ann, "kind": "buyin", "amount_cents": 30000}),
    );
    let (status, v) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/entries"),
        Some(json!({"player_id": ann, "kind": "topup", "amount_cents": 1000000})),
    );
    assert_eq!(status, 409, "top-up above max asks: {v}");
    assert_eq!(v["requires_confirmation"], true);
    let (status, v) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/entries"),
        Some(json!({"player_id": ann, "kind": "buyin", "amount_cents": 30000})),
    );
    assert_eq!(
        status, 409,
        "repeated buy-in crossing cumulative max asks: {v}"
    );
    assert!(v["warnings"].to_string().contains("total in"), "{v}");
    server.post(
        &format!("/api/cash/sessions/{sid}/entries"),
        json!({"player_id": ben, "kind": "buyin", "amount_cents": 10000}),
    );
    // Ben top-up 1000 (< min 5000, cumulative 11000 <= max): no warning.
    server.post(
        &format!("/api/cash/sessions/{sid}/entries"),
        json!({"player_id": ben, "kind": "topup", "amount_cents": 1000}),
    );

    // M8: cash-out beyond everything on the table (41000) asks.
    let (status, v) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/entries"),
        Some(json!({"player_id": ann, "kind": "cashout", "amount_cents": 1000000})),
    );
    assert_eq!(status, 409, "implausible cash-out asks: {v}");
    assert!(v["warnings"].to_string().contains("on the table"), "{v}");

    // M8 + L2: editing a buy-in past the max asks; confirming
    // records it and keeps the original amount. A stale
    // expected amount is a conflict, not a silent overwrite.
    let d = server.get(&format!("/api/cash/sessions/{sid}"));
    let ben_buyin = d["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["player_id"] == ben && e["kind"] == "buyin")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let (status, v) = server.json(
        "PATCH",
        &format!("/api/cash/sessions/{sid}/entries/{ben_buyin}"),
        Some(json!({"amount_cents": 1000000, "expected_amount_cents": 10000})),
    );
    assert_eq!(status, 409, "edit past max asks: {v}");
    assert_eq!(v["requires_confirmation"], true);
    let (status, d) = server.json(
        "PATCH",
        &format!("/api/cash/sessions/{sid}/entries/{ben_buyin}"),
        Some(json!({"amount_cents": 12000, "expected_amount_cents": 9999})),
    );
    assert_eq!(status, 409, "stale expected amount conflicts: {d}");
    let (status, d) = server.json(
        "PATCH",
        &format!("/api/cash/sessions/{sid}/entries/{ben_buyin}"),
        Some(json!({"amount_cents": 12000, "expected_amount_cents": 10000})),
    );
    assert_eq!(status, 200, "{d}");
    let edited = d["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == ben_buyin)
        .unwrap()
        .clone();
    assert_eq!(edited["original_amount_cents"], 10000);
    assert!(edited["edited_at"].as_i64().unwrap() > 0);
    // Second edit keeps the first-recorded original.
    let (status, d) = server.json(
        "PATCH",
        &format!("/api/cash/sessions/{sid}/entries/{ben_buyin}"),
        Some(json!({"amount_cents": 13000, "expected_amount_cents": 12000})),
    );
    assert_eq!(status, 200, "{d}");
    let edited = d["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == ben_buyin)
        .unwrap()
        .clone();
    assert_eq!(
        edited["original_amount_cents"], 10000,
        "original survives re-edit"
    );

    // Inactive mid-session: Dan seats, buys in, is deactivated;
    // new money in is refused but cashing out still works.
    let d = server.get(&format!("/api/cash/sessions/{sid}"));
    let ben_seat = d["seats_list"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["player_id"] == ben)
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    server.json(
        "DELETE",
        &format!("/api/cash/sessions/{sid}/seats/{ben_seat}"),
        None,
    );
    server.post(
        &format!("/api/cash/sessions/{sid}/seats"),
        json!({"player_id": dan}),
    );
    server.post(
        &format!("/api/cash/sessions/{sid}/entries"),
        json!({"player_id": dan, "kind": "buyin", "amount_cents": 10000}),
    );
    server.json("DELETE", &format!("/api/players/{dan}"), None);
    let (status, _) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/entries"),
        Some(json!({"player_id": dan, "kind": "topup", "amount_cents": 1000})),
    );
    assert_eq!(status, 400, "inactive player cannot put money in");
    // Totals now: in 30000+13000+1000+10000 = 54000, out 0.
    server.post(
        &format!("/api/cash/sessions/{sid}/entries"),
        json!({"player_id": dan, "kind": "cashout", "amount_cents": 10000}),
    );

    let close = format!("/api/cash/sessions/{sid}/close");
    for (body, expected) in [
        (json!({}), "$440.00 is still on the table"),
        (json!({"counted_chips_cents":43975}), "$0.25 short"),
        (json!({"counted_chips_cents":44001}), "$0.01 over"),
    ] {
        let (status, v) = server.json("POST", &close, Some(body));
        assert_eq!(status, 409);
        let warnings = v["warnings"].to_string();
        assert!(
            warnings.contains(expected) && warnings.contains("-$440.00"),
            "{warnings}"
        );
        assert!(!warnings.contains(" cents"), "{warnings}");
        assert_eq!(v["money_on_table_cents"], 44000);
    }

    // M7: counted chips balance the aggregate (44000 on table)
    // but Ann is still seated and stacks are unallocated:
    // close asks specifically, naming the residual, and the
    // detail view says not settle-ready.
    let d = server.get(&format!(
        "/api/cash/sessions/{sid}?counted_chips_cents=44000"
    ));
    assert_eq!(d["balancing"]["balanced"], true);
    assert_eq!(d["balancing"]["settle_ready"], false);
    assert_eq!(d["balancing"]["residual_cents"], -44000);
    assert_eq!(d["balancing"]["seated_count"], 2);
    let (status, v) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/close"),
        Some(json!({"counted_chips_cents": 44000})),
    );
    assert_eq!(
        status, 409,
        "balanced counted close with seated players asks: {v}"
    );
    assert_eq!(v["discrepancy_cents"], 0);
    assert_eq!(v["residual_cents"], -44000);
    assert_eq!(v["settle_ready"], false);
    assert!(v["warnings"].to_string().contains("Ann"), "{v}");
    assert!(v["warnings"].to_string().contains("residual"), "{v}");
    let d = server.post(
        &format!("/api/cash/sessions/{sid}/close"),
        json!({"counted_chips_cents": 44000, "confirm": true}),
    );
    assert_eq!(d["status"], "closed");
    assert_eq!(d["seats_list"].as_array().unwrap().len(), 0);
    assert_eq!(
        d["balancing"]["settle_ready"], false,
        "counted stacks stay unallocated"
    );

    // L3 + part2 M3: reopen clears the stale count, seats stay
    // left, and elapsed excludes the closed gap. The gap here
    // is sub-second, so assert the accounting fields and that
    // elapsed does not jump; the overnight arithmetic itself is
    // unit-tested in src/cash.rs and via import below.
    let closed_elapsed = d["elapsed_secs"].as_i64().unwrap();
    let d = server.post(&format!("/api/cash/sessions/{sid}/reopen"), json!({}));
    assert_eq!(d["status"], "open");
    assert!(d["counted_chips_cents"].is_null());
    assert!(d["balancing"]["discrepancy_cents"].is_null());
    assert_eq!(d["seats_list"].as_array().unwrap().len(), 0);
    assert!(
        d["elapsed_secs"].as_i64().unwrap() <= closed_elapsed + 2,
        "{d}"
    );

    // L12: summary CSV counts voided entries separately; both
    // CSVs carry a BOM. Void Ben's top-up first (reopen first
    // is already done above).
    let d = server.get(&format!("/api/cash/sessions/{sid}"));
    let ben_topup = d["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["player_id"] == ben && e["kind"] == "topup")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    server.post(
        &format!("/api/cash/sessions/{sid}/entries/{ben_topup}/void"),
        json!({}),
    );
    let d = server.get(&format!("/api/cash/sessions/{sid}"));
    let ben_row = player(&d, ben);
    assert_eq!(ben_row["entry_count"], 1, "counting entries only");
    assert_eq!(ben_row["voided_entry_count"], 1);
    let (status, _, body) = server.raw(
        "GET",
        &format!("/api/cash/sessions/{sid}/summary.csv"),
        None,
        "text/csv",
    );
    assert_eq!(status, 200);
    let summary = String::from_utf8(body).unwrap();
    assert!(summary.starts_with('\u{feff}'), "BOM: {summary:?}");
    assert!(summary.contains("entries,voided_entries"), "{summary}");
    assert!(
        summary
            .lines()
            .any(|l| l.starts_with("Ben,") && l.ends_with(",1,1")),
        "Ben 1 counting + 1 voided: {summary}"
    );
    let (status, _, body) = server.raw(
        "GET",
        &format!("/api/cash/sessions/{sid}/entries.csv"),
        None,
        "text/csv",
    );
    assert_eq!(status, 200);
    let ledger = String::from_utf8(body).unwrap();
    assert!(ledger.starts_with('\u{feff}'), "BOM: {ledger:?}");
    assert!(
        ledger.contains("edited_at_unix,original_amount"),
        "{ledger}"
    );
    assert!(
        ledger.contains(",100.00"),
        "original amount in ledger CSV: {ledger}"
    );

    // Part2 M3 via import: a legacy closed session with a player
    // still marked seated, reopened a day later in wall-clock
    // terms, must not accrue the gap. Import with known times:
    // opened t, closed t+3600, Ann seated from t. Reopening now
    // banks ~now-(t+3600) as closed gap; elapsed stays ~3600
    // and Ann's seated time stays 3600, not years.
    let (status, _, body) = server.raw(
        "GET",
        "/api/data/export?scope=all",
        None,
        "application/json",
    );
    assert_eq!(status, 200);
    let mut archive: Value = serde_json::from_slice(&body).unwrap();
    let t: i64 = 1_700_000_000;
    archive["cash"] = json!({
        "sessions": [
            { "id": 71, "name": "Legacy closed", "seats": 9, "status": "closed",
              "opened_at": t, "closed_at": t + 3_600,
              "counted_chips_cents": 10000, "close_discrepancy_cents": 0 }
        ],
        "seats": [
            { "id": 1, "session_id": 71, "player_id": ann, "seat_no": 1,
              "status": "seated", "joined_at": t }
        ],
        "entries": [
            { "id": 1, "session_id": 71, "player_id": ann, "kind": "buyin",
              "amount_cents": 10000, "created_at": t + 60 }
        ]
    });
    let dest = Server::start(None);
    let (status, report) = dest.json("POST", "/api/data/import?apply=true", Some(archive));
    assert_eq!(status, 200, "{report}");
    let sessions = dest.get("/api/cash/sessions");
    let legacy_id = sessions["sessions"][0]["id"].as_i64().unwrap();
    assert_eq!(sessions["sessions"][0]["elapsed_secs"], 3_600);
    let d = dest.post(&format!("/api/cash/sessions/{legacy_id}/reopen"), json!({}));
    assert_eq!(d["status"], "open");
    assert!(
        d["closed_gap_secs"].as_i64().unwrap() > 86_400,
        "overnight-plus gap banked: {d}"
    );
    assert!(
        (3_600..=3_602).contains(&d["elapsed_secs"].as_i64().unwrap()),
        "elapsed excludes the closed gap: {d}"
    );
    assert_eq!(
        d["seats_list"].as_array().unwrap().len(),
        0,
        "legacy seated row ended at old close"
    );
    let dest_players = dest.get("/api/players?all=1");
    let dest_ann = dest_players["players"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Ann")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let ann_row = player(&d, dest_ann);
    assert_eq!(
        ann_row["seated_secs"], 3_600,
        "seated time excludes the gap"
    );
    assert_eq!(ann_row["hourly_cents"], -10_000, "-$100 over 1h");
    assert!(d["counted_chips_cents"].is_null(), "stale count cleared");
    // Re-close and confirm elapsed/seated still exclude the gap,
    // and the export carries closed_gap_secs + edit audit fields.
    let d = dest.post(
        &format!("/api/cash/sessions/{legacy_id}/close"),
        json!({"counted_chips_cents": 10000, "confirm": true}),
    );
    assert_eq!(d["status"], "closed");
    assert!(
        (3_600..=3_605).contains(&d["elapsed_secs"].as_i64().unwrap()),
        "{d}"
    );
    let (status, _, body) = dest.raw(
        "GET",
        "/api/data/export?scope=all",
        None,
        "application/json",
    );
    assert_eq!(status, 200);
    let archive: Value = serde_json::from_slice(&body).unwrap();
    assert!(
        archive["cash"]["sessions"][0]["closed_gap_secs"]
            .as_i64()
            .unwrap()
            > 86_400,
        "closed gap travels in export: {archive}"
    );
}

#[test]
fn cash_module_disabled_404s_and_skips_transfer() {
    let server = Server::start_args(None, &["--no-cash"]);
    assert_eq!(server.get("/api/features")["cash"], false);
    for path in ["/admin/cash", "/api/cash/sessions", "/api/cash/sessions/1"] {
        let (status, _, _) = server.raw("GET", path, None, "application/json");
        assert_eq!(status, 404, "GET {path} with cash disabled");
    }
    let (status, _) = server.json("POST", "/api/cash/sessions", Some(json!({"name": "Nope"})));
    assert_eq!(status, 404, "cash mutation with module disabled");

    // Export omits cash; importing a file that carries it skips
    // the section with a note and imports the rest.
    let players = server.add_players(&["Ann"]);
    let _ = players;
    let (status, _, body) = server.raw(
        "GET",
        "/api/data/export?scope=all",
        None,
        "application/json",
    );
    assert_eq!(status, 200);
    let mut archive: Value = serde_json::from_slice(&body).unwrap();
    assert!(
        archive.get("cash").is_none(),
        "export omits cash while disabled"
    );
    archive["cash"] = json!({
        "sessions": [{
            "id": 1, "name": "Imported cash", "stakes_label": "1/2",
            "seats": 9, "status": "closed", "opened_at": 1700000000,
            "closed_at": 1700003600
        }],
        "seats": [],
        "entries": [{
            "id": 1, "session_id": 1,
            "player_id": archive["players"][0]["id"],
            "kind": "buyin", "amount_cents": 10000,
            "created_at": 1700000100
        }]
    });
    let (status, report) = server.json("POST", "/api/data/import?apply=true", Some(archive));
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["cash_sessions"]["added"], 0);
    assert!(
        report["skipped"]
            .to_string()
            .contains("cash module disabled"),
        "import report names the skipped cash data: {report}"
    );
}

#[test]
fn cash_extras_stats_csv_season_link_and_gating() {
    // Deterministic durations come from importing sessions with
    // known timestamps: Ann plays two season-linked sessions
    // (3h + 1h seated, +$60 then -$50), Ben one (2h, -$60), and
    // Cat waitlists through the first (not a played session)
    // before playing the second (2h, +$50).
    let server = Server::start(None);
    let season = server.post("/api/seasons", json!({ "name": "Winter" }));
    let season_id = season["season"]["id"].as_i64().unwrap();
    let players = server.add_players(&["Ann", "Ben", "Cat"]);
    let (ann, ben, cat) = (players[0], players[1], players[2]);

    // A finished season tournament so the standings have rows;
    // Cat is cash-only and must not gain a standings row.
    let tid = server.start_tournament("NLHE $100 Re-Entry", &[ann, ben], Some(season_id));
    server.bust(tid, ben, ann);
    server.post(&format!("/api/tournaments/{tid}/finalize"), json!({}));

    let (status, _, body) = server.raw(
        "GET",
        "/api/data/export?scope=all",
        None,
        "application/json",
    );
    assert_eq!(status, 200);
    let mut archive: Value = serde_json::from_slice(&body).unwrap();
    let t: i64 = 1_700_000_000;
    archive["cash"] = json!({
        "sessions": [
            { "id": 41, "name": "Friday cash", "stakes_label": "1/2",
              "seats": 9, "status": "closed", "season_id": season_id,
              "opened_at": t, "closed_at": t + 14_400 },
            { "id": 42, "name": "Saturday cash", "stakes_label": "1/2",
              "seats": 9, "status": "closed", "season_id": season_id,
              "opened_at": t + 86_400, "closed_at": t + 86_400 + 7_200 }
        ],
        "seats": [
            // Ann: 1h, left, back for the last 2h (still seated
            // at close, so the stint caps at closed_at).
            { "id": 1, "session_id": 41, "player_id": ann, "seat_no": 1,
              "status": "left", "joined_at": t, "left_at": t + 3_600 },
            { "id": 2, "session_id": 41, "player_id": ann, "seat_no": 1,
              "status": "seated", "joined_at": t + 7_200 },
            { "id": 3, "session_id": 41, "player_id": ben, "seat_no": 2,
              "status": "left", "joined_at": t, "left_at": t + 7_200 },
            // Cat only waitlisted on Friday: no seated time, and
            // Friday is not one of her played sessions.
            { "id": 4, "session_id": 41, "player_id": cat,
              "status": "left", "joined_at": t, "left_at": t + 1_800 },
            { "id": 5, "session_id": 42, "player_id": ann, "seat_no": 1,
              "status": "left", "joined_at": t + 86_400,
              "left_at": t + 86_400 + 3_600 },
            { "id": 6, "session_id": 42, "player_id": cat, "seat_no": 2,
              "status": "left", "joined_at": t + 86_400,
              "left_at": t + 86_400 + 7_200 }
        ],
        "entries": [
            { "id": 1, "session_id": 41, "player_id": ann, "kind": "buyin",
              "amount_cents": 10_000, "created_at": t + 60 },
            { "id": 2, "session_id": 41, "player_id": ann, "kind": "cashout",
              "amount_cents": 16_000, "created_at": t + 14_000 },
            { "id": 3, "session_id": 41, "player_id": ben, "kind": "buyin",
              "amount_cents": 10_000, "created_at": t + 60 },
            { "id": 4, "session_id": 41, "player_id": ben, "kind": "cashout",
              "amount_cents": 4_000, "created_at": t + 7_200 },
            { "id": 5, "session_id": 42, "player_id": ann, "kind": "buyin",
              "amount_cents": 10_000, "created_at": t + 86_460 },
            { "id": 6, "session_id": 42, "player_id": ann, "kind": "cashout",
              "amount_cents": 5_000, "created_at": t + 86_400 + 3_600 },
            { "id": 7, "session_id": 42, "player_id": cat, "kind": "buyin",
              "amount_cents": 5_000, "created_at": t + 86_460 },
            { "id": 8, "session_id": 42, "player_id": cat, "kind": "cashout",
              "amount_cents": 10_000, "created_at": t + 86_400 + 7_200 }
        ]
    });
    let (status, report) = server.json("POST", "/api/data/import?apply=true", Some(archive));
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["cash_sessions"]["added"], 2);

    let sessions = server.get("/api/cash/sessions");
    let friday = sessions["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "Friday cash")
        .unwrap()
        .clone();
    let friday_id = friday["id"].as_i64().unwrap();
    assert_eq!(friday["season_id"], season_id);
    assert_eq!(friday["elapsed_secs"], 14_400, "closed session duration");

    let detail = server.get(&format!("/api/cash/sessions/{friday_id}"));
    assert_eq!(detail["elapsed_secs"], 14_400);
    let ann_row = player(&detail, ann);
    assert_eq!(
        ann_row["seated_secs"], 10_800,
        "two stints summed, capped at close"
    );
    assert_eq!(ann_row["hourly_cents"], 2_000, "+$60 over 3h");
    let ben_row = player(&detail, ben);
    assert_eq!(ben_row["seated_secs"], 7_200);
    assert_eq!(ben_row["hourly_cents"], -3_000, "-$60 over 2h");
    let cat_row = player(&detail, cat);
    assert_eq!(
        cat_row["seated_secs"], 0,
        "waitlist time is not seated time"
    );
    assert_eq!(
        cat_row["hourly_cents"],
        Value::Null,
        "no rate at zero duration"
    );

    // Player history stats (admin caller: no PIN on this server).
    let ann_stats = server.get(&format!("/api/players/{ann}/stats"));
    let cash = &ann_stats["cash"];
    assert_eq!(cash["sessions"], 2);
    assert_eq!(cash["net_cents"], 1_000);
    assert_eq!(cash["seated_secs"], 14_400);
    assert_eq!(cash["hourly_cents"], 250, "+$10 over 4h");
    assert_eq!(cash["best_session"]["name"], "Friday cash");
    assert_eq!(cash["best_session"]["net_cents"], 6_000);
    assert_eq!(cash["worst_session"]["name"], "Saturday cash");
    assert_eq!(cash["worst_session"]["net_cents"], -5_000);
    assert_eq!(cash["history"].as_array().unwrap().len(), 2);
    assert_eq!(cash["history"][0]["name"], "Saturday cash", "newest first");
    let cat_stats = server.get(&format!("/api/players/{cat}/stats"));
    assert_eq!(
        cat_stats["cash"]["sessions"], 1,
        "waitlist-only Friday excluded"
    );
    assert_eq!(cat_stats["cash"]["net_cents"], 5_000);
    assert_eq!(cat_stats["cash"]["hourly_cents"], 2_500);

    // Roster summaries for Admin -> Players.
    let roster = server.get("/api/cash/players/stats");
    let roster_rows = roster["players"].as_array().unwrap();
    assert_eq!(roster_rows.len(), 3);
    let roster_ann = roster_rows.iter().find(|p| p["player_id"] == ann).unwrap();
    assert_eq!(roster_ann["sessions"], 2);
    assert_eq!(roster_ann["hourly_cents"], 250);

    // Season page data: cash net column on standings rows, the
    // linked sessions, and cash totals incl. cash-only Cat.
    let standings = server.get(&format!("/api/seasons/{season_id}/standings"));
    let rows = standings["standings"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "cash-only Cat gains no standings row");
    let row_ann = rows.iter().find(|r| r["player_id"] == ann).unwrap();
    assert_eq!(row_ann["cash_net_cents"], 1_000);
    let row_ben = rows.iter().find(|r| r["player_id"] == ben).unwrap();
    assert_eq!(row_ben["cash_net_cents"], -6_000);
    assert_eq!(standings["cash"]["sessions"].as_array().unwrap().len(), 2);
    let cash_players = standings["cash"]["players"].as_array().unwrap();
    assert_eq!(cash_players.len(), 3);
    assert_eq!(cash_players[0]["name"], "Cat", "sorted by cash net");
    assert_eq!(cash_players[0]["net_cents"], 5_000);

    // CSV exports: ledger rows and per-player summary.
    let (status, headers, body) = server.raw(
        "GET",
        &format!("/api/cash/sessions/{friday_id}/entries.csv"),
        None,
        "text/csv",
    );
    assert_eq!(status, 200);
    assert!(headers["content-type"].contains("text/csv"), "{headers:?}");
    assert!(
        headers["content-disposition"].contains("friday-cash-cash-entries.csv"),
        "{headers:?}"
    );
    let entries_csv = String::from_utf8(body).unwrap();
    assert!(entries_csv.starts_with(
        "\u{feff}entry_id,created_at_unix,player,kind,amount,chips,note,voided,voided_at_unix,edited_at_unix,original_amount\n"
    ), "{entries_csv:?}");
    assert!(entries_csv.contains(",Ann,buyin,100.00,"), "{entries_csv}");
    assert!(entries_csv.contains(",Ben,cashout,40.00,"), "{entries_csv}");
    assert_eq!(entries_csv.lines().count(), 5, "header + 4 entries");

    let (status, _, body) = server.raw(
        "GET",
        &format!("/api/cash/sessions/{friday_id}/summary.csv"),
        None,
        "text/csv",
    );
    assert_eq!(status, 200);
    let summary_csv = String::from_utf8(body).unwrap();
    assert!(summary_csv.starts_with(
        "\u{feff}player,seat_status,in,out,adjustments,net,seated_hours,seated_secs,hourly,entries,voided_entries\n"
    ), "{summary_csv:?}");
    // Ann was still seated at the close in the legacy file; the
    // import ends the stint there, so she reads left with the
    // same seated time.
    assert!(
        summary_csv.contains("Ann,left,100.00,160.00,0.00,60.00,3.00,10800,20.00,2,0"),
        "{summary_csv}"
    );
    assert!(
        summary_csv.contains("Ben,left,100.00,40.00,0.00,-60.00,2.00,7200,-30.00,2,0"),
        "{summary_csv}"
    );
    assert!(
        summary_csv.contains("Cat,left,0.00,0.00,0.00,0.00,0.00,0,,0,0"),
        "blank hourly at zero seated time: {summary_csv}"
    );
    let (status, _) = server.json("GET", "/api/cash/sessions/99999/entries.csv", None);
    assert_eq!(status, 404, "CSV of a missing session");

    // Live session: elapsed/seated tick from opened/joined.
    let live = server.post(
        "/api/cash/sessions",
        json!({ "name": "Live cash", "season_id": season_id }),
    );
    let live_id = live["id"].as_i64().unwrap();
    assert_eq!(live["season_id"], season_id, "season link set at create");
    assert!(live["elapsed_secs"].as_i64().unwrap() < 60);
    server.post(
        &format!("/api/cash/sessions/{live_id}/seats"),
        json!({ "player_id": ann }),
    );
    let live_detail = server.get(&format!("/api/cash/sessions/{live_id}"));
    let live_ann = player(&live_detail, ann);
    assert!(live_ann["seated_secs"].as_i64().unwrap() < 60);
    assert_eq!(
        live_ann["hourly_cents"],
        Value::Null,
        "no hourly rate under 15 minutes seated"
    );
    // Unlink/relink by patch; a bogus season is a 404.
    let (status, patched) = server.json(
        "PATCH",
        &format!("/api/cash/sessions/{live_id}"),
        Some(json!({ "season_id": null })),
    );
    assert_eq!(status, 200, "{patched}");
    assert_eq!(patched["season_id"], Value::Null);
    let (status, _) = server.json(
        "PATCH",
        &format!("/api/cash/sessions/{live_id}"),
        Some(json!({ "season_id": 99999 })),
    );
    assert_eq!(status, 404, "unknown season");
    // Remove the live session (no entries yet) so the export
    // below carries exactly the two imported sessions.
    let (status, _) = server.json("DELETE", &format!("/api/cash/sessions/{live_id}"), None);
    assert_eq!(status, 200);

    // The season link travels in exports and lands on import.
    let (status, _, body) = server.raw(
        "GET",
        "/api/data/export?scope=all",
        None,
        "application/json",
    );
    assert_eq!(status, 200);
    let archive: Value = serde_json::from_slice(&body).unwrap();
    assert!(
        archive["cash"]["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "Friday cash" && s["season_id"] == season_id),
        "export carries the season link"
    );
    let dest = Server::start(None);
    let (status, report) = dest.json("POST", "/api/data/import?apply=true", Some(archive));
    assert_eq!(status, 200, "{report}");
    let dest_sessions = dest.get("/api/cash/sessions");
    let dest_friday = dest_sessions["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "Friday cash")
        .unwrap()
        .clone();
    let dest_seasons = dest.get("/api/seasons");
    let dest_season_id = dest_seasons["seasons"][0]["id"].as_i64().unwrap();
    assert_eq!(
        dest_friday["season_id"], dest_season_id,
        "season link remapped on import"
    );
    let dest_players = dest.get("/api/players?all=1");
    let dest_ann = dest_players["players"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Ann")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let dest_stats = dest.get(&format!("/api/players/{dest_ann}/stats"));
    assert_eq!(
        dest_stats["cash"]["sessions"], 2,
        "history survives the trip"
    );
    assert_eq!(dest_stats["cash"]["net_cents"], 1_000);

    // Module gating: with cash off the new endpoints 404 and the
    // player/season payloads carry no cash at all.
    let no_cash = Server::start_args(None, &["--no-cash"]);
    let no_cash_players = no_cash.add_players(&["Ann"]);
    let no_cash_season = no_cash.post("/api/seasons", json!({ "name": "Winter" }));
    let no_cash_season_id = no_cash_season["season"]["id"].as_i64().unwrap();
    for path in [
        "/api/cash/players/stats",
        "/api/cash/sessions/1/entries.csv",
        "/api/cash/sessions/1/summary.csv",
    ] {
        let (status, _, _) = no_cash.raw("GET", path, None, "application/json");
        assert_eq!(status, 404, "GET {path} with cash disabled");
    }
    let stats = no_cash.get(&format!("/api/players/{}/stats", no_cash_players[0]));
    assert_eq!(stats["cash"], Value::Null, "no cash stats with module off");
    let standings = no_cash.get(&format!("/api/seasons/{no_cash_season_id}/standings"));
    assert_eq!(standings["cash"], Value::Null);

    // With seasons off, setting a season link is a plain 404
    // (cash alone cannot create one); unlinked sessions work.
    let no_seasons = Server::start_args(None, &["--no-seasons"]);
    let (status, _) = no_seasons.json(
        "POST",
        "/api/cash/sessions",
        Some(json!({ "name": "No season", "season_id": 1 })),
    );
    assert_eq!(status, 404, "season link with seasons disabled");
    let created = no_seasons.post("/api/cash/sessions", json!({ "name": "Plain cash" }));
    let plain_id = created["id"].as_i64().unwrap();
    let (status, _) = no_seasons.json(
        "PATCH",
        &format!("/api/cash/sessions/{plain_id}"),
        Some(json!({ "season_id": 1 })),
    );
    assert_eq!(status, 404, "season link patch with seasons disabled");
    // The other season-link doors are shut too (Dec 21 audit
    // M6): creating a tournament with a season_id, and opening
    // a mixed-night cash session carrying one, are plain 404s —
    // while the unlinked forms keep working.
    let (status, _) = no_seasons.json(
        "POST",
        "/api/tournaments",
        Some(json!({ "profile_id": 1, "season_id": 1 })),
    );
    assert_eq!(status, 404, "tournament season link with seasons disabled");
    let tournament = no_seasons.post("/api/tournaments", json!({ "profile_id": 1 }));
    let tournament_id = tournament["tournament"]["id"].as_i64().unwrap();
    let (status, _) = no_seasons.json(
        "POST",
        &format!("/api/mixed/tournaments/{tournament_id}/cash-sessions"),
        Some(json!({ "season_id": 1 })),
    );
    assert_eq!(status, 404, "mixed season link with seasons disabled");
    let linked = no_seasons.post(
        &format!("/api/mixed/tournaments/{tournament_id}/cash-sessions"),
        json!({}),
    );
    assert_eq!(linked["tournament_id"], tournament_id);
    assert!(linked["season_id"].is_null());

    // Privacy: with a PIN set, a non-admin caller sees no cash
    // stats, no cash column, and cannot fetch the CSVs.
    let mut pinned = Server::start(Some("4242"));
    let (status, headers, _) = pinned.raw(
        "POST",
        "/admin/login",
        Some(br#"{"pin":"4242"}"#),
        "application/json",
    );
    assert_eq!(status, 200);
    pinned.cookie = Some(headers["set-cookie"].split(';').next().unwrap().to_string());
    let pinned_players = pinned.add_players(&["Ann"]);
    let pinned_season = pinned.post("/api/seasons", json!({ "name": "Winter" }));
    let pinned_season_id = pinned_season["season"]["id"].as_i64().unwrap();
    let pinned_session = pinned.post(
        "/api/cash/sessions",
        json!({ "name": "Private cash", "season_id": pinned_season_id }),
    );
    let pinned_session_id = pinned_session["id"].as_i64().unwrap();
    pinned.post(
        &format!("/api/cash/sessions/{pinned_session_id}/seats"),
        json!({ "player_id": pinned_players[0] }),
    );
    pinned.post(
        &format!("/api/cash/sessions/{pinned_session_id}/entries"),
        json!({ "player_id": pinned_players[0], "kind": "buyin", "amount_cents": 10_000 }),
    );
    let admin_stats = pinned.get(&format!("/api/players/{}/stats", pinned_players[0]));
    assert_eq!(
        admin_stats["cash"]["sessions"], 1,
        "admin sees cash history"
    );
    pinned.cookie = None;
    let public_stats = pinned.get(&format!("/api/players/{}/stats", pinned_players[0]));
    assert_eq!(
        public_stats["cash"],
        Value::Null,
        "public caller sees no cash"
    );
    let public_standings = pinned.get(&format!("/api/seasons/{pinned_season_id}/standings"));
    assert_eq!(public_standings["cash"], Value::Null);
    for path in [
        "/api/cash/players/stats".to_string(),
        format!("/api/cash/sessions/{pinned_session_id}/entries.csv"),
        format!("/api/cash/sessions/{pinned_session_id}/summary.csv"),
    ] {
        let (status, _, _) = pinned.raw("GET", &path, None, "application/json");
        assert_eq!(status, 401, "GET {path} without admin session");
    }
}

#[test]
fn season_standings_best_n() {
    let server = Server::start(None);
    let season = server.post(
        "/api/seasons",
        json!({ "name": "Best Of", "best_n_results": 1 }),
    );
    let season_id = season["season"]["id"].as_i64().unwrap();
    let players = server.add_players(&["Ann", "Ben", "Cat"]);
    let (ann, ben, cat) = (players[0], players[1], players[2]);

    // Two events, Ann and Ben win one each and finish second in the other.
    for (winner, second) in [(ann, ben), (ben, ann)] {
        let tid = server.start_tournament("NLHE $100 Re-Entry", &players, Some(season_id));
        server.bust(tid, cat, winner);
        server.bust(tid, second, winner);
        server.post(&format!("/api/tournaments/{tid}/finalize"), json!({}));
    }

    let standings = server.get(&format!("/api/seasons/{season_id}/standings"));
    let rows = standings["standings"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    for row in &rows[..2] {
        assert_eq!(row["events"], 2);
        assert_eq!(row["wins"], 1);
        // Best-1: only the winning score counts (18), not 18 + 15.
        assert_eq!(row["points"].as_f64().unwrap(), 18.0, "{}", row["name"]);
    }
    assert_eq!(rows[2]["name"], "Cat");
    assert_eq!(rows[2]["points"].as_f64().unwrap(), 11.0);

    // Standings CSV agrees.
    let (status, _, body) = server.raw(
        "GET",
        &format!("/api/seasons/{season_id}/standings.csv"),
        None,
        "text/csv",
    );
    assert_eq!(status, 200);
    let csv = String::from_utf8(body).unwrap();
    assert!(csv.starts_with("\u{feff}rank,player,points,events,wins,top3,cashes,spent,won,net\n"));
    assert_eq!(csv.lines().count(), 4);
}

#[test]
fn pwa_manifest_service_worker_and_icons_are_served() {
    let server = Server::start(None);

    // Manifest: parses, carries the installability fields, and every
    // icon it names actually exists at the promised size.
    let (status, headers, body) =
        server.raw("GET", "/manifest.webmanifest", None, "application/json");
    assert_eq!(status, 200);
    assert!(
        headers["content-type"].contains("application/manifest+json"),
        "manifest content type: {}",
        headers["content-type"]
    );
    let manifest: Value = serde_json::from_slice(&body).expect("manifest is JSON");
    assert_eq!(manifest["name"], "Poker Clock — home game manager");
    assert_eq!(manifest["short_name"], "Poker Clock");
    assert_eq!(manifest["start_url"], "/");
    assert_eq!(manifest["scope"], "/");
    assert_eq!(manifest["display"], "standalone");
    assert_eq!(manifest["orientation"], "any");
    assert_eq!(manifest["theme_color"], "#0d1117");
    assert_eq!(manifest["background_color"], "#0d1117");
    let icons = manifest["icons"].as_array().expect("manifest icons");
    let mut purposes = Vec::new();
    for icon in icons {
        let src = icon["src"].as_str().expect("icon src");
        let sizes = icon["sizes"].as_str().expect("icon sizes");
        purposes.push(icon["purpose"].as_str().unwrap_or("any").to_string());
        let (status, headers, body) = server.raw("GET", src, None, "image/png");
        assert_eq!(status, 200, "GET {src}");
        assert_eq!(headers["content-type"], "image/png", "GET {src}");
        assert!(
            headers["cache-control"].contains("max-age="),
            "icon cache header: {}",
            headers["cache-control"]
        );
        // PNG signature + IHDR dimensions match the manifest claim.
        assert_eq!(&body[..8], b"\x89PNG\r\n\x1a\n", "GET {src} is a PNG");
        let width = u32::from_be_bytes(body[16..20].try_into().unwrap());
        let height = u32::from_be_bytes(body[20..24].try_into().unwrap());
        assert_eq!(format!("{width}x{height}"), sizes, "GET {src} size");
    }
    assert!(purposes.iter().any(|p| p == "maskable"), "maskable icon");
    assert!(
        icons.iter().any(|i| i["sizes"] == "192x192")
            && icons.iter().any(|i| i["sizes"] == "512x512"),
        "192 and 512 icons for installability"
    );

    // Apple touch icon (iOS ignores the manifest for home-screen adds).
    let (status, headers, body) = server.raw(
        "GET",
        "/static/icons/apple-touch-icon.png",
        None,
        "image/png",
    );
    assert_eq!(status, 200);
    assert_eq!(headers["content-type"], "image/png");
    let width = u32::from_be_bytes(body[16..20].try_into().unwrap());
    assert_eq!(width, 180);

    // Service worker: root scope, never HTTP-cached, and it must not
    // cache live data.
    let (status, headers, body) = server.raw("GET", "/sw.js", None, "text/javascript");
    assert_eq!(status, 200);
    assert!(
        headers["content-type"].contains("javascript"),
        "sw content type: {}",
        headers["content-type"]
    );
    assert_eq!(headers["cache-control"], "no-cache");
    assert_eq!(headers["service-worker-allowed"], "/");
    let sw = String::from_utf8(body).unwrap();
    assert!(
        sw.contains("addEventListener(\"fetch\""),
        "sw fetch handler"
    );
    assert!(sw.contains("\"/api/\""), "sw excludes the API from caching");
    assert!(sw.contains("/offline.html"), "sw knows the offline page");

    // Offline fallback page.
    let (status, _, body) = server.raw("GET", "/offline.html", None, "text/html");
    assert_eq!(status, 200);
    let offline = String::from_utf8(body).unwrap();
    assert!(
        offline.contains("same Wi-Fi"),
        "offline page explains itself"
    );

    // Pages link the manifest and carry the install meta tags; the
    // clock keeps the display awake.
    let (status, _, body) = server.raw("GET", "/", None, "text/html");
    assert_eq!(status, 200);
    let dashboard = String::from_utf8(body).unwrap();
    assert!(dashboard.contains(r#"<link rel="manifest" href="/manifest.webmanifest">"#));
    assert!(dashboard.contains("theme-color"));
    assert!(dashboard.contains("apple-touch-icon"));
    assert!(
        dashboard.contains("install-card"),
        "dashboard install offer"
    );

    let (status, _, body) = server.raw("GET", "/clock/1", None, "text/html");
    assert_eq!(status, 200);
    let clock = String::from_utf8(body).unwrap();
    assert!(clock.contains("manifest.webmanifest"));
    assert!(clock.contains("wakeLock"), "clock keeps the screen awake");
}

// ---------------------------------------------------------------------------
// HTTPS (self-signed) + dual publish
// ---------------------------------------------------------------------------

struct TlsServer {
    child: Child,
    https_port: u16,
    fingerprint: String,
}

impl Drop for TlsServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn_tls(extra_args: &[&str]) -> TlsServer {
    let mut command = Command::new(env!("CARGO_BIN_EXE_poker-clock"));
    command
        .args([
            "--no-config",
            "--ephemeral",
            "--bind",
            "127.0.0.1",
            "--port",
            "0",
            "--tls",
        ])
        .args(extra_args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in [
        "ADMIN_PIN",
        "PORT",
        "BIND_ADDRESS",
        "DATABASE_PATH",
        "TLS",
        "TLS_CERT",
        "TLS_KEY",
        "TLS_DIR",
        "HTTP_PORT",
        "HTTP_ADMIN",
        "MDNS_NAME",
        "NO_MDNS",
        "LOG_LEVEL",
        "LOG_FILE",
        "LOG_FORMAT",
        "RUST_LOG",
    ] {
        command.env_remove(key);
    }
    let mut child = command.spawn().expect("spawn poker-clock --tls");
    // The listening line is stdout (contract); the rest of the
    // startup banner, fingerprint included, logs to stderr.
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    for stream in [
        Box::new(child.stdout.take().expect("stdout piped")) as Box<dyn Read + Send>,
        Box::new(child.stderr.take().expect("stderr piped")) as Box<dyn Read + Send>,
    ] {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);
    let mut https_port = None;
    let mut fingerprint = None;
    for line in rx {
        // Only the stdout listening line names the HTTPS port. The
        // stderr banner also contains "127.0.0.1:<port>" lines (the
        // plain-HTTP listener, mDNS), and the two reader threads race:
        // matching a bare "127.0.0.1:" could take the HTTP port as the
        // HTTPS port, after which the health poll below can never
        // succeed. Anchor on the full listening-line prefix instead.
        if let Some(rest) = line.split("listening on https://127.0.0.1:").nth(1) {
            if https_port.is_none() {
                https_port = rest.split_whitespace().next().and_then(|p| p.parse().ok());
            }
        }
        if let Some((_, fp)) = line.split_once("SHA-256 fingerprint: ") {
            fingerprint = Some(fp.trim().to_string());
        }
        if https_port.is_some() && fingerprint.is_some() {
            break;
        }
    }
    let server = TlsServer {
        child,
        https_port: https_port.expect("https port in startup output"),
        fingerprint: fingerprint.expect("fingerprint in startup output"),
    };
    // The fingerprint line is printed before either listener serves
    // (the HTTP bind and mDNS registration happen after it), so
    // returning here raced the first request against startup.
    // Poll HTTPS health to a deadline instead. An HTTPS response
    // also proves the HTTP bind was already attempted (main binds
    // HTTP before serving HTTPS), which spawn_tls_dual relies on.
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        if let Some((200, _, _)) =
            try_https_request(server.https_port, "GET", "/health", None, None)
        {
            return server;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "HTTPS server did not become healthy on port {} within 30s",
            server.https_port
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Spawn dual-publish (HTTPS + plain HTTP) and return the HTTP port.
///
/// The HTTP port cannot be ephemeral (`--http-port 0` disables the
/// listener), so it comes from a probe-bind-release `free_port()`.
/// That is a TOCTOU race: a parallel test (or any process) can grab
/// the port before this server binds it, the bind then fails with
/// only a stderr warning, and the first HTTP request is refused —
/// the observed flake. Detect the lost race and respawn on a fresh
/// port: once HTTPS answers, the HTTP bind has been attempted, so
/// HTTP either serves this server's fingerprint, serves someone
/// else, or refuses — the latter two mean respawn. Bounded attempts;
/// this retries process spawn only, never test assertions.
fn spawn_tls_dual(extra_args: &[&str]) -> (TlsServer, u16) {
    for _ in 0..8 {
        let http_port = free_port();
        let http_arg = http_port.to_string();
        let mut args: Vec<&str> = extra_args.to_vec();
        args.extend(["--http-port", &http_arg]);
        let server = spawn_tls(&args);
        match try_http_request(http_port, "GET", "/api/tls", None, None) {
            Some((200, _, body)) if body.contains(&server.fingerprint) => {
                return (server, http_port);
            }
            // Wrong server on the port, or bind lost and refused:
            // drop (kills) this instance and try a fresh port.
            _ => drop(server),
        }
    }
    panic!("could not claim an HTTP port for dual publish after 8 attempts");
}

#[derive(Debug)]
struct AcceptAnyCert;

impl rustls::client::danger::ServerCertVerifier for AcceptAnyCert {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    #[allow(deprecated)]
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// HTTPS GET accepting the self-signed cert. Returns (status, body).
fn https_get(port: u16, path: &str) -> (u16, String) {
    let (status, _, body) = https_request(port, "GET", path, None, None);
    (status, body)
}

/// HTTPS request accepting the self-signed cert.
/// Returns (status, lowercase headers, body).
fn https_request(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    cookie: Option<&str>,
) -> (u16, HashMap<String, String>, String) {
    try_https_request(port, method, path, body, cookie)
        .unwrap_or_else(|| panic!("{method} {path} on HTTPS port {port} failed"))
}

/// Non-panicking variant for readiness/port-race probing.
#[allow(deprecated)] // ring provider helpers
fn try_https_request(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    cookie: Option<&str>,
) -> Option<(u16, HashMap<String, String>, String)> {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let config = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(std::sync::Arc::new(AcceptAnyCert))
        .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
    let conn = rustls::ClientConnection::new(std::sync::Arc::new(config), name).ok()?;
    let sock = TcpStream::connect(("127.0.0.1", port)).ok()?;
    sock.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    let mut stream = rustls::StreamOwned::new(conn, sock);
    let mut request =
        format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n");
    if let Some(cookie) = cookie {
        request.push_str(&format!("Cookie: {cookie}\r\n"));
    }
    if let Some(body) = body {
        request.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        ));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).ok()?;
    if let Some(body) = body {
        stream.write_all(body).ok()?;
    }
    let mut response = String::new();
    stream.read_to_string(&mut response).ok()?;
    let status: u16 = response
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())?;
    let (head, body) = response
        .split_once("\r\n\r\n")
        .map(|(h, b)| (h.to_string(), b.to_string()))
        .unwrap_or_default();
    let mut headers = HashMap::new();
    for line in head.lines().skip(1) {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_lowercase(), value.trim().to_string());
        }
    }
    Some((status, headers, body))
}

fn http_get(port: u16, path: &str) -> (u16, String) {
    let (status, _, body) = http_request(port, "GET", path, None, None);
    (status, body)
}

fn http_request(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    cookie: Option<&str>,
) -> (u16, HashMap<String, String>, String) {
    try_http_request(port, method, path, body, cookie)
        .unwrap_or_else(|| panic!("{method} {path} on HTTP port {port} failed"))
}

/// Non-panicking variant for readiness/port-race probing.
fn try_http_request(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    cookie: Option<&str>,
) -> Option<(u16, HashMap<String, String>, String)> {
    let (status, headers, bytes) =
        Server::try_raw_headers(port, cookie, method, path, body, "application/json", &[])?;
    Some((status, headers, String::from_utf8(bytes).ok()?))
}

/// Probe-bind-release a port. Racy by construction — only used via
/// spawn_tls_dual, which detects a lost race and respawns.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[test]
fn tls_self_signed_dual_publish_and_persistence() {
    let dir = std::env::temp_dir().join(format!(
        "poker-clock-tls-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let dir_arg = dir.to_string_lossy().into_owned();

    // First run: generates the cert, serves HTTPS + HTTP (dual publish).
    let (server, http_port) = spawn_tls_dual(&["--tls-dir", &dir_arg]);
    assert_eq!(
        server.fingerprint.split(':').count(),
        32,
        "SHA-256 fingerprint"
    );
    let port = server.https_port;
    let (status, headers, _) = http_request(port, "GET", "/clock/5?view=a%20b&sound=1", None, None);
    assert_eq!(status, 307);
    assert_eq!(
        headers["location"],
        format!("https://127.0.0.1:{port}/clock/5?view=a%20b&sound=1")
    );
    let host = format!("pokerclock.local:{port}");
    let (status, headers, _) = Server::try_raw_headers(
        port,
        None,
        "HEAD",
        "/admin",
        None,
        "text/html",
        &[("Host", &host)],
    )
    .unwrap();
    assert_eq!(status, 307);
    assert_eq!(headers["location"], format!("https://{host}/admin"));
    let (status, headers, _) = http_request(port, "POST", "/api/players", None, None);
    assert_eq!(status, 400);
    assert!(!headers.contains_key("location"));
    assert!(dir.join("cert.pem").exists());
    assert!(dir.join("key.pem").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join("key.pem"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "private key permissions");
    }

    let (status, body) = https_get(server.https_port, "/health");
    assert_eq!((status, body.trim()), (200, "ok"));
    let (status, body) = https_get(server.https_port, "/manifest.webmanifest");
    assert_eq!(status, 200);
    assert!(body.contains("\"Poker Clock\""), "manifest over HTTPS");
    let (status, body) = https_get(server.https_port, "/api/tls");
    assert_eq!(status, 200);
    let tls_status: Value = serde_json::from_str(body.trim()).expect("tls status JSON");
    assert_eq!(tls_status["enabled"], true);
    assert_eq!(tls_status["fingerprint"], server.fingerprint);
    assert_eq!(tls_status["generated"], true);
    let (status, body) = https_get(server.https_port, "/cert.pem");
    assert_eq!(status, 200);
    assert!(body.contains("BEGIN CERTIFICATE"));
    assert!(!body.contains("PRIVATE KEY"), "key must never be served");

    // TV side: same app over plain HTTP, same state.
    let (status, body) = http_get(http_port, "/health");
    assert_eq!((status, body.trim()), (200, "ok"));
    let (status, body) = http_get(http_port, "/api/tls");
    assert_eq!(status, 200);
    assert!(
        body.contains(&server.fingerprint),
        "same state on HTTP side"
    );
    let fingerprint = server.fingerprint.clone();
    drop(server);

    // Restart with the same tls-dir: fingerprint is stable (cert reused).
    let server = spawn_tls(&["--tls-dir", &dir_arg, "--http-port", "0"]);
    assert_eq!(server.fingerprint, fingerprint, "stable fingerprint");
    let (status, _) = https_get(server.https_port, "/health");
    assert_eq!(status, 200);
    drop(server);

    // Bring-your-own paths: reuse the generated pair explicitly.
    let cert = dir.join("cert.pem").to_string_lossy().into_owned();
    let key = dir.join("key.pem").to_string_lossy().into_owned();
    let server = spawn_tls(&["--tls-cert", &cert, "--tls-key", &key, "--http-port", "0"]);
    assert_eq!(server.fingerprint, fingerprint);
    let (status, body) = https_get(server.https_port, "/api/tls");
    assert_eq!(status, 200);
    let tls_status: Value = serde_json::from_str(body.trim()).expect("tls status JSON");
    assert_eq!(tls_status["generated"], false);
    drop(server);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn http_listener_is_public_only_unless_http_admin() {
    let dir = std::env::temp_dir().join(format!(
        "poker-clock-auth-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let dir_arg = dir.to_string_lossy().into_owned();
    let (server, http_port) = spawn_tls_dual(&["--tls-dir", &dir_arg, "--admin-pin", "4242"]);

    // Login over HTTPS: Secure session cookie, PIN not inside.
    let (status, headers, _) = https_request(
        server.https_port,
        "POST",
        "/admin/login",
        Some(br#"{"pin":"4242"}"#),
        None,
    );
    assert_eq!(status, 200);
    let set_cookie = &headers["set-cookie"];
    assert!(set_cookie.starts_with("admin_session="), "{set_cookie}");
    assert!(set_cookie.contains("Secure"), "{set_cookie}");
    assert!(set_cookie.contains("HttpOnly"), "{set_cookie}");
    assert!(
        !set_cookie.starts_with("admin_session=4242"),
        "{set_cookie}"
    );
    let cookie = set_cookie.split(';').next().unwrap().to_string();

    // A6: the plain-HTTP TV listener is public/read-only by default.
    // Public pages still work there...
    let (status, body) = http_get(http_port, "/health");
    assert_eq!((status, body.trim()), (200, "ok"));
    let (status, _) = http_get(http_port, "/api/dashboard");
    assert_eq!(status, 200, "public API on HTTP listener");
    // ...but login, admin pages and mutations are refused, even with
    // a valid HTTPS session cookie presented in cleartext.
    let (status, _, body) = http_request(
        http_port,
        "POST",
        "/admin/login",
        Some(br#"{"pin":"4242"}"#),
        None,
    );
    assert_eq!(status, 403, "no PIN login over HTTP: {body}");
    assert!(body.contains("HTTPS-only"), "{body}");
    let (status, _, _) = http_request(
        http_port,
        "POST",
        "/api/players",
        Some(br#"{"name":"Ann"}"#),
        Some(&cookie),
    );
    assert_eq!(status, 403, "no mutations over HTTP, cookie or not");
    let (status, _) = http_get(http_port, "/admin");
    assert_eq!(status, 403, "no admin pages over HTTP");
    let (status, _, _) = http_request(http_port, "GET", "/api/data/export", None, Some(&cookie));
    assert_eq!(status, 403, "no admin export over HTTP");
    let (status, _, _) = http_request(http_port, "GET", "/api/cast/devices", None, Some(&cookie));
    assert_eq!(status, 403, "no cast discovery over HTTP");
    // Every admin GET family is blocked by construction (the
    // admin routers refuse TV-port requests), not by a path
    // denylist — Dec 21 audit part 3 M1: cash/settle/mixed/
    // credit GETs used to fall through to a 401 (and, in no-PIN
    // mode, to cleartext data incl. settle payment handles).
    for path in [
        "/api/cash/sessions",
        "/api/cash/sessions/1",
        "/api/cash/players/stats",
        "/api/cash/sessions/1/entries.csv",
        "/api/cash/sessions/1/summary.csv",
        "/api/cash/sessions/1/settle",
        "/api/cash/sessions/1/settle.txt",
        "/api/tournaments/1/settle",
        "/api/tournaments/1/settle.txt",
        "/api/tournaments/1/desk",
        "/api/tournaments/1/credit",
        "/api/mixed/tournaments/1",
        "/api/mixed/cash-sessions/1/combined",
        "/api/mixed/cash-sessions/1/settle",
        "/api/mixed/cash-sessions/1/settle.txt",
        "/api/credit",
        "/api/credit/players/1",
        "/api/credit/players/1/statement.txt",
        "/api/credit/statements.txt",
        "/api/sounds",
        "/api/update",
        "/admin/cash",
        "/admin/data",
        "/admin/login",
    ] {
        let (status, _, _) = http_request(http_port, "GET", path, None, Some(&cookie));
        assert_eq!(status, 403, "no admin GET {path} over HTTP");
    }
    // Public GETs that share a prefix with admin routes still
    // serve (routing is by router + method, not by prefix):
    // player stats render public-only (cookie stripped), the
    // QR endpoint is core, and a missing sound is a plain 404.
    let (status, _) = http_get(http_port, "/api/features");
    assert_eq!(status, 200, "features on HTTP listener");
    let (status, _) = http_get(http_port, "/api/qr.svg?path=/tv");
    assert_eq!(status, 200, "QR on HTTP listener");
    let (status, _) = http_get(http_port, "/api/players/1/stats");
    assert_eq!(
        status, 404,
        "public player stats route on HTTP (no such player)"
    );
    let (status, _) = http_get(http_port, "/api/sounds/1");
    assert_eq!(status, 404, "public sound route on HTTP (no such sound)");
    // The /tv kiosk is public TV furniture and stays reachable.
    let (status, _) = http_get(http_port, "/tv");
    assert_eq!(status, 200, "/tv picker on HTTP listener");
    // The same cookie still works where it belongs: HTTPS.
    let (status, _, _) = https_request(
        server.https_port,
        "POST",
        "/api/players",
        Some(br#"{"name":"Ann"}"#),
        Some(&cookie),
    );
    assert_eq!(status, 200, "admin mutation over HTTPS");
    drop(server);

    // --http-admin is the explicit opt-in to the old behaviour:
    // full admin over plain HTTP, non-Secure cookie and all.
    let (server, http_port) =
        spawn_tls_dual(&["--tls-dir", &dir_arg, "--admin-pin", "4242", "--http-admin"]);
    let (status, headers, _) = http_request(
        http_port,
        "POST",
        "/admin/login",
        Some(br#"{"pin":"4242"}"#),
        None,
    );
    assert_eq!(status, 200, "HTTP login with --http-admin");
    let set_cookie = &headers["set-cookie"];
    assert!(set_cookie.starts_with("admin_session="), "{set_cookie}");
    assert!(!set_cookie.contains("Secure"), "{set_cookie}");
    let cookie = set_cookie.split(';').next().unwrap().to_string();
    let (status, _, _) = http_request(
        http_port,
        "POST",
        "/api/players",
        Some(br#"{"name":"Ben"}"#),
        Some(&cookie),
    );
    assert_eq!(status, 200, "HTTP mutation with --http-admin");

    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cert_download_never_serves_private_key_from_combined_bundle() {
    // A1: a bring-your-own cert file that is a combined cert+key PEM
    // (a shape many providers produce) must not leak the key via the
    // public /cert.pem download.
    let dir = std::env::temp_dir().join(format!(
        "poker-clock-bundle-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let dir_arg = dir.to_string_lossy().into_owned();
    let server = spawn_tls(&["--tls-dir", &dir_arg, "--http-port", "0"]);
    let fingerprint = server.fingerprint.clone();
    drop(server);

    let cert = std::fs::read_to_string(dir.join("cert.pem")).unwrap();
    let key = std::fs::read_to_string(dir.join("key.pem")).unwrap();
    assert!(key.contains("PRIVATE KEY"));
    let bundle_path = dir.join("bundle.pem");
    std::fs::write(&bundle_path, format!("{cert}{key}")).unwrap();
    let bundle = bundle_path.to_string_lossy().into_owned();
    let key_arg = dir.join("key.pem").to_string_lossy().into_owned();
    let (server, http_port) = spawn_tls_dual(&["--tls-cert", &bundle, "--tls-key", &key_arg]);
    assert_eq!(server.fingerprint, fingerprint);
    for (label, (status, body)) in [
        ("https", https_get(server.https_port, "/cert.pem")),
        ("http", http_get(http_port, "/cert.pem")),
    ] {
        assert_eq!(status, 200, "{label}");
        assert!(body.contains("BEGIN CERTIFICATE"), "{label}: {body}");
        assert!(
            !body.contains("PRIVATE KEY"),
            "{label} /cert.pem leaked the private key"
        );
    }
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn player_contact_details_require_admin_and_csrf_guard_blocks_cross_origin() {
    // A3: player emails/notes were public to the whole LAN.
    // A5: mutations relied on SameSite=Lax alone.
    let mut server = Server::start(Some("4242"));
    let (status, headers, _) = server.raw(
        "POST",
        "/admin/login",
        Some(br#"{"pin":"4242"}"#),
        "application/json",
    );
    assert_eq!(status, 200);
    let cookie = headers["set-cookie"].split(';').next().unwrap().to_string();
    server.cookie = Some(cookie.clone());
    let created = server.post(
        "/api/players",
        json!({
            "name": "Alice",
            "nickname": "Al",
            "email": "alice@example.com",
            "notes": "private note: owes $20",
        }),
    );
    let alice = created["player"]["id"].as_i64().unwrap();
    assert_eq!(created["player"]["email"], "alice@example.com");

    // Unauthenticated: identity only, on every public player surface.
    server.cookie = None;
    for path in [
        "/api/players".to_string(),
        "/api/players?all=1".to_string(),
        format!("/api/players/{alice}"),
        format!("/api/players/{alice}/stats"),
    ] {
        let (status, _, body) = server.raw("GET", &path, None, "application/json");
        assert_eq!(status, 200, "{path}");
        let body = String::from_utf8(body).unwrap();
        assert!(body.contains("Alice"), "{path}: {body}");
        assert!(!body.contains("alice@example.com"), "{path} leaked email");
        assert!(!body.contains("private note"), "{path} leaked notes");
        assert!(!body.contains("\"email\""), "{path}: {body}");
        assert!(!body.contains("\"notes\""), "{path}: {body}");
    }
    // The admin session still sees the full record (admin UI + CSV).
    server.cookie = Some(cookie);
    let players = server.get("/api/players?all=1");
    let alice_row = players["players"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == alice)
        .unwrap();
    assert_eq!(alice_row["email"], "alice@example.com");
    assert_eq!(alice_row["notes"], "private note: owes $20");

    // CSRF: a cross-origin simple request riding the cookie is
    // refused even for body-less mutations (duplicate, logout)...
    let host = format!("127.0.0.1:{}", server.port);
    for extra in [
        vec![("Host", host.as_str()), ("Origin", "https://evil.example")],
        // Same host, different port = same-site attacker service.
        vec![("Host", host.as_str()), ("Origin", "http://127.0.0.1:9999")],
        vec![("Host", host.as_str()), ("Sec-Fetch-Site", "cross-site")],
        vec![("Host", host.as_str()), ("Sec-Fetch-Site", "same-site")],
    ] {
        let (status, _, _) = server.raw_headers(
            "POST",
            "/api/profiles/1/duplicate",
            Some(b""),
            "application/x-www-form-urlencoded",
            &extra,
        );
        assert_eq!(status, 403, "cross-origin duplicate refused: {extra:?}");
    }
    let (status, _, _) = server.raw_headers(
        "POST",
        "/admin/logout",
        Some(b""),
        "application/x-www-form-urlencoded",
        &[("Origin", "https://evil.example")],
    );
    assert_eq!(status, 403, "cross-origin logout refused");
    // ...while same-origin browser requests and header-less API
    // clients (curl/scripts) keep working.
    let origin = format!("http://127.0.0.1:{}", server.port);
    let (status, _, _) = server.raw_headers(
        "POST",
        "/api/profiles/1/duplicate",
        Some(b"{}"),
        "application/json",
        &[("Host", host.as_str()), ("Origin", origin.as_str())],
    );
    assert_eq!(status, 200, "same-origin duplicate allowed");
    let (status, _) = server.json("POST", "/api/profiles/1/duplicate", Some(json!({})));
    assert_eq!(status, 200, "no-Origin API client allowed");
    let (status, _) = server.json("POST", "/admin/logout", Some(json!({})));
    assert_eq!(status, 200, "logout still works after refused CSRF");
}

// ---------------------------------------------------------------------------
// WebSocket live feed
//
// The client is hand-rolled over TcpStream like the HTTP harness
// above, so the suite still needs no extra dependencies: an HTTP
// Upgrade handshake, then RFC 6455 frame parsing (server frames are
// unmasked; client frames must be masked).
// ---------------------------------------------------------------------------

enum WsFrame {
    Text(Value),
    Pong(Vec<u8>),
    Close,
}

struct WsClient {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl WsClient {
    fn connect(port: u16, tournament_id: i64) -> WsClient {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect ws");
        stream
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let request = format!(
            "GET /ws/tournaments/{tournament_id} HTTP/1.1\r\n\
             Host: 127.0.0.1\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).unwrap();
        // Read the 101 response headers, keeping any frame bytes that
        // arrived in the same packet.
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let header_end = loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
            match stream.read(&mut chunk) {
                Ok(0) => panic!("server closed during ws handshake"),
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    panic!("timed out during ws handshake")
                }
                Err(e) => panic!("ws handshake read: {e}"),
            }
        };
        let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        assert!(
            head.starts_with("HTTP/1.1 101"),
            "ws upgrade refused: {head}"
        );
        WsClient {
            stream,
            buf: buf.split_off(header_end),
        }
    }

    /// Next complete frame, or None if none arrives within `wait`.
    /// Continuation frames are reassembled; a clean EOF reads as Close.
    fn recv(&mut self, wait: Duration) -> Option<WsFrame> {
        let deadline = std::time::Instant::now() + wait;
        let mut assembled: Vec<u8> = Vec::new();
        let mut assembled_opcode = 0u8;
        loop {
            if let Some((fin, opcode, payload, consumed)) = parse_frame(&self.buf) {
                self.buf.drain(..consumed);
                if opcode == 9 {
                    // Server keepalive ping (browsers pong automatically).
                    self.send(0x0a, &payload);
                    continue;
                }
                if opcode == 0 {
                    assembled.extend_from_slice(&payload);
                    if fin {
                        return Some(frame_from(assembled_opcode, assembled));
                    }
                    continue;
                }
                if !fin {
                    assembled_opcode = opcode;
                    assembled = payload;
                    continue;
                }
                return Some(frame_from(opcode, payload));
            }
            if std::time::Instant::now() >= deadline {
                return None;
            }
            let mut chunk = [0u8; 8192];
            match self.stream.read(&mut chunk) {
                Ok(0) => return Some(WsFrame::Close),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(e) => panic!("ws read: {e}"),
            }
        }
    }

    /// Read text frames until one satisfies `pred` (the running-clock
    /// heartbeat means intermediate frames are expected).
    fn read_state_until(&mut self, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for ws state: {what}"
            );
            match self.recv(Duration::from_millis(500)) {
                Some(WsFrame::Text(state)) if pred(&state) => return state,
                Some(WsFrame::Text(_)) | Some(WsFrame::Pong(_)) | None => {}
                Some(WsFrame::Close) => panic!("ws closed while waiting for: {what}"),
            }
        }
    }

    fn send(&mut self, opcode: u8, payload: &[u8]) {
        // Client frames must be masked (RFC 6455 §5.3).
        let mask = [0x5au8, 0xa5, 0x12, 0x34];
        let mut frame = vec![0x80 | opcode];
        if payload.len() < 126 {
            frame.push(0x80 | payload.len() as u8);
        } else {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        frame.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        self.stream.write_all(&frame).unwrap();
    }
}

fn frame_from(opcode: u8, payload: Vec<u8>) -> WsFrame {
    match opcode {
        1 => WsFrame::Text(
            serde_json::from_slice(&payload)
                .unwrap_or_else(|_| panic!("ws text frame is not JSON")),
        ),
        8 => WsFrame::Close,
        10 => WsFrame::Pong(payload),
        other => panic!("unexpected ws opcode {other}"),
    }
}

/// Parse one frame from the front of `buf`; None means "need more bytes".
fn parse_frame(buf: &[u8]) -> Option<(bool, u8, Vec<u8>, usize)> {
    if buf.len() < 2 {
        return None;
    }
    let fin = buf[0] & 0x80 != 0;
    let opcode = buf[0] & 0x0f;
    let masked = buf[1] & 0x80 != 0;
    let mut len = (buf[1] & 0x7f) as usize;
    let mut offset = 2;
    if len == 126 {
        if buf.len() < offset + 2 {
            return None;
        }
        len = u16::from_be_bytes([buf[offset], buf[offset + 1]]) as usize;
        offset += 2;
    } else if len == 127 {
        if buf.len() < offset + 8 {
            return None;
        }
        len = u64::from_be_bytes(buf[offset..offset + 8].try_into().unwrap()) as usize;
        offset += 8;
    }
    let mask = if masked {
        if buf.len() < offset + 4 {
            return None;
        }
        let mask: [u8; 4] = buf[offset..offset + 4].try_into().unwrap();
        offset += 4;
        Some(mask)
    } else {
        None
    };
    if buf.len() < offset + len {
        return None;
    }
    let mut payload = buf[offset..offset + len].to_vec();
    if let Some(mask) = mask {
        for (i, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[i % 4];
        }
    }
    Some((fin, opcode, payload, offset + len))
}

#[test]
fn websocket_pushes_initial_state_and_broadcasts_mutations() {
    let server = Server::start(None);
    let players = server.add_players(&["Ann", "Ben"]);
    let (ann, ben) = (players[0], players[1]);
    let created = server.post(
        "/api/tournaments",
        json!({
            "profile_id": server.profile_id("NLHE $100 Bounty"),
            "name": "WS test",
        }),
    );
    let tid = created["tournament"]["id"].as_i64().unwrap();
    for player_id in &players {
        server.post(
            &format!("/api/tournaments/{tid}/register"),
            json!({ "player_id": player_id }),
        );
    }

    // Two screens connect: each immediately gets the full state.
    let mut screen_a = WsClient::connect(server.port, tid);
    let mut screen_b = WsClient::connect(server.port, tid);
    for screen in [&mut screen_a, &mut screen_b] {
        let initial = screen.read_state_until("initial state", |_| true);
        assert_eq!(initial["status"], "scheduled");
        assert_eq!(initial["players_remaining"], 2);
    }

    // A clock mutation over HTTP is broadcast to both screens.
    server.clock(tid, json!({ "action": "start" }));
    for screen in [&mut screen_a, &mut screen_b] {
        screen.read_state_until("running after start", |s| s["status"] == "running");
    }

    // So is a bust.
    server.bust(tid, ben, ann);
    for screen in [&mut screen_a, &mut screen_b] {
        let state = screen.read_state_until("one player left", |s| s["players_remaining"] == 1);
        assert_eq!(state["status"], "running");
    }

    // Ping is answered with a pong carrying the same payload, and a
    // stray client text message is ignored rather than fatal.
    screen_a.send(9, b"keepalive");
    screen_a.send(1, b"clients do not send commands");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        assert!(std::time::Instant::now() < deadline, "no pong received");
        match screen_a.recv(Duration::from_millis(500)) {
            Some(WsFrame::Pong(payload)) => {
                assert_eq!(payload, b"keepalive");
                break;
            }
            Some(WsFrame::Text(_)) | None => {}
            Some(WsFrame::Close) => panic!("ws closed before pong"),
        }
    }

    // Disconnecting one screen (close frame, then drop) must not
    // disturb the hub: the other screen still gets the next mutation.
    screen_a.send(8, &[]);
    drop(screen_a);
    server.clock(tid, json!({ "action": "pause" }));
    screen_b.read_state_until("paused after peer disconnect", |s| s["status"] == "paused");
    assert_eq!(
        server.raw("GET", "/health", None, "application/json").0,
        200
    );
}

#[test]
fn websocket_unknown_tournament_errors_and_closes() {
    let server = Server::start(None);
    let mut screen = WsClient::connect(server.port, 999_999);
    match screen.recv(Duration::from_secs(5)) {
        Some(WsFrame::Text(state)) => {
            assert_eq!(state["error"], "tournament not found");
        }
        _ => panic!("expected an error frame for an unknown tournament"),
    }
    match screen.recv(Duration::from_secs(5)) {
        Some(WsFrame::Close) => {}
        _ => panic!("expected the server to close after the error frame"),
    }
}

#[test]
fn websocket_broadcasts_are_isolated_per_tournament() {
    let server = Server::start(None);
    let players = server.add_players(&["Ann", "Ben"]);
    let mut tids = Vec::new();
    for name in ["WS A", "WS B"] {
        let created = server.post(
            "/api/tournaments",
            json!({
                "profile_id": server.profile_id("NLHE $100 Bounty"),
                "name": name,
            }),
        );
        tids.push(created["tournament"]["id"].as_i64().unwrap());
    }
    let (tid_a, tid_b) = (tids[0], tids[1]);

    // Scheduled tournaments have no heartbeat, so silence is exact:
    // a mutation on A must not leak to B's screen.
    let mut screen_b = WsClient::connect(server.port, tid_b);
    screen_b.read_state_until("initial B state", |_| true);
    server.post(
        &format!("/api/tournaments/{tid_a}/register"),
        json!({ "player_id": players[0] }),
    );
    assert!(
        screen_b.recv(Duration::from_millis(500)).is_none(),
        "tournament A mutation leaked to tournament B screen"
    );

    server.post(
        &format!("/api/tournaments/{tid_b}/register"),
        json!({ "player_id": players[1] }),
    );
    let state = screen_b.read_state_until("B registration", |s| s["players_remaining"] == 1);
    assert_eq!(state["status"], "scheduled");
}

// ---------------------------------------------------------------------------
// mDNS name registration (best effort)
// ---------------------------------------------------------------------------

/// Spawn with a LAN bind (loopback skips mDNS) and collect startup
/// output from both streams. Returns (child, port, output lines).
fn spawn_mdns(extra_args: &[&str]) -> (Child, u16, Vec<String>) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_poker-clock"));
    command
        .args([
            "--no-config",
            "--ephemeral",
            "--bind",
            "0.0.0.0",
            "--port",
            "0",
        ])
        .args(extra_args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in [
        "ADMIN_PIN",
        "PORT",
        "BIND_ADDRESS",
        "DATABASE_PATH",
        "MDNS_NAME",
        "NO_MDNS",
    ] {
        command.env_remove(key);
    }
    let mut child = command.spawn().expect("spawn poker-clock (mDNS)");
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    for stream in [
        Box::new(child.stdout.take().expect("stdout piped")) as Box<dyn Read + Send>,
        Box::new(child.stderr.take().expect("stderr piped")) as Box<dyn Read + Send>,
    ] {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);
    // Collect until the mDNS outcome is known (name line, skip note
    // or failure warning) or a generous deadline passes. Multicast
    // itself is not asserted: CI sandboxes may block it, and the
    // contract is that startup and serving are unaffected either way.
    let mut lines = Vec::new();
    let mut port = None;
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(line) => {
                if port.is_none() {
                    if let Some(rest) = line.split("0.0.0.0:").nth(1) {
                        port = rest.split_whitespace().next().and_then(|p| p.parse().ok());
                    }
                }
                let settled = line.contains(".local") || line.contains("mDNS registration failed");
                lines.push(line);
                if settled && port.is_some() {
                    break;
                }
            }
            Err(_) => {
                if port.is_some() && !lines.is_empty() {
                    break;
                }
            }
        }
    }
    (child, port.expect("port in startup output"), lines)
}

fn assert_serves(port: u16) {
    // Deadline-based (not a fixed iteration count), and each probe
    // has a read timeout: a socket that accepts but never answers
    // must not hang the suite.
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let _ =
                stream.write_all(b"GET /health HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
            let mut response = String::new();
            if stream.read_to_string(&mut response).is_ok() && response.contains("200") {
                return;
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "server did not serve /health on port {port} within 30s"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn mdns_default_and_custom_name_do_not_block_startup() {
    for (args, expected) in [
        (&[][..], "pokerclock.local"),
        (&["--mdns-name", "game-night"][..], "game-night.local"),
        (&["--mdns-name", "game-night.local"][..], "game-night.local"),
    ] {
        let (mut child, port, lines) = spawn_mdns(args);
        assert_serves(port);
        let output = lines.join("\n");
        assert!(
            output.contains(expected) || output.contains("mDNS registration failed"),
            "expected {expected} or a best-effort failure warning, got:\n{output}"
        );
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[test]
fn no_mdns_serves_without_advertising() {
    let (mut child, port, lines) = spawn_mdns(&["--no-mdns"]);
    assert_serves(port);
    let output = lines.join("\n");
    assert!(
        !output.contains(".local"),
        "--no-mdns must not advertise a name, got:\n{output}"
    );
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn credit_hostile_inputs_and_policy_edges() {
    let server = Server::start_credit(None);
    let players = server.add_players(&["José Ñoño", "Ben"]);
    let (jose, ben) = (players[0], players[1]);
    let txn = |pid: i64, body: Value| {
        server.json(
            "POST",
            &format!("/api/credit/players/{pid}/transactions"),
            Some(body),
        )
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;

    // i64::MIN amount: clean 400, no panic/dropped connection.
    let (status, v) = txn(ben, json!({"kind": "adjustment", "amount_cents": i64::MIN}));
    assert_eq!(status, 400, "{v}");
    // Future-dated deposit cannot fund today's withdrawal.
    let (status, v) = txn(
        ben,
        json!({"kind": "deposit", "amount_cents": 50000, "created_at": now + 365 * 86400}),
    );
    assert_eq!(status, 400, "future-dated entry refused: {v}");

    // Block-mode credit limit applies to negative adjustments too.
    let (status, _) = server.json(
        "PUT",
        &format!("/api/credit/players/{ben}/account"),
        Some(json!({"credit_limit_cents": 10000})),
    );
    assert_eq!(status, 200);
    let (status, _) = server.json(
        "PUT",
        "/api/credit/settings",
        Some(json!({"credit_limit_mode": "block"})),
    );
    assert_eq!(status, 200);
    let (status, v) = txn(
        ben,
        json!({"kind": "adjustment", "amount_cents": -20000, "confirm": true}),
    );
    assert_eq!(status, 400, "block mode blocks adjustment debt: {v}");
    let (status, v) = server.json("GET", &format!("/api/credit/players/{ben}"), None);
    assert_eq!(status, 200);
    assert_eq!(v["balance_cents"], 0, "refused adjustment left no trace");

    // Non-ASCII player name: statement download is 200 with an
    // RFC 5987 filename, and the statement re-imports cleanly
    // (host name with accents included).
    let (status, _) = server.json(
        "PUT",
        "/api/credit/settings",
        Some(json!({
            "host_name": "José",
            "currency_symbol": "kr",
            "credit_limit_mode": "warn",
            "interest_rate_bps": 1000,
            "grace_days": 0
        })),
    );
    assert_eq!(status, 200);
    let (status, v) = txn(
        jose,
        json!({"kind": "borrow", "amount_cents": 40000, "created_at": now - 365 * 86400, "confirm": true}),
    );
    assert_eq!(status, 200, "{v}");
    let posted = server.post(
        &format!("/api/credit/players/{jose}/post-interest"),
        json!({}),
    );
    assert_eq!(posted["posted_interest_cents"], 4000);
    let (status, headers, body) = server.raw(
        "GET",
        &format!("/api/credit/players/{jose}/statement.txt"),
        None,
        "text/plain",
    );
    assert_eq!(status, 200, "non-ASCII statement download");
    let disposition = &headers["content-disposition"];
    assert!(disposition.is_ascii(), "{disposition}");
    assert!(
        disposition.contains("filename*=UTF-8''Jos%C3%A9"),
        "{disposition}"
    );
    let statement = String::from_utf8(body).unwrap();
    assert!(statement.contains("owed to José"), "{statement}");
    assert!(statement.contains("kr"), "{statement}");
    // Re-import into a fresh account: balance matches and the
    // already-charged interest does not accrue a second time.
    let players = server.add_players(&["Cat"]);
    let cat = players[0];
    let (status, v) = server.json(
        "POST",
        &format!("/api/credit/players/{cat}/import-statement"),
        Some(json!({"text": statement, "tz_offset_minutes": 0})),
    );
    assert_eq!(status, 200, "statement re-import: {v}");
    assert_eq!(v["balance_cents"], -44000);
    assert_eq!(
        v["accrued_interest_cents"], 0,
        "imported interest line must not double-charge"
    );
}

#[test]
fn built_in_help_serves_manual_and_search_without_pin() {
    // PIN set: help is public by design, admin is not.
    let server = Server::start(Some("1234"));
    let (status, _, body) = server.raw("GET", "/help", None, "text/html");
    assert_eq!(status, 200);
    let home = String::from_utf8(body).unwrap();
    assert!(
        home.contains("Poker Clock — home game manager manual"),
        "{home:.200}"
    );
    assert!(home.contains("href=\"/help/installation\""));
    assert!(home.contains("id=\"help-search-input\""));

    for slug in [
        "installation",
        "quick-start",
        "configuration",
        "running-as-a-service",
        "tournaments",
        "running-the-clock",
        "players-and-seasons",
        "credit-ledger",
        "mobile-and-pwa",
        "data-and-backups",
        "troubleshooting",
        "cli-reference",
    ] {
        let (status, _, body) = server.raw("GET", &format!("/help/{slug}"), None, "text/html");
        assert_eq!(status, 200, "/help/{slug}");
        let page = String::from_utf8(body).unwrap();
        assert!(page.contains("<h1"), "/help/{slug} has no heading");
        assert!(
            !page.contains("href=\"/help/search\""),
            "search is a form, not a chapter"
        );
    }

    // Anchors, cross-links, screenshots, prev/next.
    let (_, _, body) = server.raw("GET", "/help/credit-ledger", None, "text/html");
    let credit = String::from_utf8(body).unwrap();
    assert!(credit.contains("id=\"interest\""), "anchor id missing");
    assert!(
        credit.contains("href=\"/help/players-and-seasons\"")
            || credit.contains("href=\"/help/tournaments\"")
    );
    let (status, headers, body) =
        server.raw("GET", "/help/screenshots/clock.png", None, "image/png");
    assert_eq!(status, 200);
    assert_eq!(headers["content-type"], "image/png");
    assert!(body.starts_with(b"\x89PNG"));
    let (status, _, _) = server.raw("GET", "/help/screenshots/nope.png", None, "image/png");
    assert_eq!(status, 404);
    let (status, _, _) = server.raw("GET", "/help/no-such-chapter", None, "text/html");
    assert_eq!(status, 404);

    // Search API + no-JS search page.
    let (status, hits) = server.json("GET", "/api/help/search?q=interest", None);
    assert_eq!(status, 200);
    let hits = hits.as_array().unwrap();
    assert!(!hits.is_empty());
    assert!(hits
        .iter()
        .any(|h| h["chapter_url"] == "/help/credit-ledger"));
    assert!(hits[0]["snippet_html"].as_str().unwrap().contains("<mark>"));
    let (status, hits) = server.json("GET", "/api/help/search?q=zzznotaword", None);
    assert_eq!(status, 200);
    assert_eq!(hits.as_array().unwrap().len(), 0);
    let (status, _, body) = server.raw("GET", "/help/search?q=colour-up", None, "text/html");
    assert_eq!(status, 200);
    assert!(String::from_utf8(body)
        .unwrap()
        .contains("/help/tournaments"));
}

#[test]
fn undo_is_scoped_to_one_life_and_preserves_an_earlier_award() {
    let s = Server::start(None);
    s.post(
        "/api/tournaments",
        json!({"profile_id":1,"bounty_cents":2500}),
    );
    for name in ["A", "B", "C"] {
        s.post("/api/tournaments/1/register", json!({"name":name}));
    }
    let first = s.post(
        "/api/tournaments/1/bust",
        json!({"player_id":3,"eliminated_by_player_id":2}),
    );
    s.post(
        "/api/tournaments/1/entries",
        json!({"kind":"reentry","player_id":3}),
    );
    let second = s.post("/api/tournaments/1/bust", json!({"player_id":3}));
    let undo = |v: &Value| {
        format!(
            "/api/tournaments/1/undo_bust/{}",
            v["undo_token"].as_str().unwrap()
        )
    };
    assert_eq!(s.json("POST", &undo(&first), Some(json!({}))).0, 409);
    s.bust(1, 2, 1);
    assert_eq!(s.json("POST", &undo(&second), Some(json!({}))).0, 409);
    s.post("/api/tournaments/1/undo_bust", json!({}));
    let restored = s.post(&undo(&second), json!({}));
    assert_eq!(restored["players"][1]["bounty_cents"], 2500);
    s.bust(1, 3, 1);
    s.bust(1, 2, 1);
    let end = s.post("/api/tournaments/1/finalize", json!({}));
    assert_eq!(end["players"][0]["bounty_cents"], 7500);
    assert_eq!(end["players"][1]["bounty_cents"], 2500);
}

#[test]
fn credit_backdating_and_reversal_guards() {
    let s = Server::start_credit(None);
    s.add_players(&["A", "B"]);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let policy = json!({"credit_limit_mode":"block","default_credit_limit_cents":0,"interest_rate_bps":3650,"grace_days":0});
    assert_eq!(s.json("PUT", "/api/credit/settings", Some(policy)).0, 200);
    let tx = "/api/credit/players/1/transactions";
    s.post(
        tx,
        json!({"kind":"deposit","amount_cents":10000,"created_at":now-5*86400}),
    );
    s.post(
        tx,
        json!({"kind":"withdrawal","amount_cents":10000,"created_at":now-2*86400}),
    );
    for balance in [0, 15000] {
        if balance > 0 {
            s.post(tx, json!({"kind":"deposit","amount_cents":balance}));
        }
        assert_eq!(
            s.json(
                "POST",
                tx,
                Some(json!({"kind":"withdrawal","amount_cents":10000,"created_at":now-4*86400}))
            )
            .0,
            400
        );
        assert_eq!(s.get("/api/credit/players/1")["balance_cents"], balance);
    }
    assert_eq!(
        s.json(
            "PUT",
            "/api/credit/players/2/account",
            Some(json!({"credit_limit_cents":20000}))
        )
        .0,
        200
    );
    s.post(
        "/api/credit/players/2/transactions",
        json!({"kind":"borrow","amount_cents":10000,"created_at":now-10*86400}),
    );
    let interest = s.post("/api/credit/players/2/post-interest", json!({}));
    let void = |row: &Value| {
        format!(
            "/api/credit/players/2/transactions/{}/void",
            row["transaction_id"]
        )
    };
    let reversal = s.post(&void(&interest), json!({}));
    assert_eq!(s.json("POST", &void(&reversal), Some(json!({}))).0, 409);
    let detail = s.get("/api/credit/players/2");
    assert_eq!(detail["principal_owed_cents"], 10000);
    assert_eq!(detail["accrued_interest_cents"], 100);
}

#[test]
fn roster_then_full_import_repairs_links_and_requires_policy_consent() {
    let from = Server::start_credit(None);
    from.add_players(&["A"]);
    from.post("/api/tournaments", json!({"profile_id":1}));
    from.post(
        "/api/credit/players/1/transactions",
        json!({"kind":"deposit","amount_cents":1234,"tournament_id":1}),
    );
    assert_eq!(
        from.json(
            "PUT",
            "/api/credit/players/1/account",
            Some(json!({"credit_limit_cents":5000}))
        )
        .0,
        200
    );
    let mut players = from.get("/api/data/export?scope=players");
    assert!(!players.to_string().contains("cash_buyins"));
    players["credit"]["accounts"][0]["cash_buyins_paid"] = json!(3);
    players["credit"]["settings"]["cash_buyins_required"] = json!(1);
    let all = from.get("/api/data/export?scope=all");
    let dest = Server::start_credit(None);
    let account = "/api/credit/players/1";
    assert_eq!(
        dest.json(
            "PUT",
            "/api/credit/settings",
            Some(json!({"credit_limit_mode":"block"}))
        )
        .0,
        200
    );
    let apply = "/api/data/import?apply=true";
    let preview = dest.post("/api/data/import?apply=false", players.clone());
    assert_eq!(preview["credit_changes"].as_array().unwrap().len(), 2);
    dest.post(apply, players.clone());
    let d = dest.get(account);
    assert_eq!(d["settings"]["credit_limit_mode"], "block");
    assert!(d["credit_limit_cents"].is_null());
    assert!(d["transactions"][0]["tournament_id"].is_null());
    assert_eq!(dest.post(apply, all.clone())["credit_links"], 1);
    assert_eq!(dest.post(apply, all)["credit_links"], 0);
    dest.post(
        "/api/data/import?apply=true&replace_credit_settings=true",
        players,
    );
    let d = dest.get(account);
    assert_eq!(d["balance_cents"], 1234);
    assert_eq!(d["transactions"][0]["tournament_id"], 1);
    assert_eq!(d["credit_limit_cents"], 5000);
    assert_eq!(d["settings"]["credit_limit_mode"], "warn");
}

#[test]
fn full_pool_payout_and_historical_fixed_bounties_round_trip() {
    let from = Server::start(None);
    from.post(
        "/api/tournaments",
        json!({"profile_id":1,"buyin_cents":10000000000_i64,"bounty_cents":2500,"promo_cents":0}),
    );
    for name in ["A", "B", "C"] {
        from.post("/api/tournaments/1/register", json!({"name":name}));
    }
    from.bust(1, 3, 1);
    from.bust(1, 2, 1);
    let end = from.post("/api/tournaments/1/finalize", json!({}));
    assert!(end["players"][0]["payout_cents"].as_i64().unwrap() > 10_000_000_000);
    let mut file = from.get("/api/data/export?scope=tournaments&id=1");
    let apply = "/api/data/import?apply=true";
    let confirm = "/api/data/import?apply=true&preserve_legacy_bounties=true";
    let dest = Server::start(None);
    dest.post("/api/data/import?apply=false", file.clone());
    let winner = file["tournaments"][0]["results"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|r| r["finish_position"] == 1)
        .unwrap();
    winner["bounty_cents"] = json!(5000);
    let preview = dest.post("/api/data/import?apply=false", file.clone());
    assert_eq!(preview["legacy_bounties"][0]["unawarded_cents"], 2500);
    assert_eq!(dest.json("POST", apply, Some(file.clone())).0, 409);
    dest.post(confirm, file.clone());
    assert_eq!(dest.state(1)["players"][0]["bounty_cents"], 5000);
    file["tournaments"][0]["results"][0]["bounty_cents"] = json!(4999);
    assert_eq!(dest.json("POST", confirm, Some(file)).0, 400);
}

#[test]
fn settle_up_cash_checklist_paid_marks_and_regenerate_confirm() {
    // Credit on, to exercise the record-in-credit-ledger action.
    let server = Server::start_credit(None);
    let ann = server.post(
        "/api/players",
        json!({"name": "Ann", "payment_method": "paypal",
               "payment_handle": "annpoker"}),
    )["player"]["id"]
        .as_i64()
        .unwrap();
    let ben = server.post(
        "/api/players",
        json!({"name": "Ben", "payment_method": "interac",
               "payment_handle": "ben@example.com"}),
    )["player"]["id"]
        .as_i64()
        .unwrap();
    let cat = server.add_players(&["Cat"])[0];
    // Invalid payment method is refused at the boundary.
    let (status, _) = server.json(
        "POST",
        "/api/players",
        Some(json!({"name": "Dan", "payment_method": "venmo",
                    "payment_handle": "@dan"})),
    );
    assert_eq!(status, 400);

    let session = server.post(
        "/api/cash/sessions",
        json!({"name": "Friday cash", "seats": 9}),
    );
    let sid = session["id"].as_i64().unwrap();
    for player_id in [ann, ben, cat] {
        server.post(
            &format!("/api/cash/sessions/{sid}/seats"),
            json!({"player_id": player_id}),
        );
        server.post(
            &format!("/api/cash/sessions/{sid}/entries"),
            json!({"player_id": player_id, "kind": "buyin", "amount_cents": 10000}),
        );
    }
    // Ann +80, Ben -30, Cat -50.
    for (player_id, out) in [(ann, 18000), (ben, 7000), (cat, 5000)] {
        server.post(
            &format!("/api/cash/sessions/{sid}/entries"),
            json!({"player_id": player_id, "kind": "cashout", "amount_cents": out}),
        );
    }

    // Preview: minimised, largest debtor first, PayPal deeplink
    // for Ann, nothing persisted yet.
    let view = server.get(&format!("/api/cash/sessions/{sid}/settle"));
    assert_eq!(view["residual_cents"], 0);
    assert_eq!(view["generated"], false);
    assert_eq!(view["credit_enabled"], true);
    let transfers = view["transfers"].as_array().unwrap();
    assert_eq!(transfers.len(), 2);
    assert_eq!(transfers[0]["from_player_id"], cat);
    assert_eq!(transfers[0]["to_player_id"], ann);
    assert_eq!(transfers[0]["amount_cents"], 5000);
    assert_eq!(
        transfers[0]["payment"]["paypal_url"],
        "https://paypal.me/annpoker/50.00"
    );
    assert_eq!(transfers[1]["from_player_id"], ben);
    assert_eq!(transfers[1]["amount_cents"], 3000);
    assert!(transfers[0]["id"].is_null(), "preview persists nothing");

    // Generate + mark Cat paid; the mark survives reloads and an
    // unchanged regeneration.
    let view = server.post(
        &format!("/api/cash/sessions/{sid}/settle/generate"),
        json!({}),
    );
    assert_eq!(view["generated"], true);
    let cat_transfer = view["transfers"][0]["id"].as_i64().unwrap();
    let view = server.post(
        &format!("/api/cash/sessions/{sid}/settle/transfers/{cat_transfer}/paid"),
        json!({"paid": true}),
    );
    assert_eq!(view["paid_count"], 1);
    let view = server.post(
        &format!("/api/cash/sessions/{sid}/settle/generate"),
        json!({}),
    );
    assert_eq!(view["paid_count"], 1, "unchanged regenerate keeps marks");
    assert!(view["transfers"][0]["paid_at"].is_number());

    // Edit the ledger so the transfers change: the checklist goes
    // stale and regeneration needs explicit confirmation before
    // it clears the paid mark.
    let detail = server.get(&format!("/api/cash/sessions/{sid}"));
    let cat_cashout = detail["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["player_id"] == cat && e["kind"] == "cashout")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let ann_cashout = detail["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["player_id"] == ann && e["kind"] == "cashout")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    for (entry, amount) in [(cat_cashout, 4000), (ann_cashout, 19000)] {
        let (status, _) = server.json(
            "PATCH",
            &format!("/api/cash/sessions/{sid}/entries/{entry}"),
            Some(json!({"amount_cents": amount})),
        );
        assert_eq!(status, 200);
    }
    // Now Ann +90, Ben -30, Cat -60.
    let view = server.get(&format!("/api/cash/sessions/{sid}/settle"));
    assert_eq!(view["stale"], true);
    assert_eq!(view["transfers"][0]["amount_cents"], 6000);
    let (status, v) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/settle/generate"),
        Some(json!({})),
    );
    assert_eq!(status, 409, "{v}");
    assert_eq!(v["requires_confirmation"], true);
    let view = server.post(
        &format!("/api/cash/sessions/{sid}/settle/generate"),
        json!({"confirm": true}),
    );
    assert_eq!(view["stale"], false);
    assert_eq!(view["paid_count"], 0, "confirmed regenerate clears marks");

    // Record Ben -> Ann in the credit ledger: Ben's host debt
    // falls (repayment +30), Ann's host deposit falls
    // (withdrawal -30); a second recording is refused.
    let ben_transfer = view["transfers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["from_player_id"] == ben)
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let view = server.post(
        &format!("/api/cash/sessions/{sid}/settle/transfers/{ben_transfer}/record-credit"),
        json!({}),
    );
    let recorded = view["transfers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == ben_transfer)
        .unwrap();
    assert!(recorded["credit_recorded_at"].is_number());
    assert!(recorded["paid_at"].is_number(), "recording implies paid");
    let (status, _) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/settle/transfers/{ben_transfer}/record-credit"),
        Some(json!({})),
    );
    assert_eq!(status, 409, "never recorded twice");
    let overview = server.get("/api/credit");
    let balance = |player_id: i64| {
        overview["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["player_id"] == player_id)
            .unwrap()["balance_cents"]
            .as_i64()
            .unwrap()
    };
    assert_eq!(balance(ben), 3000);
    assert_eq!(balance(ann), -3000);

    // Host-is-bank would be a different checklist for the same
    // money: everyone settles with Ann, and the view surfaces
    // the saved minimised checklist (with its recorded mark) as
    // an overlapping sibling instead of hiding it.
    let view = server.get(&format!(
        "/api/cash/sessions/{sid}/settle?mode=host_bank&host_player_id={ann}"
    ));
    let transfers = view["transfers"].as_array().unwrap();
    assert_eq!(transfers.len(), 2);
    assert!(transfers.iter().all(|t| t["to_player_id"] == ann));
    assert_eq!(
        view["generated"], false,
        "host-bank checklist not saved yet"
    );
    assert_eq!(view["other_checklists"].as_array().unwrap().len(), 1);
    assert_eq!(view["other_checklists"][0]["credit_recorded_count"], 1);
    assert!(
        view["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("Another checklist")),
        "{view}"
    );

    // Text recap carries nets, transfers and payment instructions.
    let (status, _, body) = server.raw(
        "GET",
        &format!("/api/cash/sessions/{sid}/settle.txt"),
        None,
        "text/plain",
    );
    assert_eq!(status, 200);
    let recap = String::from_utf8(body).unwrap();
    assert!(recap.contains("Cat pays Ann $60.00"), "{recap}");
    assert!(
        recap.contains("https://paypal.me/annpoker/60.00"),
        "{recap}"
    );
    assert!(
        recap.contains("(paid, in credit ledger)"),
        "Ben's recorded mark shows: {recap}"
    );

    // Export carries handles + checklists; import restores them
    // (paid marks included) and re-import dedupes.
    let (status, _, body) = server.raw(
        "GET",
        "/api/data/export?scope=all",
        None,
        "application/json",
    );
    assert_eq!(status, 200);
    let archive: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(archive["players"][0]["payment_handle"], "annpoker");
    assert_eq!(archive["settlements"].as_array().unwrap().len(), 2);
    let dest = Server::start_credit(None);
    let (status, report) = dest.json("POST", "/api/data/import?apply=true", Some(archive.clone()));
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["settlements"]["added"], 2);
    let imported_sid = dest.get("/api/cash/sessions")["sessions"][0]["id"]
        .as_i64()
        .unwrap();
    let view = dest.get(&format!("/api/cash/sessions/{imported_sid}/settle"));
    assert_eq!(view["generated"], true);
    assert_eq!(view["paid_count"], 1, "paid mark travelled");
    let (status, report) = dest.json("POST", "/api/data/import?apply=true", Some(archive));
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["settlements"]["added"], 0, "re-import dedupes");
    assert_eq!(report["settlements"]["matched"], 2);
}

#[test]
fn settle_up_tournament_residual_and_absorb() {
    let server = Server::start(None);
    let players = server.add_players(&["Ann", "Ben", "Cat"]);
    let (ann, ben, cat) = (players[0], players[1], players[2]);
    // $100 buy-in with a $10 promo slice leaving the pool.
    let created = server.post(
        "/api/tournaments",
        json!({"profile_id": server.profile_id("NLHE $100 Re-Entry"),
               "name": "Settle test", "promo_cents": 1000, "bounty_cents": 0}),
    );
    let tid = created["tournament"]["id"].as_i64().unwrap();
    for player_id in &players {
        server.post(
            &format!("/api/tournaments/{tid}/register"),
            json!({"player_id": player_id}),
        );
    }
    // No settle-up before final payouts exist.
    let (status, _) = server.json("GET", &format!("/api/tournaments/{tid}/settle"), None);
    assert_eq!(status, 409);
    server.clock(tid, json!({"action": "start"}));
    server.bust(tid, cat, ann);
    server.bust(tid, ben, ann);
    server.post(&format!("/api/tournaments/{tid}/finalize"), json!({}));

    // Prize pool $270 split 65/35 (rounded payouts $175/$95):
    // Ann +75, Ben -5, Cat -100; the $30 promo is the residual.
    // No event credit withheld, so plain minimised settle-up is
    // unchanged and a host pick means nothing (stripped).
    let view = server.get(&format!(
        "/api/tournaments/{tid}/settle?host_player_id={ann}"
    ));
    assert_eq!(view["withheld_event_credit_cents"], 0);
    assert_eq!(view["host_player_id"], Value::Null);
    assert_eq!(view["residual_cents"], -3000);
    assert_eq!(view["credit_enabled"], false);
    let nets = view["nets"].as_array().unwrap();
    assert_eq!(nets[0]["player_id"], ann);
    assert_eq!(nets[0]["net_cents"], 7500);
    assert_eq!(nets[0]["spent_cents"], 10000);
    assert_eq!(nets[0]["payout_cents"], 17500);
    let transfers = view["transfers"].as_array().unwrap();
    assert_eq!(transfers.len(), 1);
    assert_eq!(transfers[0]["from_player_id"], cat);
    assert_eq!(transfers[0]["amount_cents"], 7500);
    assert!(
        view["warnings"][0].as_str().unwrap().contains("promo"),
        "{view}"
    );

    // Host absorbs the residual: Ann's net rises by $30 and
    // everyone settles exactly.
    let view = server.get(&format!(
        "/api/tournaments/{tid}/settle?host_player_id={ann}&absorb_residual=1"
    ));
    assert_eq!(view["residual_cents"], 0);
    let transfers = view["transfers"].as_array().unwrap();
    assert_eq!(transfers.len(), 2);
    assert_eq!(transfers[0]["amount_cents"], 10000);
    assert_eq!(transfers[1]["from_player_id"], ben);
    assert_eq!(transfers[1]["amount_cents"], 500);

    // Checklist + paid mark persist.
    let view = server.post(
        &format!("/api/tournaments/{tid}/settle/generate"),
        json!({"host_player_id": ann, "absorb_residual": true}),
    );
    let first = view["transfers"][0]["id"].as_i64().unwrap();
    server.post(
        &format!("/api/tournaments/{tid}/settle/transfers/{first}/paid"),
        json!({"paid": true}),
    );
    let view = server.get(&format!(
        "/api/tournaments/{tid}/settle?host_player_id={ann}&absorb_residual=1"
    ));
    assert_eq!(view["paid_count"], 1);

    // Recap names the residual in plain mode.
    let (status, _, body) = server.raw(
        "GET",
        &format!("/api/tournaments/{tid}/settle.txt"),
        None,
        "text/plain",
    );
    assert_eq!(status, 200);
    let recap = String::from_utf8(body).unwrap();
    assert!(recap.contains("Cat pays Ann $75.00"), "{recap}");
    assert!(recap.contains("Residual: -$30.00"), "{recap}");

    // Credit recording is a plain 404 while credit is disabled.
    let (status, _) = server.json(
        "POST",
        &format!("/api/tournaments/{tid}/settle/transfers/{first}/record-credit"),
        Some(json!({})),
    );
    assert_eq!(status, 404);
}

/// Finished $100 event-credit tournament: Ann wins, Ben second,
/// Cat third, Dan on the roster but not entered (a non-playing
/// host candidate). $5/event credit per entry is withheld, plus
/// `promo_cents` of promo. Returns (players, tournament id).
fn finished_event_credit_tournament(server: &Server, promo_cents: i64) -> (Vec<i64>, i64) {
    let players = server.add_players(&["Ann", "Ben", "Cat", "Dan"]);
    let created = server.post(
        "/api/tournaments",
        json!({"profile_id": server.profile_id("NLHE $100 Event Credit"),
               "name": "Credit settle test", "promo_cents": promo_cents}),
    );
    let tid = created["tournament"]["id"].as_i64().unwrap();
    for player_id in &players[..3] {
        server.post(
            &format!("/api/tournaments/{tid}/register"),
            json!({"player_id": player_id}),
        );
    }
    server.clock(tid, json!({"action": "start"}));
    server.bust(tid, players[2], players[0]);
    server.bust(tid, players[1], players[0]);
    server.post(&format!("/api/tournaments/{tid}/finalize"), json!({}));
    (players, tid)
}

fn transfer_total(view: &Value) -> i64 {
    view["transfers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["amount_cents"].as_i64().unwrap())
        .sum()
}

#[test]
fn settle_up_collects_withheld_event_credit_by_default() {
    let server = Server::start(None);
    // $100 = $85 prize + $10 promo + $5 event credit, x3 entries:
    // withheld credit $15, promo $30, raw residual -$45.
    let (players, tid) = finished_event_credit_tournament(&server, 1000);
    let (ann, dan) = (players[0], players[3]);
    assert_eq!(server.get("/api/event-credit")["total_balance_cents"], 1500);

    // Preview without a host renders (the panel's first load):
    // withheld named, pick-a-host warning, transfers provisional.
    let view = server.get(&format!("/api/tournaments/{tid}/settle"));
    assert_eq!(view["withheld_event_credit_cents"], 1500);
    assert_eq!(view["raw_residual_cents"], -4500);
    assert_eq!(view["residual_cents"], -4500, "credit not routed yet");
    assert_eq!(view["host_player_id"], Value::Null);
    assert!(
        view["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("Pick a host")),
        "{view}"
    );
    let ann_net = view["nets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["player_id"] == ann)
        .unwrap()["net_cents"]
        .as_i64()
        .unwrap();
    assert_eq!(transfer_total(&view), ann_net, "plain minimised total");

    // Generating without a host is refused: the credit must be
    // collected by somebody, not stranded as residual.
    let (status, v) = server.json(
        "POST",
        &format!("/api/tournaments/{tid}/settle/generate"),
        Some(json!({})),
    );
    assert_eq!(status, 400, "{v}");
    assert!(v["error"].as_str().unwrap().contains("host"), "{v}");

    // With a host, plain minimised routes exactly the withheld
    // credit to them: residual is promo only, transfers grow by
    // the credit, and the host's adjusted net shows it.
    let view = server.get(&format!(
        "/api/tournaments/{tid}/settle?host_player_id={ann}"
    ));
    assert_eq!(view["residual_cents"], -3000, "promo only");
    assert_eq!(view["raw_residual_cents"], -4500);
    assert_eq!(view["withheld_event_credit_cents"], 1500);
    assert_eq!(transfer_total(&view), ann_net + 1500);
    let ann_row = view["nets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["player_id"] == ann)
        .unwrap();
    assert_eq!(ann_row["adjusted_net_cents"], ann_net + 1500);

    // Recap names the withheld credit and the promo residual.
    let (status, _, body) = server.raw(
        "GET",
        &format!("/api/tournaments/{tid}/settle.txt?host_player_id={ann}"),
        None,
        "text/plain",
    );
    assert_eq!(status, 200);
    let recap = String::from_utf8(body).unwrap();
    assert!(
        recap.contains("Withheld event credit: $15.00 collected by Ann"),
        "{recap}"
    );
    assert!(recap.contains("Residual: -$30.00"), "{recap}");

    // Save + mark paid under the host identity; balances the
    // credit backs are untouched by collecting the cash.
    let view = server.post(
        &format!("/api/tournaments/{tid}/settle/generate"),
        json!({"host_player_id": ann}),
    );
    assert_eq!(view["generated"], true);
    assert_eq!(view["host_player_id"], ann);
    let first = view["transfers"][0]["id"].as_i64().unwrap();
    server.post(
        &format!("/api/tournaments/{tid}/settle/transfers/{first}/paid"),
        json!({"paid": true}),
    );
    assert_eq!(server.get("/api/event-credit")["total_balance_cents"], 1500);

    // Absorb-all and host-bank already include the credit in
    // what the host takes on: no double collection.
    let view = server.get(&format!(
        "/api/tournaments/{tid}/settle?host_player_id={dan}&absorb_residual=1"
    ));
    assert_eq!(view["residual_cents"], 0);
    let to_dan: i64 = view["transfers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["to_player_id"] == dan)
        .map(|t| t["amount_cents"].as_i64().unwrap())
        .sum();
    assert_eq!(to_dan, 4500, "promo + credit once, not credit twice");
    let view = server.get(&format!(
        "/api/tournaments/{tid}/settle?mode=host_bank&host_player_id={dan}"
    ));
    assert_eq!(view["residual_cents"], -4500);
    let dan_in: i64 = view["transfers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["to_player_id"] == dan)
        .map(|t| t["amount_cents"].as_i64().unwrap())
        .sum();
    let dan_out: i64 = view["transfers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["from_player_id"] == dan)
        .map(|t| t["amount_cents"].as_i64().unwrap())
        .sum();
    assert_eq!(dan_in - dan_out, 4500, "bank keeps promo + credit once");
}

#[test]
fn settle_up_mixed_night_collects_withheld_event_credit() {
    let server = Server::start_credit(None);
    // No promo: raw residual is exactly the $15 withheld credit.
    let (players, tid) = finished_event_credit_tournament(&server, 0);
    let (ben, cat, dan) = (players[1], players[2], players[3]);
    let session = server.post(
        &format!("/api/mixed/tournaments/{tid}/cash-sessions"),
        json!({"name": "", "seats": 2, "min_buyin_cents": 5000, "max_buyin_cents": 20000}),
    );
    let sid = session["id"].as_i64().unwrap();
    // Balanced cash side: Cat +$50, Ben -$50.
    for player_id in [cat, ben] {
        server.post(
            &format!("/api/cash/sessions/{sid}/seats"),
            json!({"player_id": player_id}),
        );
        server.post(
            &format!("/api/cash/sessions/{sid}/entries"),
            json!({"player_id": player_id, "kind": "buyin", "amount_cents": 10000}),
        );
    }
    for (player_id, out) in [(cat, 15000), (ben, 5000)] {
        server.post(
            &format!("/api/cash/sessions/{sid}/entries"),
            json!({"player_id": player_id, "kind": "cashout", "amount_cents": out}),
        );
    }
    let combined = server.get(&format!("/api/mixed/cash-sessions/{sid}/combined"));
    assert_eq!(combined["withheld_event_credit_cents"], 1500);

    // Combined preview without a host warns; generate refuses.
    let view = server.get(&format!("/api/mixed/cash-sessions/{sid}/settle"));
    assert_eq!(view["withheld_event_credit_cents"], 1500);
    assert_eq!(view["raw_residual_cents"], -1500);
    let (status, _) = server.json(
        "POST",
        &format!("/api/mixed/cash-sessions/{sid}/settle/generate"),
        Some(json!({})),
    );
    assert_eq!(status, 400);

    // With a host the combined checklist collects the credit:
    // no residual remains and Dan receives exactly $15.
    let view = server.post(
        &format!("/api/mixed/cash-sessions/{sid}/settle/generate"),
        json!({"host_player_id": dan}),
    );
    assert_eq!(view["residual_cents"], 0);
    let to_dan: i64 = view["transfers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["to_player_id"] == dan)
        .map(|t| t["amount_cents"].as_i64().unwrap())
        .sum();
    assert_eq!(to_dan, 1500);
}

#[test]
fn settle_up_legacy_hostless_checklist_cannot_be_marked() {
    let server = Server::start(None);
    let (players, tid) = finished_event_credit_tournament(&server, 1000);
    let ann = players[0];
    let view = server.post(
        &format!("/api/tournaments/{tid}/settle/generate"),
        json!({"host_player_id": ann}),
    );
    let ann_net = view["nets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["player_id"] == ann)
        .unwrap()["net_cents"]
        .as_i64()
        .unwrap();

    // Rewrite the export into the legacy shape: a host-less
    // minimised checklist whose transfers never collected the
    // withheld credit, as older versions saved it.
    let mut archive = server.get("/api/data/export?scope=all");
    for row in archive["settlements"].as_array_mut().unwrap() {
        row["host_player_id"] = Value::Null;
        row["amount_cents"] = json!(ann_net);
        row["paid_at"] = Value::Null;
        row["credit_recorded_at"] = Value::Null;
    }
    for header in archive["settlement_checklists"].as_array_mut().unwrap() {
        header["host_player_id"] = Value::Null;
    }
    let dest = Server::start(None);
    let (status, report) = dest.json("POST", "/api/data/import?apply=true", Some(archive));
    assert_eq!(status, 200, "{report}");
    let imported_tid = dest.get("/api/tournaments")["tournaments"][0]["id"]
        .as_i64()
        .unwrap();
    let view = dest.get(&format!("/api/tournaments/{imported_tid}/settle"));
    assert_eq!(view["generated"], true, "legacy checklist imported: {view}");
    assert_eq!(view["withheld_event_credit_cents"], 1500);
    let first = view["transfers"][0]["id"].as_i64().unwrap();
    let (status, v) = dest.json(
        "POST",
        &format!("/api/tournaments/{imported_tid}/settle/transfers/{first}/paid"),
        Some(json!({"paid": true})),
    );
    assert_eq!(status, 400, "legacy host-less mark refused: {v}");
    assert!(v["error"].as_str().unwrap().contains("host"), "{v}");
}

#[test]
fn settle_up_credit_collecting_checklist_round_trips_through_export() {
    // A minimised checklist whose host collects withheld event
    // credit (host set, absorb off) is a live shape only when
    // the tournament actually withheld credit; export/import
    // must accept it then, and refuse the same shape with the
    // withholding edited out.
    let server = Server::start(None);
    let (players, tid) = finished_event_credit_tournament(&server, 1000);
    let ann = players[0];
    let view = server.post(
        &format!("/api/tournaments/{tid}/settle/generate"),
        json!({"host_player_id": ann}),
    );
    assert_eq!(view["withheld_event_credit_cents"], 1500);
    let archive = server.get("/api/data/export?scope=all");
    assert_eq!(archive["settlement_checklists"][0]["mode"], "minimised");
    assert_eq!(
        archive["settlement_checklists"][0]["absorb_residual"],
        false
    );
    assert_eq!(archive["settlement_checklists"][0]["host_player_id"], ann);

    let dest = Server::start(None);
    let (status, report) = dest.json("POST", "/api/data/import?apply=true", Some(archive.clone()));
    assert_eq!(status, 200, "{report}");
    let imported_tid = dest.get("/api/tournaments")["tournaments"][0]["id"]
        .as_i64()
        .unwrap();
    let view = dest.get(&format!(
        "/api/tournaments/{imported_tid}/settle?host_player_id={ann}"
    ));
    assert_eq!(view["generated"], true, "checklist imported: {view}");
    assert_eq!(view["withheld_event_credit_cents"], 1500);

    // Same checklist shape, withholding removed: invalid file.
    let mut tampered = archive;
    for event in tampered["tournaments"].as_array_mut().unwrap() {
        event["tournament"]["event_credit_cents"] = json!(0);
        for entry in event["entries"].as_array_mut().unwrap() {
            entry["event_credit_cents"] = json!(0);
        }
    }
    let dest = Server::start(None);
    let (status, report) = dest.json("POST", "/api/data/import?apply=true", Some(tampered));
    assert_eq!(status, 400, "{report}");
}

#[test]
fn settle_up_gates_per_source_module() {
    // Cash off: cash settle 404s, tournament settle still routes
    // (404 only because the tournament does not exist).
    let server = Server::start_args(None, &["--no-cash"]);
    for path in [
        "/api/cash/sessions/1/settle",
        "/api/cash/sessions/1/settle.txt",
    ] {
        let (status, _) = server.json("GET", path, None);
        assert_eq!(status, 404, "GET {path} with cash disabled");
    }
    let (status, v) = server.json("GET", "/api/tournaments/999/settle", None);
    assert_eq!(status, 404);
    assert!(
        v["error"].as_str().unwrap().contains("Tournament"),
        "tournament settle routed, not module-gated: {v}"
    );

    // Tournaments off (cash-only): the mirror image, and cash
    // settle-up works end to end.
    let server = Server::start_args(None, &["--no-tournaments"]);
    let (status, v) = server.json("GET", "/api/tournaments/1/settle", None);
    assert_eq!(status, 404);
    assert_eq!(v["error"], "not found", "module guard 404: {v}");
    let players = server.add_players(&["Ann", "Ben"]);
    let sid = server.post("/api/cash/sessions", json!({"name": "Cash only"}))["id"]
        .as_i64()
        .unwrap();
    for player_id in &players {
        server.post(
            &format!("/api/cash/sessions/{sid}/seats"),
            json!({"player_id": player_id}),
        );
        server.post(
            &format!("/api/cash/sessions/{sid}/entries"),
            json!({"player_id": player_id, "kind": "buyin", "amount_cents": 5000}),
        );
    }
    server.post(
        &format!("/api/cash/sessions/{sid}/entries"),
        json!({"player_id": players[0], "kind": "cashout", "amount_cents": 10000}),
    );
    let view = server.get(&format!("/api/cash/sessions/{sid}/settle"));
    assert_eq!(view["transfers"][0]["amount_cents"], 5000);
    assert_eq!(view["transfers"][0]["from_player_id"], players[1]);
}

#[test]
fn mixed_night_combined_nets_and_settle() {
    let server = Server::start_credit(None);
    assert_eq!(server.get("/api/features")["mixed"], true);
    let players = server.add_players(&["Ann", "Ben", "Cat", "Dan"]);
    let (ann, ben, cat, dan) = (players[0], players[1], players[2], players[3]);
    let created = server.post(
        "/api/tournaments",
        json!({"profile_id": server.profile_id("NLHE $100 Re-Entry"),
               "name": "Friday mixed", "promo_cents": 0, "bounty_cents": 0}),
    );
    let tid = created["tournament"]["id"].as_i64().unwrap();
    for player_id in [ann, ben, cat] {
        server.post(
            &format!("/api/tournaments/{tid}/register"),
            json!({"player_id": player_id}),
        );
    }
    server.clock(tid, json!({"action": "start"}));

    // Open a linked cash session from the tournament; the name
    // defaults from the tournament.
    let session = server.post(
        &format!("/api/mixed/tournaments/{tid}/cash-sessions"),
        json!({"name": "", "seats": 2, "min_buyin_cents": 5000, "max_buyin_cents": 20000}),
    );
    let sid = session["id"].as_i64().unwrap();
    assert_eq!(session["tournament_id"], tid);
    assert_eq!(session["name"], "Friday mixed — cash");
    let overview = server.get(&format!("/api/mixed/tournaments/{tid}"));
    assert_eq!(overview["linked_sessions"].as_array().unwrap().len(), 1);
    assert_eq!(overview["available_sessions"].as_array().unwrap().len(), 0);

    // Link/unlink an existing session; a session linked elsewhere
    // cannot be stolen without unlinking first.
    let other = server.post("/api/cash/sessions", json!({"name": "Side cash"}));
    let other_sid = other["id"].as_i64().unwrap();
    let overview = server.post(
        &format!("/api/mixed/tournaments/{tid}/link"),
        json!({"cash_session_id": other_sid}),
    );
    assert_eq!(overview["linked_sessions"].as_array().unwrap().len(), 2);
    let created2 = server.post(
        "/api/tournaments",
        json!({"profile_id": server.profile_id("NLHE $100 Re-Entry"),
               "name": "Saturday"}),
    );
    let tid2 = created2["tournament"]["id"].as_i64().unwrap();
    let (status, _) = server.json(
        "POST",
        &format!("/api/mixed/tournaments/{tid2}/link"),
        Some(json!({"cash_session_id": other_sid})),
    );
    assert_eq!(status, 409, "linked elsewhere must unlink first");
    server.post(
        &format!("/api/mixed/tournaments/{tid}/unlink"),
        json!({"cash_session_id": other_sid}),
    );
    let (status, _) = server.json(
        "POST",
        &format!("/api/mixed/tournaments/{tid}/unlink"),
        Some(json!({"cash_session_id": other_sid})),
    );
    assert_eq!(status, 409, "double unlink is a conflict");

    // One-tap seating: only busted, entered players, once.
    let seat_busted = |player_id: i64, buyin: i64| {
        server.json(
            "POST",
            &format!("/api/mixed/tournaments/{tid}/cash-sessions/{sid}/seat-busted"),
            Some(json!({"player_id": player_id, "buyin_cents": buyin})),
        )
    };
    assert_eq!(seat_busted(ann, 10000).0, 409, "still alive");
    assert_eq!(seat_busted(dan, 10000).0, 409, "not entered");
    server.bust(tid, cat, ann);
    let (status, seated) = seat_busted(cat, 10000);
    assert_eq!(status, 200, "{seated}");
    assert_eq!(seated["seat_status"], "seated");
    assert_eq!(seated["seat_no"], 1);
    assert_eq!(seated["buyin_recorded"], true);
    assert_eq!(seat_busted(cat, 10000).0, 409, "already in the cash game");
    server.bust(tid, ben, ann);
    // Buy-in outside the stated range confirms before seating.
    let (status, warning) = seat_busted(ben, 1000);
    assert_eq!(status, 409);
    assert_eq!(warning["requires_confirmation"], true);
    let (status, seated) = server.json(
        "POST",
        &format!("/api/mixed/tournaments/{tid}/cash-sessions/{sid}/seat-busted"),
        Some(json!({"player_id": ben, "buyin_cents": 10000})),
    );
    assert_eq!(status, 200, "{seated}");
    assert_eq!(seated["seat_no"], 2);

    // Combined nets before finalize: provisional tournament nets
    // (paid in, no payouts yet), warned about, and combined
    // settle-up refuses until final payouts exist.
    let combined = server.get(&format!("/api/mixed/cash-sessions/{sid}/combined"));
    assert_eq!(combined["tournament_final"], false);
    assert!(
        combined["warnings"][0]
            .as_str()
            .unwrap()
            .contains("provisional"),
        "{combined}"
    );
    let cat_row = combined["players"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["player_id"] == cat)
        .unwrap();
    assert_eq!(cat_row["tournament_net_cents"], -10000);
    assert_eq!(cat_row["cash_net_cents"], -10000);
    assert_eq!(cat_row["combined_net_cents"], -20000);
    let (status, _) = server.json(
        "GET",
        &format!("/api/mixed/cash-sessions/{sid}/settle"),
        None,
    );
    assert_eq!(status, 409, "no combined settle before finalize");

    // Finalize: pool $300 pays $195/$105, so tournament nets are
    // Ann +95, Ben +5, Cat -100. Cash: Cat cashes out $150 (+50),
    // Ben $50 (-50). Combined: Ann +95, Ben -45, Cat -50.
    server.post(&format!("/api/tournaments/{tid}/finalize"), json!({}));
    for (player_id, out) in [(cat, 15000), (ben, 5000)] {
        server.post(
            &format!("/api/cash/sessions/{sid}/entries"),
            json!({"player_id": player_id, "kind": "cashout", "amount_cents": out}),
        );
    }
    // The winner can take a cash seat after the finish; the table
    // is full, so she waitlists and the buy-in is not recorded.
    let (status, seated) = seat_busted(ann, 10000);
    assert_eq!(status, 200, "{seated}");
    assert_eq!(seated["seat_status"], "waitlist");
    assert_eq!(seated["buyin_recorded"], false);
    assert!(seated["note"].as_str().unwrap().contains("Waitlisted"));

    let combined = server.get(&format!("/api/mixed/cash-sessions/{sid}/combined"));
    assert_eq!(combined["tournament_final"], true);
    let rows = combined["players"].as_array().unwrap();
    assert_eq!(rows[0]["player_id"], ann);
    assert_eq!(rows[0]["combined_net_cents"], 9500);
    let ben_row = rows.iter().find(|p| p["player_id"] == ben).unwrap();
    assert_eq!(ben_row["tournament_net_cents"], 500);
    assert_eq!(ben_row["cash_net_cents"], -5000);
    assert_eq!(ben_row["combined_net_cents"], -4500);

    // Combined settle-up: its own source kind, minimised over the
    // combined nets, with the split shown per player.
    let view = server.get(&format!("/api/mixed/cash-sessions/{sid}/settle"));
    assert_eq!(view["source_kind"], "mixed");
    assert_eq!(view["residual_cents"], 0);
    let transfers = view["transfers"].as_array().unwrap();
    assert_eq!(transfers.len(), 2);
    assert_eq!(transfers[0]["from_player_id"], cat);
    assert_eq!(transfers[0]["to_player_id"], ann);
    assert_eq!(transfers[0]["amount_cents"], 5000);
    assert_eq!(transfers[1]["from_player_id"], ben);
    assert_eq!(transfers[1]["amount_cents"], 4500);
    let ann_net = view["nets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["player_id"] == ann)
        .unwrap();
    assert_eq!(ann_net["tournament_net_cents"], 9500);
    assert_eq!(ann_net["cash_net_cents"], 0);

    // Checklist + paid mark; the cash-only view for the same
    // session is ungenerated but surfaces the combined
    // checklist as an overlapping sibling with its paid mark.
    let view = server.post(
        &format!("/api/mixed/cash-sessions/{sid}/settle/generate"),
        json!({}),
    );
    let first = view["transfers"][0]["id"].as_i64().unwrap();
    server.post(
        &format!("/api/mixed/cash-sessions/{sid}/settle/transfers/{first}/paid"),
        json!({"paid": true}),
    );
    assert_eq!(
        server
            .json("DELETE", &format!("/api/tournaments/{tid}"), None)
            .0,
        409,
        "deleting the tournament must not detach a paid mixed settlement"
    );
    let cash_view = server.get(&format!("/api/cash/sessions/{sid}/settle"));
    assert_eq!(cash_view["generated"], false, "cash checklist not saved");
    assert_eq!(cash_view["other_checklists"].as_array().unwrap().len(), 1);
    assert_eq!(cash_view["other_checklists"][0]["source_kind"], "mixed");
    assert_eq!(cash_view["other_checklists"][0]["paid_count"], 1);
    assert_eq!(cash_view["transfers"][0]["from_player_id"], ben);
    assert_eq!(cash_view["transfers"][0]["to_player_id"], cat);
    let (status, _, body) = server.raw(
        "GET",
        &format!("/api/mixed/cash-sessions/{sid}/settle.txt"),
        None,
        "text/plain",
    );
    assert_eq!(status, 200);
    let recap = String::from_utf8(body).unwrap();
    assert!(recap.contains("Cat pays Ann $50.00 (paid)"), "{recap}");

    // Unlinking keeps the checklist: combined reads conflict
    // while unlinked, and relinking brings the paid mark back.
    server.post(
        &format!("/api/mixed/tournaments/{tid}/unlink"),
        json!({"cash_session_id": sid}),
    );
    let (status, _) = server.json(
        "GET",
        &format!("/api/mixed/cash-sessions/{sid}/combined"),
        None,
    );
    assert_eq!(status, 409, "unlinked session has no combined nets");
    server.post(
        &format!("/api/mixed/tournaments/{tid}/link"),
        json!({"cash_session_id": sid}),
    );
    let view = server.get(&format!("/api/mixed/cash-sessions/{sid}/settle"));
    assert_eq!(view["paid_count"], 1, "checklist survives unlink/relink");

    // The link and the mixed checklist travel in exports and land
    // on import with the paid mark intact.
    let export = server.get("/api/data/export?scope=all");
    let dest = Server::start(None);
    let (status, report) = dest.json("POST", "/api/data/import?apply=true", Some(export));
    assert_eq!(status, 200, "{report}");
    let sessions = dest.get("/api/cash/sessions");
    let imported = sessions["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| !s["tournament_id"].is_null())
        .expect("linked session imported with its link");
    let imported_sid = imported["id"].as_i64().unwrap();
    let view = dest.get(&format!("/api/mixed/cash-sessions/{imported_sid}/settle"));
    assert_eq!(view["source_kind"], "mixed");
    assert_eq!(view["paid_count"], 1, "mixed paid mark imported: {view}");
    server.post(
        &format!("/api/mixed/cash-sessions/{sid}/settle/transfers/{first}/record-credit"),
        json!({}),
    );
    assert_eq!(
        server
            .json("DELETE", &format!("/api/tournaments/{tid}"), None)
            .0,
        409
    );
    let review = server.get(&format!("/api/mixed/cash-sessions/{sid}/settle"));
    assert!(review["transfers"][0]["credit_recorded_at"].is_number());
    assert_eq!(view["transfers"].as_array().unwrap().len(), 2);
}

#[test]
fn mixed_night_gates_on_both_modules() {
    let mixed_paths = [
        "/api/mixed/tournaments/1",
        "/api/mixed/cash-sessions/1/combined",
        "/api/mixed/cash-sessions/1/settle",
        "/api/mixed/cash-sessions/1/settle.txt",
    ];
    // Cash off: every mixed route is the module guard's plain
    // 404, and features report mixed off.
    let server = Server::start_args(None, &["--no-cash"]);
    let features = server.get("/api/features");
    assert_eq!(features["mixed"], false);
    assert_eq!(features["tournaments"], true);
    for path in mixed_paths {
        let (status, v) = server.json("GET", path, None);
        assert_eq!(status, 404, "GET {path} with cash disabled");
        assert_eq!(v["error"], "not found", "module guard 404: {v}");
    }
    let (status, _) = server.json(
        "POST",
        "/api/mixed/tournaments/1/link",
        Some(json!({"cash_session_id": 1})),
    );
    assert_eq!(status, 404);

    // Tournaments off (cash-only): the mirror image, and the cash
    // endpoints are not a side door for creating a link.
    let server = Server::start_args(None, &["--no-tournaments"]);
    let features = server.get("/api/features");
    assert_eq!(features["mixed"], false);
    assert_eq!(features["cash"], true);
    for path in mixed_paths {
        let (status, v) = server.json("GET", path, None);
        assert_eq!(status, 404, "GET {path} with tournaments disabled");
        assert_eq!(v["error"], "not found", "module guard 404: {v}");
    }
    let (status, _) = server.json(
        "POST",
        "/api/cash/sessions",
        Some(json!({"name": "Sneaky link", "tournament_id": 1})),
    );
    assert_eq!(status, 404, "no linking while tournaments are off");
    let session = server.post("/api/cash/sessions", json!({"name": "Cash only"}));
    let sid = session["id"].as_i64().unwrap();
    let (status, _) = server.json(
        "PATCH",
        &format!("/api/cash/sessions/{sid}"),
        Some(json!({"tournament_id": 1})),
    );
    assert_eq!(status, 404, "no linking via session edit either");
    // Clearing a link stays allowed cleanup.
    let (status, _) = server.json(
        "PATCH",
        &format!("/api/cash/sessions/{sid}"),
        Some(json!({"tournament_id": null})),
    );
    assert_eq!(status, 200);
}

#[test]
fn settle_parallel_checklists_replace_and_credit_reverses() {
    // H1/H3: switching mode/host/absorb must not mint a parallel
    // checklist that can be paid/recorded a second time, and
    // regenerating after credit recording must reverse the
    // ledger pair instead of duplicating it.
    let server = Server::start_credit(None);
    let players = server.add_players(&["Ann", "Ben", "Cat"]);
    let (ann, ben, cat) = (players[0], players[1], players[2]);
    let sid = server.post("/api/cash/sessions", json!({"name": "Friday cash"}))["id"]
        .as_i64()
        .unwrap();
    for player_id in [ann, ben, cat] {
        server.post(
            &format!("/api/cash/sessions/{sid}/seats"),
            json!({"player_id": player_id}),
        );
        server.post(
            &format!("/api/cash/sessions/{sid}/entries"),
            json!({"player_id": player_id, "kind": "buyin", "amount_cents": 10000}),
        );
    }
    // Ann +80, Ben -30, Cat -50.
    for (player_id, out) in [(ann, 18000), (ben, 7000), (cat, 5000)] {
        server.post(
            &format!("/api/cash/sessions/{sid}/entries"),
            json!({"player_id": player_id, "kind": "cashout", "amount_cents": out}),
        );
    }
    let balance = |player_id: i64| {
        server.get("/api/credit")["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["player_id"] == player_id)
            .unwrap()["balance_cents"]
            .as_i64()
            .unwrap()
    };
    let transfer_id = |view: &Value, from: i64| {
        view["transfers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["from_player_id"] == from)
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    };

    let view = server.post(
        &format!("/api/cash/sessions/{sid}/settle/generate"),
        json!({}),
    );
    let cat_transfer = transfer_id(&view, cat);
    let ben_transfer = transfer_id(&view, ben);
    server.post(
        &format!("/api/cash/sessions/{sid}/settle/transfers/{cat_transfer}/paid"),
        json!({"paid": true}),
    );
    server.post(
        &format!("/api/cash/sessions/{sid}/settle/transfers/{ben_transfer}/record-credit"),
        json!({}),
    );
    assert_eq!(balance(ben), 3000);
    assert_eq!(balance(ann), -3000);

    // A recorded transfer cannot be unmarked as paid (L1).
    let (status, v) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/settle/transfers/{ben_transfer}/paid"),
        Some(json!({"paid": false})),
    );
    assert_eq!(status, 409, "{v}");
    assert!(
        v["error"].as_str().unwrap().contains("credit ledger"),
        "{v}"
    );

    // Switching to host-is-bank surfaces the saved checklist and
    // generating over it needs confirmation naming the marks.
    let view = server.get(&format!(
        "/api/cash/sessions/{sid}/settle?mode=host_bank&host_player_id={ann}"
    ));
    assert_eq!(view["generated"], false);
    assert_eq!(view["other_checklists"][0]["paid_count"], 2);
    assert_eq!(view["other_checklists"][0]["credit_recorded_count"], 1);
    let (status, v) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/settle/generate"),
        Some(json!({"mode": "host_bank", "host_player_id": ann})),
    );
    assert_eq!(status, 409, "{v}");
    assert_eq!(v["requires_confirmation"], true);
    assert!(
        v["warnings"][0].as_str().unwrap().contains("replaces"),
        "{v}"
    );

    // Confirmed: one checklist remains, identical transfers keep
    // their paid/recorded state, and the ledger is not doubled.
    let view = server.post(
        &format!("/api/cash/sessions/{sid}/settle/generate"),
        json!({"mode": "host_bank", "host_player_id": ann, "confirm": true}),
    );
    assert_eq!(view["generated"], true);
    assert_eq!(
        view["paid_count"], 2,
        "identical transfers keep marks: {view}"
    );
    assert!(view["other_checklists"].as_array().unwrap().is_empty());
    let ben_now = transfer_id(&view, ben);
    let (status, _) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/settle/transfers/{ben_now}/record-credit"),
        Some(json!({})),
    );
    assert_eq!(status, 409, "carried recording cannot record again");
    assert_eq!(balance(ben), 3000, "no duplicate ledger pair");
    assert_eq!(balance(ann), -3000);
    let archive = server.get("/api/data/export?scope=all");
    assert_eq!(archive["settlements"].as_array().unwrap().len(), 2);
    assert_eq!(
        archive["settlement_checklists"].as_array().unwrap().len(),
        1
    );

    // Change the ledger so the recorded transfer is no longer
    // in the set: Ann +100, Ben -40, Cat -60. Marking from the
    // stale checklist is refused; regenerating warns that the
    // ledger entries reverse, and confirming backs them out.
    let detail = server.get(&format!("/api/cash/sessions/{sid}"));
    let entry_id = |player_id: i64, kind: &str| {
        detail["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["player_id"] == player_id && e["kind"] == kind)
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    };
    for (entry, amount) in [
        (entry_id(ann, "cashout"), 20000),
        (entry_id(ben, "cashout"), 6000),
        (entry_id(cat, "cashout"), 4000),
    ] {
        // Intermediate edits temporarily cash out more than the
        // table holds, so they confirm past that warning.
        let (status, _) = server.json(
            "PATCH",
            &format!("/api/cash/sessions/{sid}/entries/{entry}"),
            Some(json!({"amount_cents": amount, "confirm": true})),
        );
        assert_eq!(status, 200);
    }
    let (status, v) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/settle/transfers/{ben_now}/paid"),
        Some(json!({"paid": true})),
    );
    assert_eq!(status, 409, "stale checklist cannot be marked: {v}");
    assert!(v["error"].as_str().unwrap().contains("stale"), "{v}");
    let (status, v) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/settle/generate"),
        Some(json!({"mode": "host_bank", "host_player_id": ann})),
    );
    assert_eq!(status, 409, "{v}");
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("reverses their credit-ledger")),
        "warning names the ledger reversal: {v}"
    );
    let view = server.post(
        &format!("/api/cash/sessions/{sid}/settle/generate"),
        json!({"mode": "host_bank", "host_player_id": ann, "confirm": true}),
    );
    assert_eq!(view["paid_count"], 0);
    assert_eq!(balance(ben), 0, "recorded pair reversed, not duplicated");
    assert_eq!(balance(ann), 0);

    // Recording the new Ben transfer lands exactly once.
    let ben_new = transfer_id(&view, ben);
    server.post(
        &format!("/api/cash/sessions/{sid}/settle/transfers/{ben_new}/record-credit"),
        json!({}),
    );
    assert_eq!(balance(ben), 4000);
    assert_eq!(balance(ann), -4000);
}

#[test]
fn mixed_aggregate_counts_tournament_once_and_cross_kind_replaces() {
    // H2/M2: two linked sessions aggregate into one combined
    // checklist (tournament net once), cross-kind generation
    // replaces with confirmation, and a session cannot be
    // relinked straight to another tournament via PATCH.
    let server = Server::start(None);
    let players = server.add_players(&["Ann", "Ben", "Cat", "Dan"]);
    let (ann, ben, cat, dan) = (players[0], players[1], players[2], players[3]);
    let tid = server.post(
        "/api/tournaments",
        json!({"profile_id": server.profile_id("NLHE $100 Re-Entry"),
               "name": "Friday mixed", "promo_cents": 0, "bounty_cents": 0}),
    )["tournament"]["id"]
        .as_i64()
        .unwrap();
    for player_id in [ann, ben, cat] {
        server.post(
            &format!("/api/tournaments/{tid}/register"),
            json!({"player_id": player_id}),
        );
    }
    server.clock(tid, json!({"action": "start"}));
    server.bust(tid, cat, ann);
    server.bust(tid, ben, ann);
    server.post(&format!("/api/tournaments/{tid}/finalize"), json!({}));
    // Tournament nets: Ann +95, Ben +5, Cat -100.

    let open_linked = |name: &str| {
        server.post(
            &format!("/api/mixed/tournaments/{tid}/cash-sessions"),
            json!({"name": name, "seats": 9}),
        )["id"]
            .as_i64()
            .unwrap()
    };
    let cash_entry = |sid: i64, player_id: i64, kind: &str, amount: i64| {
        server.post(
            &format!("/api/cash/sessions/{sid}/entries"),
            json!({"player_id": player_id, "kind": kind, "amount_cents": amount}),
        );
    };
    let seat = |sid: i64, player_id: i64| {
        server.post(
            &format!("/api/cash/sessions/{sid}/seats"),
            json!({"player_id": player_id}),
        );
    };
    // Session 1: Cat +50, Ben -50. Session 2: Ann -100, Dan +100.
    let sid1 = open_linked("Table one");
    for player_id in [ben, cat] {
        seat(sid1, player_id);
        cash_entry(sid1, player_id, "buyin", 10000);
    }
    cash_entry(sid1, cat, "cashout", 15000);
    cash_entry(sid1, ben, "cashout", 5000);
    let sid2 = open_linked("Table two");
    for player_id in [ann, dan] {
        seat(sid2, player_id);
        cash_entry(sid2, player_id, "buyin", 10000);
    }
    cash_entry(sid2, dan, "cashout", 20000);
    // Ann's 1-cent cash-out exceeds the (now empty) table, so it
    // takes the confirmation path like any implausible cash-out.
    server.post(
        &format!("/api/cash/sessions/{sid2}/entries"),
        json!({"player_id": ann, "kind": "cashout", "amount_cents": 1, "confirm": true}),
    );
    // Ann's cash net is -9999 with a 1-cent cashout; adjust Dan
    // down by the same cent so the night sums to zero.
    cash_entry(sid2, dan, "adjustment", -1);

    // Combined figures are identical from either session and
    // count the tournament once: Ann -4.99, Ben -45, Cat -50,
    // Dan +99.99.
    let combined1 = server.get(&format!("/api/mixed/cash-sessions/{sid1}/combined"));
    let combined2 = server.get(&format!("/api/mixed/cash-sessions/{sid2}/combined"));
    assert_eq!(combined1["players"], combined2["players"]);
    assert_eq!(combined1["linked_sessions"].as_array().unwrap().len(), 2);
    let net_of = |view: &Value, player_id: i64| {
        view["players"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["player_id"] == player_id)
            .unwrap()["combined_net_cents"]
            .as_i64()
            .unwrap()
    };
    assert_eq!(net_of(&combined1, ann), -499);
    assert_eq!(net_of(&combined1, ben), -4500);
    assert_eq!(net_of(&combined1, cat), -5000);
    assert_eq!(net_of(&combined1, dan), 9999);
    assert!(
        combined1["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("counted once")),
        "{combined1}"
    );

    // Generate via session 1, mark one paid; session 2's panel
    // shows the same checklist with the same transfer ids.
    let view = server.post(
        &format!("/api/mixed/cash-sessions/{sid1}/settle/generate"),
        json!({}),
    );
    assert_eq!(view["checklist_source_id"], tid);
    assert_eq!(view["cash_session_ids"].as_array().unwrap().len(), 2);
    let first = view["transfers"][0]["id"].as_i64().unwrap();
    server.post(
        &format!("/api/mixed/cash-sessions/{sid1}/settle/transfers/{first}/paid"),
        json!({"paid": true}),
    );
    let view2 = server.get(&format!("/api/mixed/cash-sessions/{sid2}/settle"));
    assert_eq!(view2["generated"], true);
    assert_eq!(view2["paid_count"], 1);
    assert_eq!(view2["transfers"][0]["id"], first);

    // Cross-kind: cash-only generation over the paid combined
    // checklist needs confirmation; the tournament-only view
    // surfaces the combined sibling too.
    let cash_view = server.get(&format!("/api/cash/sessions/{sid1}/settle"));
    assert_eq!(cash_view["other_checklists"][0]["source_kind"], "mixed");
    assert_eq!(cash_view["other_checklists"][0]["paid_count"], 1);
    let (status, v) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid1}/settle/generate"),
        Some(json!({})),
    );
    assert_eq!(status, 409, "{v}");
    assert!(
        v["warnings"][0]
            .as_str()
            .unwrap()
            .contains("combined mixed-night checklist"),
        "{v}"
    );
    let tournament_view = server.get(&format!("/api/tournaments/{tid}/settle"));
    assert_eq!(
        tournament_view["other_checklists"][0]["source_kind"],
        "mixed"
    );

    // Confirming the tournament-only checklist replaces the
    // combined one; cash-only and tournament-only remain
    // disjoint (neither surfaces the other).
    server.post(
        &format!("/api/tournaments/{tid}/settle/generate"),
        json!({"confirm": true}),
    );
    let mixed_view = server.get(&format!("/api/mixed/cash-sessions/{sid1}/settle"));
    assert_eq!(mixed_view["generated"], false);
    assert_eq!(
        mixed_view["other_checklists"][0]["source_kind"],
        "tournament"
    );
    let cash_view = server.get(&format!("/api/cash/sessions/{sid1}/settle"));
    assert!(
        cash_view["other_checklists"].as_array().unwrap().is_empty(),
        "cash-only and tournament-only are disjoint: {cash_view}"
    );

    // PATCH cannot move a linked session straight to another
    // tournament; unlink first, then relink. The combined
    // checklist stays with its tournament throughout.
    server.post(
        &format!("/api/mixed/cash-sessions/{sid1}/settle/generate"),
        json!({"confirm": true}),
    );
    let tid2 = server.post(
        "/api/tournaments",
        json!({"profile_id": server.profile_id("NLHE $100 Re-Entry"),
               "name": "Saturday"}),
    )["tournament"]["id"]
        .as_i64()
        .unwrap();
    let (status, v) = server.json(
        "PATCH",
        &format!("/api/cash/sessions/{sid1}"),
        Some(json!({"tournament_id": tid2})),
    );
    assert_eq!(status, 409, "PATCH relink side door closed: {v}");
    let (status, _) = server.json(
        "PATCH",
        &format!("/api/cash/sessions/{sid1}"),
        Some(json!({"tournament_id": null})),
    );
    assert_eq!(status, 200);
    // The combined checklist survives on the tournament, now
    // stale because session 1 no longer aggregates into it.
    let mixed_view = server.get(&format!("/api/mixed/cash-sessions/{sid2}/settle"));
    assert_eq!(mixed_view["generated"], true);
    assert_eq!(mixed_view["stale"], true);
    let (status, _) = server.json(
        "PATCH",
        &format!("/api/cash/sessions/{sid1}"),
        Some(json!({"tournament_id": tid2})),
    );
    assert_eq!(status, 200);
    // Session 1 now belongs to an unfinished tournament: its
    // combined settle refuses on finalize, and never resurrects
    // the first tournament's checklist.
    let (status, _) = server.json(
        "GET",
        &format!("/api/mixed/cash-sessions/{sid1}/settle"),
        None,
    );
    assert_eq!(status, 409);
}

/// A finished two-player mixed night with its combined
/// checklist generated and the (single) transfer marked paid.
/// Returns (tournament id, linked cash session id).
fn paid_mixed_night(server: &Server) -> (i64, i64) {
    let players = server.add_players(&["Ann", "Ben"]);
    let (ann, ben) = (players[0], players[1]);
    let tid = server.post(
        "/api/tournaments",
        json!({"profile_id": server.profile_id("NLHE $100 Re-Entry"),
               "name": "Friday mixed", "promo_cents": 0, "bounty_cents": 0}),
    )["tournament"]["id"]
        .as_i64()
        .unwrap();
    for player_id in [ann, ben] {
        server.post(
            &format!("/api/tournaments/{tid}/register"),
            json!({"player_id": player_id}),
        );
    }
    server.clock(tid, json!({"action": "start"}));
    server.bust(tid, ben, ann);
    server.post(&format!("/api/tournaments/{tid}/finalize"), json!({}));
    let sid = server.post(
        &format!("/api/mixed/tournaments/{tid}/cash-sessions"),
        json!({"name": "Friday cash", "seats": 9}),
    )["id"]
        .as_i64()
        .unwrap();
    for player_id in [ann, ben] {
        server.post(
            &format!("/api/cash/sessions/{sid}/seats"),
            json!({"player_id": player_id}),
        );
        server.post(
            &format!("/api/cash/sessions/{sid}/entries"),
            json!({"player_id": player_id, "kind": "buyin", "amount_cents": 10000}),
        );
    }
    for (player_id, out) in [(ann, 15000), (ben, 5000)] {
        server.post(
            &format!("/api/cash/sessions/{sid}/entries"),
            json!({"player_id": player_id, "kind": "cashout", "amount_cents": out}),
        );
    }
    let view = server.post(
        &format!("/api/mixed/cash-sessions/{sid}/settle/generate"),
        json!({}),
    );
    let transfers = view["transfers"].as_array().unwrap();
    assert_eq!(transfers.len(), 1, "{view}");
    let first = transfers[0]["id"].as_i64().unwrap();
    server.post(
        &format!("/api/mixed/cash-sessions/{sid}/settle/transfers/{first}/paid"),
        json!({"paid": true}),
    );
    (tid, sid)
}

fn drawer_status(server: &Server, sid: i64) -> u16 {
    server
        .json(
            "POST",
            "/api/cash/drawer",
            Some(
                json!({"label": "Friday", "opening_cents": 0, "counted_cents": 0,
                        "other_cents": 0, "note": "", "sessions": [sid],
                        "tournaments": [], "promotions": []}),
            ),
        )
        .0
}

#[test]
fn repro_drawer_still_excludes_mixed_paid_session_after_unlink() {
    // Dec 23 audit H2: unlinking must not make a peer-to-peer
    // paid mixed session count as drawer cash again.
    let server = Server::start(None);
    let (tid, sid) = paid_mixed_night(&server);
    assert_eq!(drawer_status(&server, sid), 409, "paid while linked");
    server.post(
        &format!("/api/mixed/tournaments/{tid}/unlink"),
        json!({"cash_session_id": sid}),
    );
    assert_eq!(
        drawer_status(&server, sid),
        409,
        "paid combined checklist still covers the unlinked session"
    );
    // An unrelated session is not excluded by the checklist.
    let other = server.post("/api/cash/sessions", json!({"name": "Side cash"}))["id"]
        .as_i64()
        .unwrap();
    assert_eq!(drawer_status(&server, other), 200);
}

#[test]
fn paid_session_cannot_settle_again_under_another_tournament() {
    let s = Server::start(None);
    let (first, sid) = paid_mixed_night(&s);
    let second = s.start_tournament("NLHE $100 Re-Entry", &[1, 2], None);
    s.bust(second, 2, 1);
    s.post(&format!("/api/tournaments/{second}/finalize"), json!({}));
    s.post(
        &format!("/api/mixed/tournaments/{first}/unlink"),
        json!({"cash_session_id":sid}),
    );
    s.post(
        &format!("/api/mixed/tournaments/{second}/link"),
        json!({"cash_session_id":sid}),
    );
    for confirm in [false, true] {
        let (code, error) = s.json(
            "POST",
            &format!("/api/mixed/cash-sessions/{sid}/settle/generate"),
            Some(json!({"confirm":confirm})),
        );
        assert_eq!(code, 409, "{error}");
        assert!(error["error"]
            .as_str()
            .unwrap()
            .contains("Another tournament"));
    }
    let mut file = s.get("/api/data/export?scope=all");
    assert_eq!(file["settlements"].as_array().unwrap().len(), 1);
    let mut header = file["settlement_checklists"][0].clone();
    header["tournament_id"] = json!(second);
    header["source_id"] = json!(second);
    file["settlement_checklists"]
        .as_array_mut()
        .unwrap()
        .push(header);
    let dest = Server::start(None);
    for path in ["/api/data/import", "/api/data/import?apply=true"] {
        let (code, error) = dest.json("POST", path, Some(file.clone()));
        assert_eq!(code, 400, "{error}");
        assert!(
            error["error"]
                .as_str()
                .unwrap()
                .contains("same cash session"),
            "{error}"
        );
    }
    assert_eq!(dest.get("/api/players")["players"], json!([]));
}

#[test]
fn repro_mixed_paid_checklist_survives_export_after_unlink() {
    // Dec 23 audit M1: the combined checklist belongs to the
    // tournament, so unlinking a session must not silently drop
    // it (and its paid mark) from an export.
    let server = Server::start(None);
    let (tid, sid) = paid_mixed_night(&server);
    server.post(
        &format!("/api/mixed/tournaments/{tid}/unlink"),
        json!({"cash_session_id": sid}),
    );

    let export = server.get("/api/data/export?scope=all");
    let settlements = export["settlements"]
        .as_array()
        .expect("paid mixed checklist travels after unlink");
    assert_eq!(settlements.len(), 1, "{export}");
    assert_eq!(settlements[0]["source_kind"], "mixed");
    assert_eq!(settlements[0]["source_id"], tid);
    assert!(settlements[0]["paid_at"].is_number(), "{export}");
    let headers = export["settlement_checklists"].as_array().unwrap();
    assert_eq!(headers.len(), 1, "{export}");
    assert_eq!(
        headers[0]["cash_session_ids"],
        json!([sid]),
        "aggregated-session snapshot travels with the header"
    );

    // Restore: the paid mark survives (no unsettled
    // resurrection), the session arrives unlinked, and the
    // restored snapshot still excludes it from the drawer.
    let dest = Server::start(None);
    let (status, report) = dest.json("POST", "/api/data/import?apply=true", Some(export));
    assert_eq!(status, 200, "{report}");
    let sessions = dest.get("/api/cash/sessions");
    let imported = sessions["sessions"].as_array().unwrap();
    assert_eq!(imported.len(), 1, "{sessions}");
    assert!(imported[0]["tournament_id"].is_null(), "{sessions}");
    let imported_sid = imported[0]["id"].as_i64().unwrap();
    assert_eq!(
        drawer_status(&dest, imported_sid),
        409,
        "restored snapshot excludes the session from the drawer"
    );
    let imported_tid = dest.get("/api/tournaments")["tournaments"][0]["id"]
        .as_i64()
        .unwrap();
    dest.post(
        &format!("/api/mixed/tournaments/{imported_tid}/link"),
        json!({"cash_session_id": imported_sid}),
    );
    let view = dest.get(&format!("/api/mixed/cash-sessions/{imported_sid}/settle"));
    assert_eq!(view["paid_count"], 1, "paid mark restored: {view}");

    // Partial export: the tournament alone still carries its
    // combined checklist (the cash session itself stays behind,
    // as cash sections only travel in all-data exports).
    let partial = server.get(&format!("/api/data/export?scope=tournaments&id={tid}"));
    let settlements = partial["settlements"]
        .as_array()
        .expect("mixed checklist travels with its tournament");
    assert_eq!(settlements.len(), 1, "{partial}");
    assert!(settlements[0]["paid_at"].is_number(), "{partial}");
    assert!(partial.get("cash").is_none(), "{partial}");
    let dest2 = Server::start(None);
    let (status, report) = dest2.json("POST", "/api/data/import?apply=true", Some(partial));
    assert_eq!(status, 200, "{report}");
    let imported_tid2 = dest2.get("/api/tournaments")["tournaments"][0]["id"]
        .as_i64()
        .unwrap();
    let view = dest2.get(&format!("/api/tournaments/{imported_tid2}/settle"));
    assert_eq!(
        view["other_checklists"][0]["source_kind"], "mixed",
        "{view}"
    );
    assert_eq!(view["other_checklists"][0]["paid_count"], 1, "{view}");
}

#[test]
fn settle_empty_checklist_marker_delete_orphans() {
    // M15/L8: an empty checklist is generated (and goes stale),
    // travels in exports, and deleting its source deletes it.
    let server = Server::start(None);
    let players = server.add_players(&["Ann", "Ben"]);
    let (ann, ben) = (players[0], players[1]);

    // Tournament checklist does not orphan on tournament delete.
    let tid = server.post(
        "/api/tournaments",
        json!({"profile_id": server.profile_id("NLHE $100 Re-Entry"),
               "name": "Delete me", "promo_cents": 0, "bounty_cents": 0}),
    )["tournament"]["id"]
        .as_i64()
        .unwrap();
    for player_id in [ann, ben] {
        server.post(
            &format!("/api/tournaments/{tid}/register"),
            json!({"player_id": player_id}),
        );
    }
    server.clock(tid, json!({"action": "start"}));
    server.bust(tid, ben, ann);
    server.post(&format!("/api/tournaments/{tid}/finalize"), json!({}));
    server.post(
        &format!("/api/tournaments/{tid}/settle/generate"),
        json!({}),
    );
    let (status, _) = server.json("DELETE", &format!("/api/tournaments/{tid}"), None);
    assert_eq!(status, 200);
    let archive = server.get("/api/data/export?scope=all");
    // Empty sections are omitted from the file entirely.
    assert!(archive.get("settlements").is_none(), "{archive}");
    assert!(archive.get("settlement_checklists").is_none(), "{archive}");

    // Everyone square: generating persists a marker with zero
    // transfers, distinguishable from never-generated.
    let sid = server.post("/api/cash/sessions", json!({"name": "Square"}))["id"]
        .as_i64()
        .unwrap();
    for player_id in [ann, ben] {
        server.post(
            &format!("/api/cash/sessions/{sid}/seats"),
            json!({"player_id": player_id}),
        );
        server.post(
            &format!("/api/cash/sessions/{sid}/entries"),
            json!({"player_id": player_id, "kind": "buyin", "amount_cents": 10000}),
        );
        server.post(
            &format!("/api/cash/sessions/{sid}/entries"),
            json!({"player_id": player_id, "kind": "cashout", "amount_cents": 10000}),
        );
    }
    let view = server.get(&format!("/api/cash/sessions/{sid}/settle"));
    assert_eq!(view["generated"], false);
    let view = server.post(
        &format!("/api/cash/sessions/{sid}/settle/generate"),
        json!({}),
    );
    assert_eq!(
        view["generated"], true,
        "empty checklist is generated: {view}"
    );
    assert_eq!(view["stale"], false);
    assert!(view["transfers"].as_array().unwrap().is_empty());
    assert!(view["generated_at"].is_number());

    // The marker travels in exports and lands on import.
    let archive = server.get("/api/data/export?scope=all");
    assert_eq!(
        archive["settlement_checklists"].as_array().unwrap().len(),
        1
    );
    let dest = Server::start(None);
    let (status, report) = dest.json("POST", "/api/data/import?apply=true", Some(archive));
    assert_eq!(status, 200, "{report}");
    let imported_sid = dest.get("/api/cash/sessions")["sessions"][0]["id"]
        .as_i64()
        .unwrap();
    let view = dest.get(&format!("/api/cash/sessions/{imported_sid}/settle"));
    assert_eq!(view["generated"], true, "empty marker imported: {view}");

    // Nets move: the saved empty checklist is now stale.
    for (player_id, amount) in [(ann, 1000), (ben, -1000)] {
        server.post(
            &format!("/api/cash/sessions/{sid}/entries"),
            json!({"player_id": player_id, "kind": "adjustment", "amount_cents": amount}),
        );
    }
    let view = server.get(&format!("/api/cash/sessions/{sid}/settle"));
    assert_eq!(view["generated"], true);
    assert_eq!(view["stale"], true, "empty checklist goes stale: {view}");
    assert_eq!(view["transfers"].as_array().unwrap().len(), 1);
    let view = server.post(
        &format!("/api/cash/sessions/{sid}/settle/generate"),
        json!({}),
    );
    assert_eq!(view["stale"], false);

    // Deleting a session deletes its checklist marker too.
    let empty_sid = server.post("/api/cash/sessions", json!({"name": "Empty"}))["id"]
        .as_i64()
        .unwrap();
    server.post(
        &format!("/api/cash/sessions/{empty_sid}/settle/generate"),
        json!({}),
    );
    let (status, _) = server.json("DELETE", &format!("/api/cash/sessions/{empty_sid}"), None);
    assert_eq!(status, 200);
    let archive = server.get("/api/data/export?scope=all");
    assert_eq!(
        archive["settlement_checklists"].as_array().unwrap().len(),
        1,
        "only the surviving session's checklist remains: {archive}"
    );
}

#[test]
fn record_credit_caps_and_credit_limit_policy() {
    // Part 3 M2: record-credit obeys the ledger amount cap and
    // the credit-limit policy (warn confirms, block refuses).
    let server = Server::start_credit(None);
    let players = server.add_players(&["Ann", "Ben", "Cat", "Dan", "Eve"]);
    let (ann, ben, cat, dan, eve) = (players[0], players[1], players[2], players[3], players[4]);
    const MAX: i64 = 10_000_000_000;

    // A transfer above the ledger cap (aggregated from capped
    // entries) cannot be recorded.
    let sid = server.post("/api/cash/sessions", json!({"name": "Whales"}))["id"]
        .as_i64()
        .unwrap();
    for player_id in [dan, eve] {
        server.post(
            &format!("/api/cash/sessions/{sid}/seats"),
            json!({"player_id": player_id}),
        );
    }
    for _ in 0..2 {
        server.post(
            &format!("/api/cash/sessions/{sid}/entries"),
            json!({"player_id": dan, "kind": "buyin", "amount_cents": MAX}),
        );
    }
    server.post(
        &format!("/api/cash/sessions/{sid}/entries"),
        json!({"player_id": eve, "kind": "buyin", "amount_cents": MAX}),
    );
    for _ in 0..3 {
        server.post(
            &format!("/api/cash/sessions/{sid}/entries"),
            json!({"player_id": eve, "kind": "cashout", "amount_cents": MAX}),
        );
    }
    let view = server.post(
        &format!("/api/cash/sessions/{sid}/settle/generate"),
        json!({}),
    );
    assert_eq!(view["transfers"][0]["amount_cents"], 2 * MAX);
    let whale = view["transfers"][0]["id"].as_i64().unwrap();
    let (status, v) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/settle/transfers/{whale}/record-credit"),
        Some(json!({})),
    );
    assert_eq!(status, 400, "{v}");
    assert!(
        v["error"].as_str().unwrap().contains("maximum entry"),
        "{v}"
    );

    // Credit-limit policy on the recipient withdrawal side.
    let sid = server.post("/api/cash/sessions", json!({"name": "Small"}))["id"]
        .as_i64()
        .unwrap();
    for player_id in [ann, ben, cat] {
        server.post(
            &format!("/api/cash/sessions/{sid}/seats"),
            json!({"player_id": player_id}),
        );
        server.post(
            &format!("/api/cash/sessions/{sid}/entries"),
            json!({"player_id": player_id, "kind": "buyin", "amount_cents": 10000}),
        );
    }
    for (player_id, out) in [(ann, 18000), (ben, 7000), (cat, 5000)] {
        server.post(
            &format!("/api/cash/sessions/{sid}/entries"),
            json!({"player_id": player_id, "kind": "cashout", "amount_cents": out}),
        );
    }
    let view = server.post(
        &format!("/api/cash/sessions/{sid}/settle/generate"),
        json!({}),
    );
    let transfer_id = |from: i64| {
        view["transfers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["from_player_id"] == from)
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    };
    let (status, v) = server.json(
        "PUT",
        "/api/credit/settings",
        Some(json!({"credit_limit_mode": "warn", "default_credit_limit_cents": 1000})),
    );
    assert_eq!(status, 200, "{v}");
    // Ben -> Ann $30 takes Ann $30 into debt, over the $10
    // limit: warn mode confirms first.
    let ben_transfer = transfer_id(ben);
    let (status, v) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/settle/transfers/{ben_transfer}/record-credit"),
        Some(json!({})),
    );
    assert_eq!(status, 409, "{v}");
    assert_eq!(v["requires_confirmation"], true);
    assert!(
        v["warnings"][0].as_str().unwrap().contains("credit limit"),
        "{v}"
    );
    let (status, _) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/settle/transfers/{ben_transfer}/record-credit"),
        Some(json!({"confirm": true})),
    );
    assert_eq!(status, 200);
    // Block mode refuses the next one outright.
    let (status, v) = server.json(
        "PUT",
        "/api/credit/settings",
        Some(json!({"credit_limit_mode": "block", "default_credit_limit_cents": 1000})),
    );
    assert_eq!(status, 200, "{v}");
    let cat_transfer = transfer_id(cat);
    let (status, v) = server.json(
        "POST",
        &format!("/api/cash/sessions/{sid}/settle/transfers/{cat_transfer}/record-credit"),
        Some(json!({"confirm": true})),
    );
    assert_eq!(status, 400, "block mode refuses even confirmed: {v}");
    assert!(v["error"].as_str().unwrap().contains("credit limit"), "{v}");
}

#[test]
fn house_fee_finalize_discards_slice_and_settle_residual() {
    let server = Server::start(None);
    let players = server.add_players(&["Ann", "Ben", "Cat"]);
    let (ann, ben, cat) = (players[0], players[1], players[2]);
    let profile_id = server.profile_id("NLHE $100 Re-Entry");

    // $100 = $60 prize + $25 bounty + $5 promo + $10 house fee.
    // A fee that does not fit after bounty+promo, and a re-entry
    // priced under bounty+promo+house, are both rejected.
    for body in [
        json!({"profile_id": profile_id, "bounty_cents": 2500,
               "promo_cents": 500, "house_fee_cents": 7001}),
        json!({"profile_id": profile_id, "bounty_cents": 2500,
               "promo_cents": 500, "house_fee_cents": 1000,
               "reentry_enabled": true, "reentry_cost_cents": 3999}),
    ] {
        let (status, v) = server.json("POST", "/api/tournaments", Some(body));
        assert_eq!(status, 400, "invalid house-fee config rejected: {v}");
    }

    let created = server.post(
        "/api/tournaments",
        json!({"profile_id": profile_id, "name": "House fee test",
               "buyin_cents": 10000, "bounty_cents": 2500,
               "promo_cents": 500, "house_fee_cents": 1000,
               "reentry_enabled": true, "reentry_cost_cents": 10000,
               "reentry_chips": 25000}),
    );
    assert_eq!(created["tournament"]["house_fee_cents"], 1000);
    let tid = created["tournament"]["id"].as_i64().unwrap();
    for player_id in &players {
        server.post(
            &format!("/api/tournaments/{tid}/register"),
            json!({"player_id": player_id}),
        );
    }
    server.clock(tid, json!({"action": "start"}));
    let state = server.state(tid);
    assert_eq!(cents(&state["prize_pool_cents"]), 18_000);
    assert_eq!(cents(&state["bounty_pool_cents"]), 7_500);
    assert_eq!(cents(&state["promo_pool_cents"]), 1_500);
    assert_eq!(cents(&state["house_fee_pool_cents"]), 3_000);
    assert_eq!(cents(&state["house_fee_cents"]), 1_000);

    // The dashboard live card carries the house-fee pool too.
    let dash = server.get("/api/dashboard");
    let live = dash["live"].as_array().unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(cents(&live[0]["house_fee_pool_cents"]), 3_000);

    // Cat busts and re-enters: every slice is funded again.
    server.bust(tid, cat, ann);
    server.post(
        &format!("/api/tournaments/{tid}/entries"),
        json!({"player_id": cat, "kind": "reentry"}),
    );
    let state = server.state(tid);
    assert_eq!(state["total_entries"], 4);
    assert_eq!(cents(&state["prize_pool_cents"]), 24_000);
    assert_eq!(cents(&state["bounty_pool_cents"]), 10_000);
    assert_eq!(cents(&state["promo_pool_cents"]), 2_000);
    assert_eq!(cents(&state["house_fee_pool_cents"]), 4_000);

    server.bust(tid, cat, ann);
    server.bust(tid, ben, ann);
    let done = server.post(&format!("/api/tournaments/{tid}/finalize"), json!({}));
    assert_eq!(done["status"], "finished");
    // Finalize discards promo + house like displayed: payouts and
    // bounties conserve collected ($400) minus those two slices.
    let payouts: i64 = done["players"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| cents(&p["payout_cents"]))
        .sum();
    let bounties: i64 = done["players"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| cents(&p["bounty_cents"]))
        .sum();
    assert_eq!(payouts, 24_000);
    assert_eq!(bounties, 10_000);
    assert_eq!(payouts + bounties + 2_000 + 4_000, 40_000);

    // Settle-up: promo + house slices are the residual, named as such.
    let view = server.get(&format!("/api/tournaments/{tid}/settle"));
    assert_eq!(view["residual_cents"], -6_000);
    assert!(
        view["warnings"][0].as_str().unwrap().contains("house-fee"),
        "{view}"
    );
}

#[test]
fn event_credit_accrues_per_entry_and_redeems() {
    let server = Server::start(None);
    let players = server.add_players(&["Ann", "Ben", "Cat"]);
    let (ann, ben, cat) = (players[0], players[1], players[2]);
    // The rotating preset ships seeded: $100 = $95 prize + $5 credit.
    let profile_id = server.profile_id("NLHE $100 Event Credit");
    let profile = server.get(&format!("/api/profiles/{profile_id}"));
    assert_eq!(profile["profile"]["event_credit_cents"], 500);
    assert_eq!(profile["profile"]["promo_cents"], 0);

    // A slice that does not fit after bounty+promo+house, and a
    // re-entry priced under the full carve-out, are rejected.
    for body in [
        json!({"profile_id": profile_id, "event_credit_cents": 10001}),
        json!({"profile_id": profile_id, "event_credit_cents": 500,
               "reentry_enabled": true, "reentry_cost_cents": 499}),
    ] {
        let (status, v) = server.json("POST", "/api/tournaments", Some(body));
        assert_eq!(status, 400, "invalid event-credit config rejected: {v}");
    }

    // Rebuys/add-ons enabled to prove they accrue nothing.
    let created = server.post(
        "/api/tournaments",
        json!({"profile_id": profile_id, "name": "Event credit test",
               "rebuy_enabled": true, "rebuy_cost_cents": 5000,
               "rebuy_chips": 10000, "rebuy_until_level": 7,
               "addon_enabled": true, "addon_cost_cents": 5000,
               "addon_chips": 10000}),
    );
    assert_eq!(created["tournament"]["event_credit_cents"], 500);
    let tid = created["tournament"]["id"].as_i64().unwrap();
    for player_id in &players {
        server.post(
            &format!("/api/tournaments/{tid}/register"),
            json!({"player_id": player_id}),
        );
    }
    server.clock(tid, json!({"action": "start"}));
    let state = server.state(tid);
    assert_eq!(cents(&state["prize_pool_cents"]), 28_500);
    assert_eq!(cents(&state["event_credit_pool_cents"]), 1_500);
    assert_eq!(cents(&state["event_credit_cents"]), 500);
    assert_eq!(cents(&player(&state, ann)["event_credit_cents"]), 500);

    // Cat busts and re-enters: another $5 accrues. Ann rebuys and
    // adds on: prize money only, no accrual.
    server.bust(tid, cat, ann);
    server.post(
        &format!("/api/tournaments/{tid}/entries"),
        json!({"player_id": cat, "kind": "reentry"}),
    );
    server.post(
        &format!("/api/tournaments/{tid}/entries"),
        json!({"player_id": ann, "kind": "rebuy"}),
    );
    server.post(
        &format!("/api/tournaments/{tid}/entries"),
        json!({"player_id": ann, "kind": "addon"}),
    );
    // Ben surrenders and re-enters: a funded entry, accrues again.
    server.post(
        &format!("/api/tournaments/{tid}/entries"),
        json!({"player_id": ben, "kind": "surrender"}),
    );
    let state = server.state(tid);
    // Collected 3x$100 + $100 re-entry + $50 rebuy + $50 add-on
    // + $100 surrender = $600; credit slice 5 funded x $5 = $25.
    assert_eq!(cents(&state["event_credit_pool_cents"]), 2_500);
    assert_eq!(cents(&state["prize_pool_cents"]), 57_500);
    assert_eq!(cents(&player(&state, ann)["event_credit_cents"]), 500);
    assert_eq!(cents(&player(&state, ben)["event_credit_cents"]), 1_000);
    assert_eq!(cents(&player(&state, cat)["event_credit_cents"]), 1_000);

    // Ledger view while running: accruals are pending, not yet
    // vested, so balances are zero and nothing is redeemable.
    let ledger = server.get("/api/event-credit");
    assert_eq!(ledger["total_balance_cents"], 0);
    assert_eq!(ledger["total_pending_cents"], 2_500);
    let cat_row = event_credit_row(&ledger, cat);
    assert_eq!(cat_row["accrued_cents"], 0, "nothing vested yet");
    assert_eq!(cat_row["pending_cents"], 1_000);
    assert_eq!(cat_row["cancelled_cents"], 0);
    assert_eq!(cat_row["funded_entries"], 0, "vested funded entries only");
    assert_eq!(cat_row["pending_entries"], 2);
    assert_eq!(cat_row["balance_cents"], 0);
    let detail = server.get(&format!("/api/event-credit/players/{cat}"));
    assert_eq!(detail["accrued_cents"], 0);
    assert_eq!(detail["pending_cents"], 1_000);
    assert_eq!(detail["accruals"].as_array().unwrap().len(), 2);
    assert_eq!(detail["accruals"][1]["kind"], "reentry");
    assert_eq!(detail["accruals"][1]["tournament_status"], "running");
    assert_eq!(detail["accruals"][1]["vested"], false);

    // Redeeming pending credit is refused, naming the pending
    // amount; sign errors are refused too.
    let (status, v) = server.json(
        "POST",
        "/api/event-credit/adjustments",
        Some(
            json!({"player_id": cat, "kind": "redeem", "amount_cents": -700,
                    "note": "Main Event entry"}),
        ),
    );
    assert_eq!(status, 409, "pending credit is not redeemable: {v}");
    assert!(
        v["error"].as_str().unwrap().contains("1000 cents pending"),
        "{v}"
    );
    for body in [
        json!({"player_id": cat, "kind": "redeem", "amount_cents": -1001}),
        json!({"player_id": cat, "kind": "redeem", "amount_cents": 500}),
        json!({"player_id": cat, "kind": "adjustment", "amount_cents": 0}),
        json!({"player_id": cat, "kind": "gift", "amount_cents": -500}),
    ] {
        let (status, v) = server.json("POST", "/api/event-credit/adjustments", Some(body));
        assert!(status == 400 || status == 409, "rejected: {status} {v}");
    }

    // Finalize: payouts conserve collected minus the credit
    // slice, and the pending accruals vest.
    server.bust(tid, cat, ann);
    server.bust(tid, ben, ann);
    let done = server.post(&format!("/api/tournaments/{tid}/finalize"), json!({}));
    assert_eq!(done["status"], "finished");
    let payouts: i64 = done["players"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| cents(&p["payout_cents"]))
        .sum();
    assert_eq!(payouts, 57_500);
    assert_eq!(payouts + 2_500, 60_000);
    let ledger = server.get("/api/event-credit");
    assert_eq!(ledger["total_balance_cents"], 2_500);
    assert_eq!(ledger["total_pending_cents"], 0);
    let cat_row = event_credit_row(&ledger, cat);
    assert_eq!(cat_row["accrued_cents"], 1_000);
    assert_eq!(cat_row["pending_cents"], 0);
    assert_eq!(cat_row["funded_entries"], 2);
    assert_eq!(cat_row["pending_entries"], 0);
    assert_eq!(cat_row["balance_cents"], 1_000);
    let detail = server.get(&format!("/api/event-credit/players/{cat}"));
    assert_eq!(detail["accruals"][1]["tournament_status"], "finished");
    assert_eq!(detail["accruals"][1]["vested"], true);

    // Now the vested credit can be redeemed; over-redemption of
    // the remaining balance is still refused.
    let redeemed = server.post(
        "/api/event-credit/adjustments",
        json!({"player_id": cat, "kind": "redeem", "amount_cents": -700,
               "note": "Main Event entry"}),
    );
    assert_eq!(redeemed["balance_cents"], 300);
    assert_eq!(redeemed["pending_cents"], 0);
    let ledger = server.get("/api/event-credit");
    assert_eq!(ledger["total_balance_cents"], 1_800);
    assert_eq!(ledger["adjustments"][0]["kind"], "redeem");

    // Settle-up names the withheld event-credit slice: the
    // host-less preview still shows it in the residual and warns
    // to pick a host to collect it (with a host, the residual
    // excludes it — see settle_up_collects_withheld_event_credit_by_default).
    let view = server.get(&format!("/api/tournaments/{tid}/settle"));
    assert_eq!(view["withheld_event_credit_cents"], 2_500);
    assert_eq!(view["residual_cents"], -2_500);
    assert!(
        view["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("Pick a host")),
        "{view}"
    );
}

#[test]
fn event_credit_pending_only_players_appear_in_overview() {
    let server = Server::start(None);
    let players = server.add_players(&["Ann", "Ben"]);
    let (ann, ben) = (players[0], players[1]);
    let tid = start_event_credit(&server, &players);

    // Nobody has vested anything, but both pending accruals are
    // listed with zero balances.
    let ledger = server.get("/api/event-credit");
    assert_eq!(ledger["total_balance_cents"], 0);
    assert_eq!(ledger["total_pending_cents"], 1_000);
    for player_id in [ann, ben] {
        let row = event_credit_row(&ledger, player_id);
        assert_eq!(row["accrued_cents"], 0);
        assert_eq!(row["pending_cents"], 500);
        assert_eq!(row["funded_entries"], 0);
        assert_eq!(row["pending_entries"], 1);
        assert_eq!(row["balance_cents"], 0);
    }
    // The tournament list names the pending pool for the delete
    // confirmation.
    let tournaments = server.get("/api/tournaments");
    let row = tournaments["tournaments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == tid)
        .unwrap();
    assert_eq!(row["event_credit_pool_cents"], 1_000);
    assert_eq!(row["status"], "running");
}

#[test]
fn event_credit_cancel_voids_pending_and_blocks_redemption() {
    let server = Server::start(None);
    let players = server.add_players(&["Ann", "Ben"]);
    let ann = players[0];
    let tid = start_event_credit(&server, &players);

    // Pending credit cannot be redeemed before the event is played.
    let (status, v) = server.json(
        "POST",
        "/api/event-credit/adjustments",
        Some(json!({"player_id": ann, "kind": "redeem", "amount_cents": -500})),
    );
    assert_eq!(status, 409, "redeem before finalize: {v}");

    // Cancelling voids the pending accrual by derivation: no
    // ledger rows are written, and the credit never vests.
    let cancelled = server.clock(tid, json!({"action": "cancel"}));
    assert_eq!(cancelled["status"], "cancelled");
    let ledger = server.get("/api/event-credit");
    assert_eq!(ledger["total_balance_cents"], 0);
    assert_eq!(ledger["total_pending_cents"], 0);
    assert_eq!(ledger["adjustments"].as_array().unwrap().len(), 0);
    let ann_row = event_credit_row(&ledger, ann);
    assert_eq!(ann_row["accrued_cents"], 0);
    assert_eq!(ann_row["pending_cents"], 0);
    assert_eq!(ann_row["cancelled_cents"], 500);
    assert_eq!(ann_row["balance_cents"], 0);
    let detail = server.get(&format!("/api/event-credit/players/{ann}"));
    assert_eq!(detail["cancelled_cents"], 500);
    assert_eq!(detail["accruals"][0]["tournament_status"], "cancelled");
    assert_eq!(detail["accruals"][0]["vested"], false);

    // Credit from a cancelled (never-played) event stays
    // unredeemable, and deleting the cancelled tournament is
    // not blocked by event credit.
    let (status, v) = server.json(
        "POST",
        "/api/event-credit/adjustments",
        Some(json!({"player_id": ann, "kind": "redeem", "amount_cents": -500})),
    );
    assert_eq!(status, 409, "redeem after cancel: {v}");
    let (status, v) = server.json("DELETE", &format!("/api/tournaments/{tid}"), None);
    assert_eq!(status, 200, "delete cancelled tournament: {v}");
    let ledger = server.get("/api/event-credit");
    assert_eq!(ledger["players"].as_array().unwrap().len(), 0);
}

#[test]
fn event_credit_delete_guard_after_redemption() {
    // Regression: accrue 500, finish (vest), redeem 500, then
    // deleting the tournament must not strand a -500 balance.
    let server = Server::start(None);
    let players = server.add_players(&["Ann", "Ben"]);
    let (ann, ben) = (players[0], players[1]);
    let tid = start_event_credit(&server, &players);
    finish_tournament(&server, tid, ann, &[ben]);
    let redeemed = server.post(
        "/api/event-credit/adjustments",
        json!({"player_id": ann, "kind": "redeem", "amount_cents": -500,
               "note": "Main Event entry"}),
    );
    assert_eq!(redeemed["balance_cents"], 0);

    let (status, v) = server.json("DELETE", &format!("/api/tournaments/{tid}"), None);
    assert_eq!(status, 409, "delete after redemption refused: {v}");
    let error = v["error"].as_str().unwrap();
    assert!(error.contains("Ann"), "names the blocker: {error}");
    assert!(
        error.contains("correcting positive"),
        "names the remedy: {error}"
    );
    // Everything is intact: tournament, accruals and balances.
    assert_eq!(server.state(tid)["status"], "finished");
    let ledger = server.get("/api/event-credit");
    assert_eq!(event_credit_row(&ledger, ann)["accrued_cents"], 500);
    assert_eq!(event_credit_row(&ledger, ann)["balance_cents"], 0);
    assert_eq!(event_credit_row(&ledger, ben)["balance_cents"], 500);

    // A correcting positive adjustment unblocks the deletion;
    // Ben's unredeemed accrual is erased with the entries and
    // no balance goes negative.
    server.post(
        "/api/event-credit/adjustments",
        json!({"player_id": ann, "kind": "adjustment", "amount_cents": 500,
               "note": "correction before deleting tournament"}),
    );
    let (status, v) = server.json("DELETE", &format!("/api/tournaments/{tid}"), None);
    assert_eq!(status, 200, "delete after correction: {v}");
    let ledger = server.get("/api/event-credit");
    assert_eq!(ledger["total_balance_cents"], 0);
    for player_id in [ann, ben] {
        let detail = server.get(&format!("/api/event-credit/players/{player_id}"));
        assert_eq!(detail["balance_cents"], 0, "player {player_id}: {detail}");
        assert_eq!(detail["accrued_cents"], 0);
    }
}

#[test]
fn event_credit_delete_guard_partial_redemption_then_cure() {
    let server = Server::start(None);
    let players = server.add_players(&["Ann", "Ben"]);
    let (ann, ben) = (players[0], players[1]);
    let tid = start_event_credit(&server, &players);
    finish_tournament(&server, tid, ann, &[ben]);

    // Partial redemption: balance 300 < 500 vested here, so
    // deletion would still take Ann below zero.
    server.post(
        "/api/event-credit/adjustments",
        json!({"player_id": ann, "kind": "redeem", "amount_cents": -200}),
    );
    let (status, v) = server.json("DELETE", &format!("/api/tournaments/{tid}"), None);
    assert_eq!(status, 409, "partial redemption still blocks: {v}");
    assert_eq!(server.state(tid)["status"], "finished");

    // Curing exactly the redeemed amount unblocks it.
    server.post(
        "/api/event-credit/adjustments",
        json!({"player_id": ann, "kind": "adjustment", "amount_cents": 200,
               "note": "correction before deleting tournament"}),
    );
    let (status, v) = server.json("DELETE", &format!("/api/tournaments/{tid}"), None);
    assert_eq!(status, 200, "delete after cure: {v}");
    let detail = server.get(&format!("/api/event-credit/players/{ann}"));
    assert_eq!(detail["balance_cents"], 0);
}

#[test]
fn event_credit_delete_guard_multi_player_atomicity() {
    let server = Server::start(None);
    let players = server.add_players(&["Ann", "Ben", "Cat"]);
    let (ann, ben, cat) = (players[0], players[1], players[2]);
    let tid = start_event_credit(&server, &players);
    finish_tournament(&server, tid, ann, &[ben, cat]);
    for player_id in [ann, ben] {
        server.post(
            "/api/event-credit/adjustments",
            json!({"player_id": player_id, "kind": "redeem", "amount_cents": -500}),
        );
    }

    // Both Ann and Ben block; the refusal names the first
    // alphabetically and counts the other, and nothing is deleted.
    let (status, v) = server.json("DELETE", &format!("/api/tournaments/{tid}"), None);
    assert_eq!(status, 409, "multi-player delete refused: {v}");
    let error = v["error"].as_str().unwrap();
    assert!(error.contains("Ann"), "first blocker named: {error}");
    assert!(error.contains("1 other player"), "others counted: {error}");
    assert_eq!(server.state(tid)["status"], "finished");
    let ledger = server.get("/api/event-credit");
    assert_eq!(ledger["total_balance_cents"], 500, "only Cat unredeemed");
    for player_id in [ann, ben, cat] {
        assert_eq!(event_credit_row(&ledger, player_id)["accrued_cents"], 500);
    }

    // Curing only Ann leaves Ben blocking; still nothing deleted.
    server.post(
        "/api/event-credit/adjustments",
        json!({"player_id": ann, "kind": "adjustment", "amount_cents": 500}),
    );
    let (status, v) = server.json("DELETE", &format!("/api/tournaments/{tid}"), None);
    assert_eq!(status, 409, "Ben still blocks: {v}");
    assert!(v["error"].as_str().unwrap().contains("Ben"), "{v}");
    assert_eq!(server.state(tid)["status"], "finished");

    // Curing Ben too allows the deletion; Cat's unredeemed
    // accrual is erased and no balance goes negative.
    server.post(
        "/api/event-credit/adjustments",
        json!({"player_id": ben, "kind": "adjustment", "amount_cents": 500}),
    );
    let (status, v) = server.json("DELETE", &format!("/api/tournaments/{tid}"), None);
    assert_eq!(status, 200, "delete after curing both: {v}");
    let ledger = server.get("/api/event-credit");
    assert_eq!(ledger["total_balance_cents"], 0);
}

#[test]
fn event_credit_unredeemed_and_pending_deletes_allowed() {
    let server = Server::start(None);
    let players = server.add_players(&["Ann", "Ben"]);
    let (ann, ben) = (players[0], players[1]);

    // Finished but unredeemed: deletion erases the vested
    // accrual and is allowed.
    let tid = start_event_credit(&server, &players);
    finish_tournament(&server, tid, ann, &[ben]);
    let (status, v) = server.json("DELETE", &format!("/api/tournaments/{tid}"), None);
    assert_eq!(status, 200, "delete unredeemed finished: {v}");
    let ledger = server.get("/api/event-credit");
    assert_eq!(ledger["players"].as_array().unwrap().len(), 0);
    assert_eq!(ledger["total_balance_cents"], 0);

    // Scheduled with pending accruals: deletion is allowed and
    // erases the pending credit.
    let created = server.post(
        "/api/tournaments",
        json!({"profile_id": server.profile_id("NLHE $100 Event Credit"),
               "name": "Pending delete test"}),
    );
    let tid = created["tournament"]["id"].as_i64().unwrap();
    for player_id in &players {
        server.post(
            &format!("/api/tournaments/{tid}/register"),
            json!({"player_id": player_id}),
        );
    }
    let ledger = server.get("/api/event-credit");
    assert_eq!(ledger["total_pending_cents"], 1_000);
    let (status, v) = server.json("DELETE", &format!("/api/tournaments/{tid}"), None);
    assert_eq!(status, 200, "delete scheduled with pending credit: {v}");
    let ledger = server.get("/api/event-credit");
    assert_eq!(ledger["total_pending_cents"], 0);
    assert_eq!(ledger["players"].as_array().unwrap().len(), 0);
}
#[test]
fn seat_lookup_page_api_and_qr() {
    let server = Server::start(None);
    let ann = server.post(
        "/api/players",
        json!({"name": "Ann Example", "nickname": "Ace"}),
    )["player"]["id"]
        .as_i64()
        .unwrap();
    let others = server.add_players(&["Ben", "Cat", "Dan", "Eli"]);
    let (ben, cat, dan, eli) = (others[0], others[1], others[2], others[3]);
    let created = server.post(
        "/api/tournaments",
        json!({"profile_id": server.profile_id("NLHE $100 Re-Entry"),
               "name": "Seat test",
               "options": {"seats_per_table": 2}}),
    );
    let tid = created["tournament"]["id"].as_i64().unwrap();
    for player_id in [ann, ben, cat, dan] {
        server.post(
            &format!("/api/tournaments/{tid}/register"),
            json!({"player_id": player_id}),
        );
    }
    // Eli only checked in (no buy-in): entered players only, so the
    // lookup must not list him.
    server.post(
        &format!("/api/tournaments/{tid}/desk"),
        json!({"action": "checkin", "player_id": eli}),
    );
    server.post(
        &format!("/api/tournaments/{tid}/desk"),
        json!({"action": "draw", "size": 2}),
    );

    // The public page and its QR target render without a PIN.
    let (status, _, body) = server.raw("GET", &format!("/seat/{tid}"), None, "text/html");
    assert_eq!(status, 200);
    let page = String::from_utf8(body).unwrap();
    assert!(page.contains("Find your seat"), "seat page renders");
    let (status, headers, body) = server.raw(
        "GET",
        &format!("/api/qr.svg?path=%2Fseat%2F{tid}"),
        None,
        "image/svg+xml",
    );
    assert_eq!(status, 200);
    assert!(
        headers
            .get("content-type")
            .is_some_and(|v| v.contains("svg")),
        "QR is SVG: {headers:?}"
    );
    assert!(String::from_utf8_lossy(&body).contains("<svg"));

    let view = server.get(&format!("/api/tournaments/{tid}/seats"));
    assert_eq!(view["tournament"]["name"], "Seat test");
    assert_eq!(view["tournament"]["seats_per_table"], 2);
    let rows = view["players"].as_array().unwrap();
    assert_eq!(rows.len(), 4, "checked-in Eli is not entered: {view}");
    assert!(rows.iter().all(|r| r["name"] != "Eli"));
    let ann_row = rows.iter().find(|r| r["name"] == "Ann Example").unwrap();
    assert_eq!(ann_row["nickname"], "Ace", "nickname searchable");
    // Every entered player holds a unique table/seat pair.
    let mut pairs = std::collections::HashSet::new();
    for row in rows {
        assert_eq!(row["alive"], true);
        let table = row["table"].as_i64().expect("table assigned");
        let seat = row["seat"].as_i64().expect("seat assigned");
        assert!((1..=2).contains(&table) && (1..=2).contains(&seat), "{row}");
        assert!(pairs.insert((table, seat)), "duplicate seat {row}");
        // No private fields ride along.
        assert!(row.get("email").is_none() && row.get("payment_handle").is_none());
    }

    // A busted player shows as out with a finish, no table/seat.
    server.clock(tid, json!({"action": "start"}));
    server.bust(tid, dan, ann);
    let view = server.get(&format!("/api/tournaments/{tid}/seats"));
    let dan_row = view["players"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "Dan")
        .unwrap()
        .clone();
    assert_eq!(dan_row["alive"], false);
    assert_eq!(dan_row["table"], Value::Null);
    assert_eq!(dan_row["seat"], Value::Null);
    assert_eq!(dan_row["finish_position"], 4);

    // The clock-options toggle flips the QR display flag; the
    // lookup page itself stays public either way.
    let state = server.state(tid);
    assert_eq!(state["options"]["seat_qr_enabled"], true);
    server.post(
        &format!("/api/tournaments/{tid}/desk"),
        json!({"action": "appearance", "seat_qr_enabled": false}),
    );
    let state = server.state(tid);
    assert_eq!(state["options"]["seat_qr_enabled"], false);
    let (status, _, _) = server.raw("GET", &format!("/seat/{tid}"), None, "text/html");
    assert_eq!(status, 200, "toggle hides the QR, not the page");

    // Unknown tournament is a plain 404 with a reason.
    let (status, v) = server.json("GET", "/api/tournaments/999/seats", None);
    assert_eq!(status, 404);
    assert!(v["error"].as_str().unwrap().contains("tournament"), "{v}");

    // Tournaments module off: page and API are module-guard 404s.
    let cash_only = Server::start_args(None, &["--no-tournaments"]);
    for path in ["/seat/1", "/api/tournaments/1/seats"] {
        let (status, v) = cash_only.json("GET", path, None);
        assert_eq!(status, 404, "GET {path} with tournaments disabled");
        assert_eq!(v["error"], "not found", "module guard 404: {v}");
    }
}

/// Remove a key everywhere in an export, simulating a file written
/// before that field existed.
fn strip_key(value: &mut Value, key: &str) {
    match value {
        Value::Object(map) => {
            map.remove(key);
            for child in map.values_mut() {
                strip_key(child, key);
            }
        }
        Value::Array(items) => {
            for child in items {
                strip_key(child, key);
            }
        }
        _ => {}
    }
}

#[test]
fn old_export_without_house_fee_imports_as_zero_and_new_fee_travels() {
    let server = Server::start(None);
    let players = server.add_players(&["Ann", "Ben"]);
    let (ann, ben) = (players[0], players[1]);

    // A finished no-house-fee tournament, exported then stripped of
    // every house_fee_cents / seat_qr_enabled key: exactly the shape
    // an older release wrote.
    let tid = server.start_tournament("NLHE $100 Re-Entry", &players, None);
    server.bust(tid, ben, ann);
    server.post(&format!("/api/tournaments/{tid}/finalize"), json!({}));
    let mut old_archive = server.get("/api/data/export?scope=all");
    strip_key(&mut old_archive, "house_fee_cents");
    strip_key(&mut old_archive, "seat_qr_enabled");

    let dest = Server::start(None);
    let (status, report) = dest.json("POST", "/api/data/import?apply=true", Some(old_archive));
    assert_eq!(status, 200, "old export imports: {report}");
    let tournaments = dest.get("/api/tournaments");
    let imported = tournaments["tournaments"].as_array().unwrap();
    assert_eq!(imported.len(), 1);
    assert_eq!(imported[0]["house_fee_cents"], 0, "defaults to no fee");
    let imported_tid = imported[0]["id"].as_i64().unwrap();
    let state = dest.state(imported_tid);
    assert_eq!(state["status"], "finished");
    assert_eq!(cents(&state["house_fee_pool_cents"]), 0);
    // $95 prize slice x2, unchanged by the missing field.
    assert_eq!(cents(&state["prize_pool_cents"]), 19_000);
    assert_eq!(
        state["options"]["seat_qr_enabled"], true,
        "missing toggle defaults on"
    );
    let profiles = dest.get("/api/profiles");
    assert!(
        profiles["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["house_fee_cents"] == 0),
        "old profiles default to no house fee"
    );

    // A finished house-fee tournament in a new export carries the
    // fee through import and reconciles (payouts = collected minus
    // promo and house slices).
    let created = server.post(
        "/api/tournaments",
        json!({"profile_id": server.profile_id("NLHE $100 Re-Entry"),
               "name": "House fee archive", "promo_cents": 500,
               "bounty_cents": 0, "house_fee_cents": 1000}),
    );
    let house_tid = created["tournament"]["id"].as_i64().unwrap();
    for player_id in &players {
        server.post(
            &format!("/api/tournaments/{house_tid}/register"),
            json!({"player_id": player_id}),
        );
    }
    server.clock(house_tid, json!({"action": "start"}));
    server.bust(house_tid, ben, ann);
    server.post(&format!("/api/tournaments/{house_tid}/finalize"), json!({}));
    let archive = server.get("/api/data/export?scope=all");
    let dest2 = Server::start(None);
    let (status, report) = dest2.json("POST", "/api/data/import?apply=true", Some(archive));
    assert_eq!(status, 200, "house-fee export imports: {report}");
    let tournaments = dest2.get("/api/tournaments");
    let house = tournaments["tournaments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "House fee archive")
        .expect("house-fee tournament imported")
        .clone();
    assert_eq!(house["house_fee_cents"], 1000);
    let state = dest2.state(house["id"].as_i64().unwrap());
    assert_eq!(cents(&state["house_fee_pool_cents"]), 2_000);
    assert_eq!(cents(&state["prize_pool_cents"]), 17_000);
}

const TABLE: &str = "/api/cash/sessions/1";
const ARCHIVE: &str = "/api/data/export?scope=all";
const APPLY: &str = "/api/data/import?apply=true";
const PREVIEW: &str = "/api/data/import?apply=false";

fn friday() -> Server {
    let s = Server::start_credit(None);
    s.add_players(&["A", "B"]);
    s.post("/api/cash/sessions", json!({"name":"Friday","seats":8}));
    s
}

fn buy_in(s: &Server, player: i64, chair: i64) {
    s.post(
        &format!("{TABLE}/seats"),
        json!({"player_id":player,"seat_no":chair}),
    );
    s.post(
        &format!("{TABLE}/entries"),
        json!({"player_id":player,"kind":"buyin","amount_cents":10000}),
    );
}

#[test]
fn cash_rename_and_shrink_preserve_identity_and_seat_history() {
    let s = friday();
    buy_in(&s, 1, 8);
    let before = s.get(ARCHIVE);
    assert_eq!(s.json("DELETE", &format!("{TABLE}/seats/1"), None).0, 200);
    assert_eq!(
        s.json("PATCH", TABLE, Some(json!({"name":"Renamed","seats":2})))
            .0,
        200
    );
    let report = s.post(APPLY, before.clone());
    assert_eq!(report["cash_sessions"]["added"], 0);
    let after = s.get(ARCHIVE);
    assert_eq!(after["cash"]["entries"].as_array().unwrap().len(), 1);
    assert_eq!(after["cash"]["seats"][0]["seat_no"], 8);
    let dest = Server::start_credit(None);
    dest.post(APPLY, after);
    dest.post(PREVIEW, dest.get(ARCHIVE));
    let mut legacy = before;
    legacy["cash"]["sessions"][0]
        .as_object_mut()
        .unwrap()
        .remove("portable_id");
    assert_eq!(s.json("POST", PREVIEW, Some(legacy)).0, 400);
}

#[test]
fn cash_import_rolls_back_money_for_an_occupied_chair() {
    let s = friday();
    let d = Server::start_credit(None);
    d.post(APPLY, s.get(ARCHIVE));
    buy_in(&s, 1, 1);
    buy_in(&d, 2, 1);
    for path in [PREVIEW, APPLY] {
        let (code, body) = d.json("POST", path, Some(s.get(ARCHIVE)));
        assert_eq!(code, 400);
        assert!(body["error"].as_str().unwrap().contains("10000"));
    }
    assert_eq!(d.get(TABLE)["totals"]["in_cents"], 10000);
    d.post(PREVIEW, d.get(ARCHIVE));
}

#[test]
fn cash_import_promotes_waitlist_and_only_closes_matching_tables() {
    let s = friday();
    s.post(
        &format!("{TABLE}/seats"),
        json!({"player_id":1,"waitlist":true}),
    );
    let mut base = s.get(ARCHIVE);
    let joined = base["cash"]["seats"][0]["joined_at"].as_i64().unwrap();
    base["cash"]["seats"][0]["joined_at"] = json!(joined - 1);
    let d = Server::start_credit(None);
    d.post(APPLY, base);
    s.post(&format!("{TABLE}/seats/1/admit"), json!({}));
    s.post(
        &format!("{TABLE}/entries"),
        json!({"player_id":1,"kind":"buyin","amount_cents":10000}),
    );
    d.post(APPLY, s.get(ARCHIVE));
    assert_eq!(d.get(TABLE)["seats_list"][0]["player_id"], 1);
    d.post(PREVIEW, d.get(ARCHIVE));
    let other = Server::start_credit(None);
    other.post(APPLY, s.get(ARCHIVE));
    buy_in(&other, 2, 2);
    s.post(
        &format!("{TABLE}/close"),
        json!({"confirm":true,"counted_chips_cents":10000}),
    );
    let closed = s.get(ARCHIVE);
    d.post(APPLY, closed.clone());
    assert_eq!(d.get(TABLE)["status"], "closed");
    for path in [PREVIEW, APPLY] {
        let r = other.post(path, closed.clone());
        assert!(r["notes"].to_string().contains("open"));
        assert_eq!(other.get(TABLE)["status"], "open");
        assert_eq!(other.get(TABLE)["seats_list"].as_array().unwrap().len(), 2);
        assert!(other.get(TABLE)["close_discrepancy_cents"].is_null());
    }
}

#[test]
fn credit_void_over_limit_requires_explicit_confirmation() {
    let s = friday();
    assert_eq!(
        s.json(
            "PUT",
            "/api/credit/settings",
            Some(json!({"default_credit_limit_cents":0,"credit_limit_mode":"block"}))
        )
        .0,
        200
    );
    let path = "/api/credit/players/1/transactions";
    for kind in ["deposit", "withdrawal"] {
        s.post(path, json!({"kind":kind,"amount_cents":10000}));
    }
    let url = format!("{path}/1/void");
    let (code, warning) = s.json("POST", &url, Some(json!({})));
    assert_eq!(code, 409);
    assert_eq!(warning["requires_confirmation"], true);
    assert!(warning["error"].to_string().contains("-10000"));
    assert_eq!(s.get("/api/credit/players/1")["balance_cents"], 0);
    assert_eq!(
        s.post(&url, json!({"confirm":true}))["balance_cents"],
        -10000
    );
}

#[test]
fn cash_payment_corrections_survive_stale_import_and_regeneration() {
    let s = friday();
    buy_in(&s, 1, 1);
    buy_in(&s, 2, 2);
    s.post(
        &format!("{TABLE}/entries"),
        json!({"player_id":1,"kind":"cashout","amount_cents":20000}),
    );
    let generate = format!("{TABLE}/settle/generate");
    s.post(&generate, json!({}));
    let transfer = format!("{TABLE}/settle/transfers/1");
    let mark = format!("{transfer}/paid");
    s.post(&mark, json!({"paid":true}));
    let paid = s.get(ARCHIVE);
    s.post(&mark, json!({"paid":false}));
    let d = Server::start_credit(None);
    d.post(APPLY, paid.clone());
    d.post(APPLY, s.get(ARCHIVE));
    s.post(APPLY, paid);
    let check = |server: &Server, paid: bool| {
        let view = server.get(&format!("{TABLE}/settle"));
        assert_eq!(view["transfers"][0]["paid_at"].is_number(), paid, "{view}");
        assert!(view["transfers"][0]["credit_recorded_at"].is_null());
    };
    check(&s, false);
    check(&d, false);
    let record = format!("{transfer}/record-credit");
    s.post(&record, json!({}));
    let recorded = s.get(ARCHIVE);
    let void = "/api/credit/players/1/transactions/2/void";
    let (code, body) = s.json("POST", void, Some(json!({})));
    assert_eq!(code, 409);
    assert_eq!(body["settlement"], true);
    assert_eq!(s.get("/api/credit/players/1")["balance_cents"], -10000);
    s.post(void, json!({"confirm":true,"keep_paid":false}));
    assert_eq!(s.json("POST", void, Some(json!({"confirm":true}))).0, 409);
    d.post(APPLY, recorded.clone());
    d.post(APPLY, s.get(ARCHIVE));
    s.post(APPLY, recorded);
    for server in [&s, &d] {
        for player in [1, 2] {
            assert_eq!(
                server.get(&format!("/api/credit/players/{player}"))["balance_cents"],
                0
            );
        }
        server.post(&generate, json!({"confirm":true}));
        check(server, false);
    }
    s.post(&record, json!({}));
    s.post(
        "/api/credit/players/2/transactions/5/void",
        json!({"confirm":true,"keep_paid":true}),
    );
    check(&s, true);
}

#[test]
fn gross_cash_payouts_track_partial_bounties_and_exclude_net_payments() {
    let s = Server::start_credit(None);
    let players = s.add_players(&["A", "B", "C"]);
    let id = s.start_tournament("NLHE $100 Bounty", &players, None);
    let path = format!("/api/tournaments/{id}/payouts");
    assert_eq!(s.json("GET", &path, None).0, 409);
    s.bust(id, 3, 1);
    s.bust(id, 2, 1);
    s.post(&format!("/api/tournaments/{id}/finalize"), json!({}));
    let initial = s.get(&path);
    let winner = &initial["players"][0];
    let due = cents(&winner["prize_cents"]) + cents(&winner["bounty_cents"]);
    assert_eq!(winner["due_cents"], due);
    let stale = s.get(ARCHIVE);
    let mark = |paid, amount, revision| json!({"player_id":1,"prize_paid":paid,"bounty_paid_cents":amount,"revision":revision});
    let change = |data| s.json("PUT", &path, Some(data));
    let (status, new) = change(mark(false, 2500, 0));
    assert_eq!(status, 200, "{new}");
    assert_eq!(new["players"][0]["due_cents"], due - 2500);
    assert_eq!(change(mark(false, 0, 0)).0, 409);
    assert_eq!(change(mark(false, 999999, 1)).0, 409);
    let fresh = s.get(ARCHIVE);
    s.post(APPLY, stale.clone());
    assert_eq!(s.get(&path), new);
    let d = Server::start_credit(None);
    d.post(APPLY, stale);
    d.post(APPLY, fresh);
    assert_eq!(d.get(&path), new);
    let generate = format!("/api/tournaments/{id}/settle/generate");
    assert_eq!(s.json("POST", &generate, Some(json!({}))).0, 409);
    let (_, paid) = change(mark(true, cents(&winner["bounty_cents"]), 1));
    assert_eq!(paid["players"][0]["due_cents"], 0);
    assert_eq!(s.get("/api/credit/players/1")["transactions"], json!([]));
    assert_eq!(change(mark(false, 0, 2)).0, 200);
    let transfer = s.post(&generate, json!({}))["transfers"][0]["id"].clone();
    s.post(
        &format!("/api/tournaments/{id}/settle/transfers/{transfer}/paid"),
        json!({"paid":true}),
    );
    assert_eq!(s.get(&path)["net_started"], true);
    assert_eq!(change(mark(true, 0, 3)).0, 409);
}

const STARTER: &str = "/api/data/bootstrap";
const LOAD: &str = "/api/data/bootstrap?apply=true";
const SPEC: &str = "/api/data/bootstrap/openapi.json";

#[test]
fn starter_openapi_examples_support_independent_loads_and_safe_retries() {
    let s = Server::start_credit(None);
    let spec = s.get(SPEC);
    assert_eq!(spec["openapi"], "3.0.3");
    let examples =
        &spec["paths"][STARTER]["post"]["requestBody"]["content"]["application/json"]["examples"];
    let mut setup = examples["setup"]["value"].clone();
    setup["seasons"] = json!([{"external_id":"s1","name":"Imported season","best_n_results":4}]);
    let preview = s.post(STARTER, setup.clone());
    assert_eq!(preview["applied"], false);
    assert_eq!(preview["records"]["profiles"]["added"], 1);
    assert_eq!(s.get("/api/players")["players"], json!([]));
    let mut template = json!({"version":1,"source":"legacy-club"});
    template["profiles"] = setup["profiles"].take();
    setup.as_object_mut().unwrap().remove("profiles");
    let profile = s.post(LOAD, template.clone())["records"]["profiles"]["ids"]["plo-01"].clone();
    let result = s.get(&format!("/api/profiles/{profile}"));
    assert_eq!(result["profile"]["levels"][2]["is_break"], true, "{result}");
    assert_eq!(result["profile"]["levels"][0]["duration_secs"], 1200);
    assert_eq!(s.post(LOAD, template)["records"]["profiles"]["matched"], 1);
    assert_eq!(
        s.post(LOAD, setup.clone())["records"]["seasons"]["added"],
        1
    );
    let history = examples["credit"]["value"].clone();
    assert_eq!(
        s.post(STARTER, history.clone())["credit_changes_cents"]["1"],
        -2500
    );
    assert_eq!(s.get("/api/credit/players/1")["balance_cents"], 0);
    assert_eq!(
        s.post(LOAD, history.clone())["records"]["credit"]["added"],
        1
    );
    assert_eq!(s.post(LOAD, history)["records"]["credit"]["matched"], 1);
    assert_eq!(s.get("/api/credit/players/1")["balance_cents"], -2500);
    assert_eq!(
        s.json("DELETE", &format!("/api/profiles/{profile}"), None)
            .0,
        200
    );
    let retry = json!({"version":1,"source":"legacy-club","profiles":examples["setup"]["value"]["profiles"]});
    assert_eq!(s.json("POST", LOAD, Some(retry)).0, 409);
    setup["players"][0]["name"] = json!("Different");
    assert_eq!(s.json("POST", LOAD, Some(setup)).0, 409);
}

#[test]
fn starter_rolls_back_invalid_or_conflicting_history() {
    let s = Server::start_credit(None);
    let data = json!({"source":"old","version":1,
        "players":[{"external_id":"abc","name":"Ann"}],
        "credit":[{"external_id":"t1","player_ref":"abc","kind":"borrow","created_at":1700000000,"amount_cents":-10000},
                  {"external_id":"t2","player_ref":"abc","kind":"repayment","created_at":1700000001,"amount_cents":6000}]});
    for (key, value) in [
        ("player_ref", json!("unknown")),
        ("amount_cents", json!(-6000)),
        ("external_id", json!("t1")),
        ("created_at", json!(500)),
        ("typo", json!("unknown")),
    ] {
        let mut invalid = data.clone();
        invalid["credit"][1][key] = value;
        let (code, msg) = s.json("POST", LOAD, Some(invalid));
        assert_eq!(code, 400, "{msg}");
        assert!(msg["error"].as_str().unwrap().contains("credit[1]"));
        assert_eq!(s.get("/api/players")["players"], json!([]));
    }
    s.post(LOAD, data.clone());
    assert_eq!(s.get("/api/credit/players/1")["balance_cents"], -4000);
    let mut opening = json!({"source":"old","version":1,"credit":[{"external_id":"t3","player_id":1,"amount_cents":2000,"kind":"opening_balance","created_at":1700000002}]});
    assert_eq!(s.json("POST", LOAD, Some(opening.clone())).0, 409);
    let ben = s.add_players(&["Ben"])[0];
    opening["credit"][0]["player_id"] = json!(ben);
    s.post(LOAD, opening);
    assert_eq!(
        s.get(&format!("/api/credit/players/{ben}"))["balance_cents"],
        2000
    );
    let no_credit = Server::start(None);
    assert_eq!(no_credit.json("POST", LOAD, Some(data)).0, 400);
    assert_eq!(no_credit.get("/api/players")["players"], json!([]));
}

#[test]
fn starter_ui_is_local_and_admin_only() {
    let locked = Server::start(Some("1234"));
    assert_eq!(
        locked.raw("GET", "/admin/bootstrap/", None, "text/html").0,
        303
    );
    assert_eq!(locked.raw("GET", SPEC, None, "application/json").0, 401);
    assert_eq!(
        locked.raw("POST", LOAD, Some(b"{}"), "application/json").0,
        401
    );
    let s = Server::start(None);
    for path in [
        "/admin/bootstrap/",
        "/admin/bootstrap/swagger-ui-bundle.js",
        "/admin/bootstrap/swagger-initializer.js",
    ] {
        let (status, _, content) = s.raw("GET", path, None, "*/*");
        assert_eq!(status, 200);
        if path.ends_with("initializer.js") {
            let js = String::from_utf8(content).unwrap();
            assert!(js.contains(SPEC) && !js.contains("petstore"));
        }
    }
}

#[test]
fn swagger_uses_admin_session_and_live_rest_examples() {
    let mut s = Server::start_credit(Some("4242"));
    let path = "/api/openapi.json";
    assert_eq!(s.raw("GET", path, None, "application/json").0, 401);
    for page in ["/admin/api/", "/admin/api/swagger-ui-bundle.js"] {
        assert_eq!(s.raw("GET", page, None, "text/html").0, 303);
    }
    let (status, headers, _) = s.raw(
        "POST",
        "/admin/login",
        Some(br#"{"pin":"4242"}"#),
        "application/json",
    );
    assert_eq!(status, 200);
    s.cookie = Some(headers["set-cookie"].split(';').next().unwrap().to_owned());
    let (status, _, js) = s.raw("GET", "/admin/api/swagger-initializer.js", None, "*/*");
    assert_eq!(status, 200);
    let js = String::from_utf8(js).unwrap();
    assert!(js.contains(path) && !js.contains("petstore"));
    let doc = s.get(path);
    assert_eq!(
        doc["components"]["securitySchemes"]["admin"]["name"],
        "admin_session"
    );
    assert_eq!(doc["security"], json!([{"admin":[]}]));
    assert_eq!(
        doc["paths"][STARTER]["post"]["requestBody"],
        s.get(SPEC)["paths"][STARTER]["post"]["requestBody"]
    );
    let example = |path: &str| {
        let schema =
            &doc["paths"][path]["post"]["requestBody"]["content"]["application/json"]["schema"];
        let pointer = schema["$ref"].as_str().unwrap().strip_prefix('#').unwrap();
        doc.pointer(pointer).unwrap()["example"].clone()
    };
    for path in [
        "/api/players",
        "/api/seasons",
        "/api/structure/plan",
        "/api/structure/generate",
        "/api/cash/sessions",
    ] {
        s.post(path, example(path));
    }
    let profile = s.post("/api/profiles", example("/api/profiles"));
    let mut event = example("/api/tournaments");
    event["profile_id"] = profile["profile"]["id"].clone();
    let id = s.post("/api/tournaments", event)["tournament"]["id"]
        .as_i64()
        .unwrap();
    for action in ["register", "desk"] {
        let state = s.post(
            &format!("/api/tournaments/{id}/{action}"),
            example(&format!("/api/tournaments/{{id}}/{action}")),
        );
        assert_eq!(state["players_remaining"], 1);
    }
    assert_eq!(s.state(id)["options"]["hide_finish"], true);
    let account = s.post(
        "/api/credit/players/1/transactions",
        example("/api/credit/players/{id}/transactions"),
    );
    assert_eq!(account["balance_cents"], -2500);
    s.post("/admin/logout", json!({}));
    assert_eq!(s.raw("GET", path, None, "application/json").0, 401);
}

#[test]
fn reactivate_preserves_profile_and_ledger() {
    let s = Server::start_credit(None);
    let player = s.post(
        "/api/players",
        json!({"name":"Ann","nickname":"Ace","email":"ann@example.com","notes":"Regular"}),
    )["player"]
        .clone();
    let id = &player["id"];
    let account = format!("/api/credit/players/{id}");
    s.post(
        &format!("{account}/transactions"),
        json!({"kind":"deposit","amount_cents":2000}),
    );
    let path = format!("/api/players/{id}");
    assert_eq!(s.json("DELETE", &path, None).0, 200);
    assert_eq!(s.get("/api/players")["players"], json!([]));
    assert_eq!(s.get("/api/players?all=1")["players"][0]["active"], false);
    for _ in 0..2 {
        assert_eq!(s.post(&format!("{path}/reactivate"), json!({}))["ok"], true);
    }
    assert_eq!(s.get("/api/players")["players"], json!([player]));
    assert_eq!(s.get(&account)["balance_cents"], 2000);
    assert_eq!(s.json("POST", "/api/players/999/reactivate", None).0, 404);
}

#[test]
fn dashboard_uses_inclusive_local_season_dates() {
    let s = Server::start(None);
    for (name, start, end) in [
        ("Year", "2026-01-01", "2026-12-31"),
        ("autumn", "2026-09-01", "2026-12-12"),
        ("Winter", "2026-12-01", "2026-12-22"),
        ("Future", "2027-02-01", ""),
    ] {
        s.post(
            "/api/seasons",
            json!({"name":name,"starts_on":start,"ends_on":end}),
        );
    }
    for (day, season) in [
        ("2026-12-01", "autumn"),
        ("2026-12-22", "Winter"),
        ("2026-12-23", "Year"),
        ("2027-02-02", "Future"),
    ] {
        let current = s.get(&format!("/api/dashboard?today={day}"))["season"].clone();
        assert_eq!(current["name"], season);
        assert_eq!(
            s.get(&format!("/api/seasons?today={day}"))["active_season_id"],
            current["id"]
        );
    }
    assert_eq!(
        s.get("/api/seasons?today=2027-01-01")["active_season_id"],
        json!(null)
    );
    assert!(s.get("/api/dashboard?today=2027-01-01")["season"].is_null());
    assert_eq!(
        s.json("GET", "/api/dashboard?today=2027-02-29", None).0,
        400
    );
}

#[test]
fn ledger_and_cash_retries_and_backdating() {
    let s = Server::start_credit(None);
    let players = s.add_players(&["Ann", "Ben"]);
    let path = format!("/api/credit/players/{}/transactions", players[0]);
    let deposit = json!({"operation_id":"deposit-1","kind":"deposit","amount_cents":10000,"created_at":1700000000});
    let first = s.post(&path, deposit.clone());
    let again = s.post(&path, deposit.clone());
    assert_eq!(first["transaction_id"], again["transaction_id"]);
    assert_eq!(again["balance_cents"], 10000);
    assert_eq!(
        s.json(
            "POST",
            &format!("/api/credit/players/{}/transactions", players[1]),
            Some(deposit)
        )
        .0,
        409
    );
    s.post(
        &path,
        json!({"kind":"withdrawal","amount_cents":10000,"created_at":1700200000}),
    );
    assert_eq!(
        s.json(
            "POST",
            &path,
            Some(json!({"kind":"borrow","amount_cents":1,"created_at":1700100000}))
        )
        .0,
        400
    );
    let import = format!("/api/credit/players/{}/import-statement", players[1]);
    for text in [
        "CURRENT BALANCE: $1.00 owed to Host\nPrior Balance -$ 1.00",
        "CURRENT BALANCE: $1.00 owed to Host\n2099-01-01 12:00 PM Borrowed -$ 1.00 -$ 1.00",
    ] {
        assert_eq!(
            s.json(
                "POST",
                &import,
                Some(json!({"text":text,"tz_offset_minutes":0}))
            )
            .0,
            400
        );
    }
    assert_eq!(
        s.get(&format!("/api/credit/players/{}", players[1]))["balance_cents"],
        0
    );
    let sid = s.post(
        "/api/cash/sessions",
        json!({"name":"Test","min_buyin_cents":5000}),
    )["id"]
        .clone();
    let cash = format!("/api/cash/sessions/{sid}");
    s.post(&format!("{cash}/seats"), json!({"player_id":players[0]}));
    let entries = format!("{cash}/entries");
    let mut buy =
        json!({"operation_id":"cash-1","kind":"buyin","player_id":players[0],"amount_cents":1000});
    assert_eq!(s.json("POST", &entries, Some(buy.clone())).0, 409);
    buy["confirm"] = json!(true);
    s.post(&entries, buy.clone());
    assert_eq!(
        s.post(&entries, buy.clone())["totals"]["money_on_table_cents"],
        1000
    );
    buy["amount_cents"] = json!(5000);
    assert_eq!(s.json("POST", &entries, Some(buy)).0, 409);
}

#[test]
fn promotion_funds_claims_payments_and_recovery() {
    let s = Server::start(None);
    let p = s.add_players(&["Ann", "Ben", "Cat"]);
    let api = "/api/promotions";
    let change =
        |rev: usize, c: Value| s.post(api, json!({"revision":rev,"change":c}))["book"].clone();
    let spec = s.get("/api/openapi.json");
    let create = spec["components"]["schemas"]["PromoRequest"]["example"]["change"].clone();
    change(0, create.clone());
    change(
        1,
        json!({"action":"contribute","fund":1,"cents":10000,"note":"Seed"}),
    );
    let duplicate =
        json!({"revision":1,"change":{"action":"contribute","fund":1,"cents":10000,"note":"Seed"}});
    assert_eq!(s.json("POST", api, Some(duplicate)).0, 409);
    for (i, cards) in ["AS KS QS JS TS", "AH KH QH JH TH"].iter().enumerate() {
        change(
            i + 2,
            json!({"action":"claim","fund":1,"player":p[i],"cards":cards,"table":1}),
        );
    }
    let board = "/api/promotions/board";
    assert_eq!(s.get(board)["funds"], json!([]));
    change(4, json!({"action":"publish","fund":1,"visible":true}));
    let public = s.get(board);
    assert_eq!(public["funds"][0]["cards"], "AS KS QS JS TS");
    assert!(!public.to_string().contains("Ann"));
    let award = json!({"action":"award","fund":1,"round":0,"cents":2500,"players":[p[0],p[1]],"note":"Tie"});
    let preview = s.post(
        "/api/promotions?preview=true",
        json!({"revision":5,"change":award}),
    );
    assert_eq!(preview["shares"][1]["cents"], 1250);
    let b = change(5, award);
    assert_eq!(s.get(board)["funds"][0]["awarded_cents"], 2500);
    assert_eq!(b["funds"][0]["available"], 7500);
    change(6, json!({"action":"pay","award":6,"player":p[0]}));
    let undo = json!({"action":"reverse","event":6,"reason":"Correction"});
    assert_eq!(
        s.json("POST", api, Some(json!({"revision":7,"change":undo})))
            .0,
        400
    );
    change(
        7,
        json!({"action":"reverse","event":7,"reason":"Cash recovered"}),
    );
    let b = change(8, undo);
    assert_eq!(b["funds"][0]["available"], 10000);
    let mut bb = create;
    bb["rules"]["kind"] = json!("bad_beat");
    bb["rules"]["prize_cents"] = json!(0);
    change(9, bb);
    let tid = s.post(
        "/api/tournaments",
        json!({"profile_id":1,"promo_cents":500,"buyin_cents":10000}),
    )["tournament"]["id"]
        .clone();
    for id in &p {
        s.post(
            &format!("/api/tournaments/{tid}/register"),
            json!({"player_id":id}),
        );
    }
    let split = json!({"action":"allocate","tournament_id":tid,"entries":3,"slices":[{"fund":1,"cents":100},{"fund":10,"cents":400}]});
    let b = change(10, split.clone());
    assert_eq!(b["funds"][1]["available"], 1200);
    assert_eq!(
        s.json("POST", api, Some(json!({"revision":11,"change":split})))
            .0,
        400
    );
    let b = change(
        11,
        json!({"action":"award","fund":10,"round":0,"cents":1199,"players":p,"note":"Verified"}),
    );
    let shares = &b["funds"][1]["awards"][0]["shares"];
    assert_eq!(shares[0]["cents"], 599);
    assert_eq!(shares[1]["cents"], 299);
    assert_eq!(shares[2]["cents"], 301);
    let allocated = s.get("/api/promotions/export");
    change(12, json!({"action":"reverse","event":12,"reason":"test"}));
    change(13, json!({"action":"reverse","event":11,"reason":"test"}));
    let backup = s.get("/api/promotions/export");
    let dest = Server::start(None);
    dest.add_players(&["Ann", "Ben", "Cat"]);
    dest.post(
        "/api/tournaments",
        json!({"profile_id":1,"promo_cents":500,"buyin_cents":10000}),
    );
    for id in p {
        dest.post("/api/tournaments/1/register", json!({"player_id":id}));
    }
    let restore = "/api/promotions/restore";
    let mut matched = allocated.clone();
    matched["tournaments"]["1"]["created_at"] =
        dest.get("/api/tournaments")["tournaments"][0]["created_at"].clone();
    assert_eq!(dest.post(restore, matched.clone())["applied"], false);
    matched["tournaments"]["1"]["name"] = json!("A different event");
    assert_eq!(
        dest.json("POST", "/api/promotions/restore?apply=true", Some(matched))
            .0,
        400
    );
    assert_eq!(dest.get(api)["book"]["events"], json!([]));
    assert_eq!(
        dest.post("/api/promotions/restore", backup.clone())["applied"],
        false
    );
    dest.post("/api/promotions/restore?apply=true", backup);
    assert_eq!(dest.get(board)["funds"], json!([]));
    assert_eq!(dest.get(api)["book"]["funds"][0]["available"], 10000);
}

#[test]
fn promotion_draws_are_server_recorded_and_linked_to_awards() {
    let s = Server::start(None);
    let p = s.add_players(&["Ann", "Ben", "Cat"]);
    let api = "/api/promotions";
    let change =
        |rev: usize, c: Value| s.post(api, json!({"revision":rev,"change":c}))["book"].clone();
    change(
        0,
        json!({"action":"create","rules":{"name":"Hot seat","kind":"hot_seat","rules":"","prize_cents":0,"reserve_cents":0,"first_end":0,"interval_minutes":30,"split_ties":true,"minimum_rank":0,"loser_percent":50,"winner_percent":25}}),
    );
    change(
        1,
        json!({"action":"contribute","fund":1,"cents":10000,"note":"Seed"}),
    );
    // A mistyped preview flag must not silently commit.
    let mistyped =
        json!({"revision":2,"change":{"action":"contribute","fund":1,"cents":500,"note":"Oops"}});
    assert_eq!(
        s.json("POST", "/api/promotions?preview=yes", Some(mistyped))
            .0,
        400
    );
    assert_eq!(s.get(api)["book"]["events"].as_array().unwrap().len(), 2);
    // Draws cannot be previewed: an unrecorded draw is a silent redraw.
    let draw = json!({"action":"draw","fund":1,"entrants":[
        {"player":p[0],"tickets":3},{"player":p[1],"tickets":1},{"player":p[2],"tickets":2}]});
    assert_eq!(
        s.json(
            "POST",
            "/api/promotions?preview=true",
            Some(json!({"revision":2,"change":draw.clone()}))
        )
        .0,
        400
    );
    assert_eq!(s.get(api)["book"]["events"].as_array().unwrap().len(), 2);
    // The server picks and records the winner; a client-supplied winner
    // (here not even an entrant) is ignored.
    let mut rigged = draw.clone();
    rigged["winner"] = json!(999);
    let b = change(2, rigged);
    let recorded = &b["events"][2]["change"];
    assert_eq!(recorded["action"], "draw");
    assert_eq!(recorded["entrants"].as_array().unwrap().len(), 3);
    let winner = recorded["winner"].as_i64().unwrap();
    assert!(p.contains(&winner), "winner {winner} must be an entrant");
    // An award linked to the draw must pay the recorded winner, once.
    let loser = p.iter().copied().find(|id| *id != winner).unwrap();
    let wrong = json!({"revision":3,"change":{"action":"award","fund":1,"round":0,"cents":2500,"players":[loser],"note":"Draw #3","draw":3}});
    assert_eq!(s.json("POST", api, Some(wrong)).0, 400);
    let b = change(
        3,
        json!({"action":"award","fund":1,"round":0,"cents":2500,"players":[winner],"note":"Draw #3","draw":3}),
    );
    assert_eq!(b["funds"][0]["available"], 7500);
    let again = json!({"revision":4,"change":{"action":"award","fund":1,"round":0,"cents":100,"players":[winner],"note":"Draw #3 again","draw":3}});
    assert_eq!(s.json("POST", api, Some(again)).0, 400);
    // A draw and active allocation must coexist in the same v3 backup.
    s.post(
        "/api/tournaments",
        json!({"profile_id":1,"buyin_cents":10000,"promo_cents":500}),
    );
    s.post("/api/tournaments/1/register", json!({"player_id":p[0]}));
    change(
        4,
        json!({"action":"allocate","tournament_id":1,"entries":1,"slices":[{"fund":1,"cents":500}]}),
    );
    let backup = s.get("/api/promotions/export");
    assert_eq!(backup["version"], 3);
    let dest = Server::start(None);
    dest.post(
        "/api/data/import?apply=true",
        s.get("/api/data/export?scope=all"),
    );
    let mut mismatch = backup.clone();
    mismatch["tournaments"]["1"]["name"] = json!("Other");
    assert_eq!(
        dest.json("POST", "/api/promotions/restore?apply=true", Some(mismatch))
            .0,
        400
    );
    assert_eq!(
        dest.post("/api/promotions/restore", backup.clone())["applied"],
        false
    );
    dest.post("/api/promotions/restore?apply=true", backup);
    let restored = dest.get(api);
    assert_eq!(restored["book"]["events"][2]["change"]["winner"], winner);
    assert_eq!(restored["book"]["funds"][0]["available"], 8000);
    // A version 2 journal without draws still restores.
    let legacy = Server::start(None);
    legacy.add_players(&["Ann"]);
    let v2 = json!({"version":2,"players":{},"tournaments":{},"events":[
        {"at":1,"change":{"action":"create","rules":{"name":"Old","kind":"custom","rules":"","prize_cents":0,"reserve_cents":0,"first_end":0,"interval_minutes":30,"split_ties":true,"minimum_rank":0,"loser_percent":50,"winner_percent":25}}},
        {"at":2,"change":{"action":"contribute","fund":1,"cents":700,"note":"Seed"}}]});
    legacy.post("/api/promotions/restore?apply=true", v2);
    assert_eq!(legacy.get(api)["book"]["funds"][0]["available"], 700);
}

#[test]
fn cash_drawer_snapshot_guards_and_correction_history() {
    let s = Server::start(None);
    let p = s.add_players(&["Ann"])[0];
    let session = s.post("/api/cash/sessions", json!({"name":"Friday"}));
    let path = format!("/api/cash/sessions/{}", session["id"]);
    s.post(&format!("{path}/seats"), json!({"player_id":p}));
    let buy = s.post(
        &format!("{path}/entries"),
        json!({"player_id":p,"kind":"buyin","amount_cents":10000}),
    );
    let id = &buy["entries"][0]["id"];
    let drawer = "/api/cash/drawer";
    let mut req = json!({"label":"Friday","opening_cents":50000,"counted_cents":60000,"other_cents":0,"note":"","sessions":[session["id"]],"tournaments":[],"promotions":[]});
    let first = s.post(drawer, req.clone());
    assert_eq!(first["snapshot"]["difference_cents"], 0);
    req["review"] = first["review"].clone();
    let (status, changed) = s.json(
        "PATCH",
        &format!("{path}/entries/{id}"),
        Some(json!({"amount_cents":9900,"note":"recount"})),
    );
    assert_eq!(status, 200);
    assert_eq!(changed["corrections"][0]["before"], 10000);
    let revision = &changed["entries"][0]["revision"];
    let edit_path = format!("{path}/entries/{id}");
    let (status, updated) = s.json(
        "PATCH",
        &edit_path,
        Some(json!({"revision":revision,"chips":50})),
    );
    assert_eq!(status, 200);
    assert_ne!(updated["entries"][0]["revision"], *revision);
    assert_eq!(
        s.json(
            "PATCH",
            &edit_path,
            Some(json!({"revision":revision,"note":"outdated"}))
        )
        .0,
        409
    );
    assert_eq!(
        s.json(
            "POST",
            &format!("{edit_path}/void"),
            Some(json!({"revision":revision}))
        )
        .0,
        409
    );
    assert_eq!(s.get(&path)["entries"][0]["chips"], 50);
    assert_eq!(s.json("POST", drawer, Some(req.clone())).0, 409);
    req["review"] = Value::Null;
    let second = s.post(drawer, req.clone());
    assert_eq!(second["snapshot"]["difference_cents"], 100);
    req["review"] = second["review"].clone();
    s.post(drawer, req.clone());
    assert_eq!(s.json("POST", drawer, Some(req)).0, 409);
    assert_eq!(s.get(drawer)["history"].as_array().unwrap().len(), 1);
}

#[test]
fn night_schedule_keeps_guests_private_and_publishes_only_one_rotation() {
    let s = Server::start(None);
    let player = s.add_players(&["Ann"])[0];
    let t = s.post("/api/tournaments", json!({"profile_id":1}))["tournament"]["id"].clone();
    let body = json!({"id":null,"revision":0,"night":{"label":"Private","starts_at":1800000000_i64,
        "invitation":"private address","guests":[{"player_id":player,"response":"yes"}],
        "tournament_id":t,"published":true,"games":["PLO","Drawmaha"],"mode":"hands",
        "interval":2,"offset":0,"hands":0},"repeats":[1800604800_i64]});
    let mut invalid = body.clone();
    invalid["night"]["guests"][0]["player_id"] = json!(9999);
    assert_eq!(s.json("POST", "/api/nights", Some(invalid)).0, 400);
    let created = s.post("/api/nights", body.clone());
    assert_eq!(created["revision"], 1);
    let id = created["id"].clone();
    let display = format!("/api/nights/{id}/rotation");
    let public = s.get(&display);
    assert_eq!(
        public["rotation"],
        json!({"id":id,"current":"PLO","next":"Drawmaha","change_at":null})
    );
    assert!(!public.to_string().contains("private"));
    assert_eq!(s.json("POST", "/api/nights", Some(body)).0, 409);
    let list = s.get("/api/nights");
    assert_eq!(list["nights"].as_array().unwrap().len(), 2);
    let second = &list["nights"][0]["night"];
    assert_eq!(second["guests"][0]["response"], "invited");
    assert_eq!(second["published"], false);
    assert!(second["tournament_id"].is_null());
    let mut edit = list["nights"][1].clone();
    edit["night"]["hands"] = json!(2);
    assert_eq!(s.post("/api/nights", edit.clone())["revision"], 2);
    assert_eq!(s.json("POST", "/api/nights", Some(edit)).0, 409);
    let clock = format!("/api/tournaments/{t}/state");
    assert_eq!(s.get(&clock)["rotation"]["current"], "Drawmaha");
    assert_eq!(
        s.json("DELETE", &format!("/api/tournaments/{t}"), None).0,
        200
    );
    assert_eq!(s.json("GET", &display, None).0, 404);
    assert!(s.get("/api/nights")["nights"][1]["night"]["tournament_id"].is_null());
}

#[test]
fn rollovers_move_reserves_without_double_counting_drawer_cash() {
    let s = Server::start(None);
    let change = |rev: usize, c: Value| {
        s.post("/api/promotions", json!({"revision":rev,"change":c}))["book"].clone()
    };
    let mut create = s.get("/api/openapi.json")["components"]["schemas"]["PromoRequest"]["example"]
        ["change"]
        .clone();
    create["rules"]["reserve_cents"] = json!(500);
    change(0, create.clone());
    change(1, create);
    change(
        2,
        json!({"action":"contribute","fund":1,"cents":600,"note":"Opening"}),
    );
    let drawer = s.get("/api/cash/drawer")["promotions"].clone();
    let rollover = json!({"action":"rollover","fund":1,"destination":2,"cents":600});
    let moved = change(3, rollover.clone());
    assert_eq!(moved["funds"][0]["available"], 0);
    assert_eq!(moved["funds"][1]["available"], 600);
    assert_eq!(s.get("/api/cash/drawer")["promotions"], drawer);
    let undo = change(
        4,
        json!({"action":"reverse","event":4,"reason":"Wrong target"}),
    );
    assert_eq!(undo["funds"][0]["available"], 600);
    assert_eq!(undo["funds"][1]["available"], 0);
    change(5, rollover);
    let archived = change(6, json!({"action":"archive","fund":1}));
    assert_eq!(archived["funds"][0]["archived"], true);
}

#[test]
fn new_admin_routes_require_pin() {
    // Regression (Dec 23 audit): the promotions (#55), drawer
    // (#56) and game-night (#57) admin routes, plus player
    // reactivation (#54), shipped without PIN-auth tests. With a
    // PIN set every one must 401 unauthenticated — reads included,
    // since the book/night list/drawer history carry private
    // names, invitations and cash counts — and the unauthenticated
    // writes must not mutate anything.
    let mut s = Server::start(Some("4242"));
    let night = json!({"id":null,"revision":0,"night":{"label":"Friday","starts_at":1800000000_i64,
        "invitation":"private address","guests":[],"tournament_id":null,"published":false,
        "games":["PLO"],"mode":"manual","interval":1,"offset":0,"hands":0},"repeats":[]});
    let drawer = json!({"label":"Friday","opening_cents":50000,"counted_cents":50000,
        "other_cents":0,"note":"","sessions":[],"tournaments":[],"promotions":[]});
    let promo =
        json!({"revision":0,"change":{"action":"contribute","fund":1,"cents":10000,"note":"Seed"}});
    for (method, path, body) in [
        ("GET", "/api/promotions", None),
        ("POST", "/api/promotions", Some(promo.clone())),
        ("POST", "/api/promotions?preview=true", Some(promo)),
        ("GET", "/api/promotions/export", None),
        ("POST", "/api/promotions/restore", Some(json!({}))),
        (
            "POST",
            "/api/promotions/restore?apply=true",
            Some(json!({})),
        ),
        ("GET", "/api/nights", None),
        ("POST", "/api/nights", Some(night)),
        ("GET", "/api/cash/drawer", None),
        ("POST", "/api/cash/drawer", Some(drawer)),
        ("POST", "/api/players/1/reactivate", Some(json!({}))),
    ] {
        let (status, _) = s.json(method, path, body);
        assert_eq!(status, 401, "{method} {path} requires admin");
    }
    // The matching admin pages redirect to login like the rest.
    for path in ["/admin/promotions", "/admin/nights", "/admin/cash/drawer"] {
        let (status, headers, _) = s.raw("GET", path, None, "text/html");
        assert_eq!(status, 303, "GET {path} redirects to login");
        assert!(headers["location"].ends_with("/admin/login"), "{path}");
    }
    // Their public counterparts stay public: the opt-in board and
    // rotation display carry no private fields (an unpublished or
    // unknown rotation is a plain 404, never a 401).
    for path in ["/promotions", "/rotation/1"] {
        let (status, _, _) = s.raw("GET", path, None, "text/html");
        assert_eq!(status, 200, "GET {path} is public");
    }
    assert_eq!(s.get("/api/promotions/board")["funds"], json!([]));
    assert_eq!(s.json("GET", "/api/nights/1/rotation", None).0, 404);

    // After login the same reads work, and nothing the
    // unauthenticated writes attempted was recorded.
    let (status, headers, _) = s.raw(
        "POST",
        "/admin/login",
        Some(br#"{"pin":"4242"}"#),
        "application/json",
    );
    assert_eq!(status, 200);
    s.cookie = Some(headers["set-cookie"].split(';').next().unwrap().to_string());
    assert_eq!(s.get("/api/promotions")["book"]["events"], json!([]));
    assert_eq!(s.get("/api/nights")["nights"], json!([]));
    assert_eq!(s.get("/api/cash/drawer")["history"], json!([]));
}

#[test]
fn negative_amounts_rejected_on_promotion_and_drawer_routes() {
    // Regression (Dec 23 audit): no negative-amount tests for the
    // new money routes. Every promotion action that moves money
    // must reject a negative (or zero) amount without recording
    // an event, including via a crafted restore file.
    let s = Server::start(None);
    let ann = s.add_players(&["Ann"])[0];
    let api = "/api/promotions";
    let create = s.get("/api/openapi.json")["components"]["schemas"]["PromoRequest"]["example"]
        ["change"]
        .clone();
    let change = |rev: usize, c: Value| s.post(api, json!({"revision":rev,"change":c}));
    change(0, create.clone());
    change(1, create.clone());
    change(
        2,
        json!({"action":"contribute","fund":1,"cents":10000,"note":"Seed"}),
    );
    // A tournament whose promo slice a negative allocation could
    // otherwise hide inside (slices still sum to the promo amount).
    let tid = s.post(
        "/api/tournaments",
        json!({"profile_id":1,"promo_cents":500,"buyin_cents":10000}),
    )["tournament"]["id"]
        .clone();
    s.post(
        &format!("/api/tournaments/{tid}/register"),
        json!({"player_id":ann}),
    );
    let mut bad_prize = create.clone();
    bad_prize["rules"]["prize_cents"] = json!(-2500);
    let mut bad_reserve = create;
    bad_reserve["rules"]["reserve_cents"] = json!(-1);
    for bad in [
        json!({"action":"contribute","fund":1,"cents":-1,"note":"Seed"}),
        json!({"action":"contribute","fund":1,"cents":0,"note":"Seed"}),
        json!({"action":"award","fund":1,"round":0,"cents":-2500,"players":[ann],"note":"Tie"}),
        json!({"action":"rollover","fund":1,"destination":2,"cents":-10000}),
        json!({"action":"allocate","tournament_id":tid,"entries":1,
               "slices":[{"fund":1,"cents":-100},{"fund":2,"cents":600}]}),
        bad_prize,
        bad_reserve,
    ] {
        let (status, v) = s.json("POST", api, Some(json!({"revision":3,"change":bad})));
        assert_eq!(status, 400, "{v}");
        let book = &s.get(api)["book"];
        assert_eq!(
            book["events"].as_array().unwrap().len(),
            3,
            "no event recorded"
        );
        assert_eq!(book["funds"][0]["available"], 10000, "balance untouched");
    }
    // The same negative contribution smuggled through a restore
    // file is rejected on replay, and the destination stays empty.
    let mut backup = s.get("/api/promotions/export");
    backup["events"][2]["change"]["cents"] = json!(-10000);
    let dest = Server::start(None);
    let (status, v) = dest.json("POST", "/api/promotions/restore?apply=true", Some(backup));
    assert_eq!(status, 400, "{v}");
    assert_eq!(dest.get(api)["book"]["events"], json!([]));

    // Drawer: opening/counted are physical counts and cannot be
    // negative. `other_cents` is deliberately signed (cash taken
    // out), but a negative one still needs its reason.
    let drawer = "/api/cash/drawer";
    let count = |opening: i64, counted: i64, other: i64, note: &str| {
        s.json(
            "POST",
            drawer,
            Some(
                json!({"label":"Friday","opening_cents":opening,"counted_cents":counted,
                        "other_cents":other,"note":note,"sessions":[],"tournaments":[],
                        "promotions":[]}),
            ),
        )
    };
    assert_eq!(count(-1, 50000, 0, "").0, 400, "negative opening");
    assert_eq!(count(50000, -1, 0, "").0, 400, "negative counted");
    assert_eq!(count(50000, 49500, -500, "").0, 400, "other needs a reason");
    let (status, preview) = count(50000, 49500, -500, "Paid the cleaner");
    assert_eq!(status, 200, "{preview}");
    assert_eq!(preview["snapshot"]["expected_cents"], 49500);
    assert_eq!(preview["snapshot"]["difference_cents"], 0);
    assert_eq!(
        s.get(drawer)["history"],
        json!([]),
        "preview records nothing"
    );
}

#[test]
fn qr_svg_refuses_public_ip_host() {
    // The QR endpoint encodes the request's Host, so a public IP
    // literal must not turn it into a QR minter for arbitrary
    // addresses; LAN/loopback hosts (how screens actually reach
    // it) keep working.
    let s = Server::start(None);
    for (host, expected) in [
        ("8.8.8.8", 400),
        ("8.8.8.8:3000", 400),
        ("[2606:4700:4700::1111]:8443", 400),
        ("192.168.1.10:3000", 200),
        ("127.0.0.1:3000", 200),
        ("pokerclock.local:3000", 200),
    ] {
        let (status, _, _) = s.raw_headers(
            "GET",
            "/api/qr.svg?path=/tv",
            None,
            "image/svg+xml",
            &[("Host", host)],
        );
        assert_eq!(status, expected, "Host {host}");
    }
}

#[test]
fn settle_recap_normalizes_host_bank_with_absorb_flag() {
    // Regression: recap_text used unnormalized options when
    // mode=host_bank&absorb_residual=true was passed, printing
    // "absorbed by" instead of "stays with ... as bank".
    let s = Server::start(None);
    let players = s.add_players(&["Ann", "Ben"]);
    let (ann, ben) = (players[0], players[1]);
    let tid = s.post(
        "/api/tournaments",
        json!({
            "profile_id": s.profile_id("NLHE $100 Event Credit"),
            "name": "Recap test",
            "promo_cents": 500,
        }),
    )["tournament"]["id"]
        .as_i64()
        .unwrap();
    for p in [ann, ben] {
        s.post(
            &format!("/api/tournaments/{tid}/register"),
            json!({"player_id": p}),
        );
    }
    s.clock(tid, json!({"action": "start"}));
    s.bust(tid, ben, ann);
    s.post(&format!("/api/tournaments/{tid}/finalize"), json!({}));

    let (status, _, bytes) = s.raw(
        "GET",
        &format!("/api/tournaments/{tid}/settle.txt?mode=host_bank&host_player_id={ann}&absorb_residual=true"),
        None,
        "text/plain",
    );
    let body = String::from_utf8(bytes).unwrap();
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("Mode: host is the bank"), "{body}");
    assert!(body.contains("stays with Ann as bank"), "{body}");
    assert!(
        !body.contains("absorbed by Ann"),
        "host_bank must not print absorb wording: {body}"
    );
}
