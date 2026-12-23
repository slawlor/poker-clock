//! Private invitations and public, opt-in game rotation displays.
use super::*;
use serde::Serialize;
use std::collections::HashSet;

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Deserialize, Serialize, Clone)]
pub struct NightGuest {
    player_id: i64,
    response: String,
}
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Deserialize, Serialize, Clone)]
pub struct GameNight {
    label: String,
    starts_at: i64,
    invitation: String,
    guests: Vec<NightGuest>,
    tournament_id: Option<i64>,
    published: bool,
    games: Vec<String>,
    mode: String,
    interval: i64,
    offset: i64,
    hands: i64,
}
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Deserialize, Serialize)]
pub struct NightRequest {
    id: Option<i64>,
    revision: i64,
    night: GameNight,
    repeats: Vec<i64>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Serialize)]
pub struct Rotation {
    pub id: i64,
    pub current: String,
    pub next: String,
    pub change_at: Option<i64>,
}

impl GameNight {
    fn validate(
        &self,
        conn: &Connection,
        modules: crate::modules::Modules,
    ) -> Result<(), ApiError> {
        if self.label.trim().is_empty()
            || !limits::timestamp_ok(self.starts_at)
            || self.starts_at == 0
        {
            return Err(bad("A name and start time are required"));
        }
        check_len(&self.label, 100, "Name")?;
        check_len(&self.invitation, 1200, "Invitation")?;
        if self.games.is_empty()
            || self.games.len() > 32
            || self
                .games
                .iter()
                .any(|s| s.trim().is_empty() || s.chars().count() > 72)
        {
            return Err(bad("Use 1–32 games of up to 72 characters"));
        }
        if !matches!(
            self.mode.as_str(),
            "manual" | "level" | "hands" | "minutes" | "orbit"
        ) || !(1..=10000).contains(&self.interval)
            || !(0..=1000000).contains(&self.hands)
            || !(-1000000..=1000000).contains(&self.offset)
        {
            return Err(bad("Invalid game rotation or interval"));
        }
        if let Some(id) = self.tournament_id {
            if !modules.tournaments || db::get_tournament(conn, id).map_err(internal)?.is_none() {
                return Err(not_found("Tournament unavailable"));
            }
        } else if self.mode == "level" {
            return Err(bad("Level rotation requires a linked tournament"));
        }
        let mut set = HashSet::new();
        if self.guests.len() > 500 {
            return Err(bad("Maximum 500 invitations per night"));
        }
        for g in &self.guests {
            if !set.insert(g.player_id)
                || !matches!(g.response.as_str(), "invited" | "yes" | "maybe" | "no")
            {
                return Err(bad("Invalid or duplicate guest"));
            }
        }
        // Check the entire roster in one query, including when the host
        // advances a hand with a large guest list.
        if !set.is_empty() {
            let ids = serde_json::to_string(&set).map_err(|e| internal(e.into()))?;
            let found: i64 = conn.query_row(
                "SELECT COUNT(*) FROM players WHERE id IN (SELECT value FROM json_each(?1))",
                [ids],
                |r| r.get(0),
            )?;
            if found != set.len() as i64 {
                return Err(bad("Unknown guest"));
            }
        }
        Ok(())
    }
    fn rotation(&self, id: i64, level: i64, now: i64) -> Rotation {
        let step = match self.mode.as_str() {
            "level" => (level - 1).max(0) / self.interval,
            "minutes" => (now - self.starts_at).max(0) / (60 * self.interval),
            "hands" => self.hands / self.interval,
            _ => 0,
        };
        let index = (step + self.offset).rem_euclid(self.games.len() as i64) as usize;
        Rotation {
            id,
            current: self.games[index].clone(),
            next: self.games[(index + 1) % self.games.len()].clone(),
            change_at: (self.mode == "minutes")
                .then_some(self.starts_at + (step + 1) * self.interval * 60),
        }
    }
}

pub(crate) fn for_clock(
    conn: &Connection,
    tournament: i64,
    level: i64,
    now: i64,
) -> anyhow::Result<Option<Rotation>> {
    let mut stmt = conn
        .prepare_cached("SELECT id,plan FROM game_nights WHERE published=1 AND tournament_id=?1")?;
    let row: Option<(i64, String)> = stmt
        .query_row([tournament], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((id, raw)) = row else {
        return Ok(None);
    };
    Ok(Some(
        serde_json::from_str::<GameNight>(&raw)?.rotation(id, level, now),
    ))
}

pub async fn list(State(state): State<AppState>) -> ApiResult {
    let conn = state.lock_db();
    let mut stmt = conn.prepare("SELECT id,revision,plan FROM game_nights ORDER BY id DESC")?;
    let mut nights = Vec::new();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let night: GameNight =
            serde_json::from_str(&row.get::<_, String>(2)?).map_err(|e| internal(e.into()))?;
        if night.tournament_id.is_some() && !state.modules.tournaments {
            continue;
        }
        nights
            .push(json!({"id":row.get::<_,i64>(0)?,"revision":row.get::<_,i64>(1)?,"night":night,"repeats":[]}));
    }
    Ok(Json(json!({"nights":nights})))
}
pub async fn save(State(state): State<AppState>, Json(req): Json<NightRequest>) -> ApiResult {
    let mut conn = state.lock_db();
    let tx = conn.transaction()?;
    let n = req.night;
    n.validate(&tx, state.modules)?;
    if req.repeats.len() > 51
        || (!req.repeats.is_empty() && (req.id.is_some() || n.mode == "level"))
    {
        return Err(bad(
            "Repeat only new nights without level-based rotation, up to 52 dates",
        ));
    }
    let mut old = None;
    if let Some(id) = req.id {
        let row: Option<(Option<i64>, i64)> = tx
            .query_row(
                "SELECT tournament_id,revision FROM game_nights WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((previous, revision)) = row else {
            return Err(not_found("Unknown night"));
        };
        if previous.is_some() && !state.modules.tournaments {
            return Err(not_found("Tournaments disabled"));
        }
        old = previous;
        if revision != req.revision {
            return Err(conflict(
                "Night edited on another screen. Refresh before saving.",
            ));
        }
    }
    if let Some(t) = n.tournament_id {
        if n.published
            && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM game_nights
             WHERE published=1 AND tournament_id=?1 AND id!=?2)",
                params![t, req.id.unwrap_or(0)],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Err(conflict(
                "Another rotation is published for this tournament",
            ));
        }
    }
    let raw = serde_json::to_string(&n).map_err(|e| internal(e.into()))?;
    let id = if let Some(id) = req.id {
        tx.execute(
            "UPDATE game_nights SET revision=revision+1,plan=?1,tournament_id=?2,published=?3
             WHERE id=?4",
            params![raw, n.tournament_id, n.published, id],
        )?;
        id
    } else {
        tx.execute(
            "INSERT INTO game_nights(plan,tournament_id,published) VALUES(?1,?2,?3)",
            params![raw, n.tournament_id, n.published],
        )?;
        tx.last_insert_rowid()
    };
    let mut repeat = n.clone();
    repeat.tournament_id = None;
    repeat.published = false;
    repeat.hands = 0;
    repeat.offset = 0;
    for g in &mut repeat.guests {
        g.response = "invited".into();
    }
    for date in req.repeats {
        if !limits::timestamp_ok(date) || date <= repeat.starts_at {
            return Err(bad("Use increasing future occurrences"));
        }
        repeat.starts_at = date;
        tx.execute(
            "INSERT INTO game_nights(plan,published) VALUES(?1,0)",
            [serde_json::to_string(&repeat).map_err(|e| internal(e.into()))?],
        )?;
    }
    tx.commit()?;
    drop(conn);
    if let Some(t) = old {
        state.broadcast(t);
    }
    if let Some(t) = n.tournament_id.filter(|t| Some(*t) != old) {
        state.broadcast(t);
    }
    let revision = if req.id.is_some() {
        req.revision + 1
    } else {
        1
    };
    Ok(Json(json!({"id":id,"revision":revision})))
}

pub async fn display(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.lock_db();
    let raw: String = conn
        .query_row(
            "SELECT plan FROM game_nights WHERE id=?1 AND published=1",
            [id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| not_found("Rotation not published"))?;
    let plan: GameNight = serde_json::from_str(&raw).map_err(|e| internal(e.into()))?;
    if plan.tournament_id.is_some() && !state.modules.tournaments {
        return Err(not_found("Tournaments disabled"));
    }
    let level = if plan.mode == "level" {
        let tid = plan
            .tournament_id
            .ok_or_else(|| bad("Missing tournament"))?;
        let t = db::get_tournament(&conn, tid)
            .map_err(internal)?
            .ok_or_else(|| not_found("Tournament unavailable"))?;
        state::current_play_level(
            &db::tournament_levels(&conn, tid).map_err(internal)?,
            t.current_level,
        )
    } else {
        1
    };
    let now = db::now_secs();
    Ok(Json(
        json!({"rotation":plan.rotation(id,level,now),"now":now}),
    ))
}
