//! Partial, insert-only migration from a legacy system. Stable keys and their
//! payload digests commit alongside the records, including individual ledger
//! entries. A failed row rolls back the entire batch.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

const SECTIONS: [&str; 4] = ["players", "profiles", "seasons", "credit"];

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Mode {
    apply: bool,
}

pub async fn openapi() -> Json<Value> {
    Json(spec().clone())
}
pub(super) fn spec() -> &'static Value {
    static SPEC: OnceLock<Value> = OnceLock::new();
    SPEC.get_or_init(|| {
        serde_json::from_str(include_str!("bootstrap.openapi.json")).expect("embedded OpenAPI")
    })
}

// The schema supplies the allowlist, required fields and primitive types.
// Business rules (such as valid blinds) use the same checks as manual entry.
fn check_shape(row: &Value, schema: &Value) -> Result<(), ApiError> {
    let obj = row.as_object().ok_or_else(|| bad("Expected an object"))?;
    for field in schema["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !obj.contains_key(field) {
            return Err(bad(format!("Missing {field}")));
        }
    }
    for (key, value) in obj {
        let field = &schema["properties"][key];
        let ok = match field["type"].as_str() {
            Some("integer") => value.is_i64(),
            Some("number") => value.is_number(),
            Some("boolean") => value.is_boolean(),
            Some("string") => value.is_string(),
            Some("object") => value.is_object(),
            Some("array") => value.is_array(),
            _ => return Err(bad(format!("Unknown field {key}"))),
        };
        if !ok {
            return Err(bad(format!("Invalid type for {key}")));
        }
        if let Some(n) = value.as_i64() {
            if n < field["minimum"].as_i64().unwrap_or(i64::MIN)
                || n > field["maximum"].as_i64().unwrap_or(i64::MAX)
            {
                return Err(bad(format!("{key} is out of range")));
            }
        }
        if let Some(options) = field["enum"].as_array() {
            if !options.contains(value) {
                return Err(bad(format!("Invalid value for {key}")));
            }
        }
    }
    Ok(())
}

fn key(row: &Value, field: &str) -> Result<String, ApiError> {
    let value = row[field].as_str().unwrap_or_default();
    if value.is_empty()
        || value.trim() != value
        || value.chars().any(char::is_control)
        || value.chars().count() > 128
    {
        return Err(bad(format!(
            "{field} must be 1–128 characters without surrounding whitespace"
        )));
    }
    Ok(value.to_owned())
}

pub async fn import(
    State(state): State<AppState>,
    Query(mode): Query<Mode>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> ApiResult {
    if !headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| {
            s.split(';')
                .next()
                .is_some_and(|t| t.trim().eq_ignore_ascii_case("application/json"))
        })
    {
        return Err(bad("Use application/json"));
    }
    let modules = state.modules;
    let report = transfer::run_import(&state, mode.apply, move || {
        let data: Value = serde_json::from_slice(&body)
            .map_err(|e| bad(format!("Invalid bootstrap JSON: {e}")))?;
        let schemas = &spec()["components"]["schemas"];
        check_shape(&data, &schemas["Batch"])?;
        if data["version"] != 1 {
            return Err(bad("Expected bootstrap version 1"));
        }
        let source = key(&data, "source")?;
        let mut count = 0;
        for (section, enabled, max) in [
            ("players", true, limits::MAX_IMPORT_PLAYERS),
            ("profiles", modules.tournaments, limits::MAX_IMPORT_PROFILES),
            (
                "seasons",
                modules.seasons_effective(),
                limits::MAX_IMPORT_SEASONS,
            ),
            ("credit", modules.credit, limits::MAX_CREDIT_IMPORT_ROWS),
        ] {
            let n = data[section].as_array().map_or(0, Vec::len);
            if n > 0 && !enabled {
                return Err(bad(format!(
                    "Enable the module for {section} before importing these rows"
                )));
            }
            if n > max {
                return Err(bad(format!("Too many {section} records")));
            }
            count += n;
        }
        if count == 0 {
            return Err(bad(
                "Include at least one player, profile, season or credit record",
            ));
        }
        Ok(move |conn: &Connection, cancelled: &AtomicBool| {
            load(conn, &source, data, mode.apply, cancelled)
        })
    })
    .await?;
    if mode.apply {
        state.broadcast_watched();
    }
    Ok(Json(report))
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(serde::Serialize)]
pub(crate) struct StarterReport {
    pub source: String,
    pub applied: bool,
    pub records: BTreeMap<String, StarterCounts>,
    pub credit_changes_cents: BTreeMap<i64, i64>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(serde::Serialize)]
pub(crate) struct StarterCounts {
    pub added: usize,
    pub matched: usize,
    pub ids: BTreeMap<String, i64>,
}

fn load(
    conn: &Connection,
    source: &str,
    data: Value,
    apply: bool,
    cancelled: &AtomicBool,
) -> Result<Value, ApiError> {
    let tx = conn.unchecked_transaction()?;
    let mut records = BTreeMap::new();
    let mut changes = BTreeMap::new();
    let mut credited = HashMap::new();
    for section in SECTIONS {
        let Some(rows) = data[section].as_array() else {
            continue;
        };
        // One lookup per existing name instead of a roster scan per row.
        let mut names = HashSet::new();
        if section != "credit" && !rows.is_empty() {
            // section comes from SECTIONS, never from user input.
            let mut stmt = tx.prepare(&format!("SELECT name FROM {section}"))?;
            for name in stmt.query_map([], |r| r.get::<_, String>(0))? {
                names.insert(name?.trim().to_lowercase());
            }
        }
        let mut seen = HashSet::new();
        let mut added = 0;
        let mut matched = 0;
        let mut ids = BTreeMap::new();
        for (index, row) in rows.iter().enumerate() {
            if cancelled.load(Ordering::Relaxed) {
                return Err(conflict("Cancelled bootstrap"));
            }
            let context = |e: ApiError| ApiError(e.0, format!("{section}[{index}]: {}", e.1));
            let external = key(row, "external_id").map_err(context)?;
            if !seen.insert(external.clone()) {
                return Err(context(bad("Repeated external_id in this section")));
            }
            let digest = Sha256::digest(serde_json::to_vec(row).map_err(|e| internal(e.into()))?);
            let previous:Option<(i64,Vec<u8>)>=tx.query_row(
                "SELECT local_id,digest FROM bootstrap_keys WHERE source=?1 AND section=?2 AND external_id=?3",
                params![source,section,external],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            if let Some((id, stored)) = previous {
                if stored != digest.as_slice() {
                    return Err(context(conflict(format!("Source key {external} already imported with different content. Review it in Admin."))));
                }
                let lookup = match section {
                    "players" => "SELECT 1 FROM players WHERE id=?1",
                    "profiles" => "SELECT 1 FROM profiles WHERE id=?1",
                    "seasons" => "SELECT 1 FROM seasons WHERE id=?1",
                    "credit" => "SELECT 1 FROM credit_transactions WHERE id=?1",
                    _ => unreachable!(),
                };
                if !tx.prepare_cached(lookup)?.exists([id])? {
                    return Err(context(conflict(format!("Previously imported record {external} was deleted. Review the source key before retrying."))));
                }
                matched += 1;
                ids.insert(external, id);
                continue;
            }
            let schemas = &spec()["components"]["schemas"];
            check_shape(row, &schemas[section]).map_err(context)?;
            let id = match section {
                "credit" => {
                    let (id, player, amount) =
                        ledger_entry(&tx, source, row, &mut credited).map_err(context)?;
                    let total = changes.entry(player).or_insert(0i64);
                    *total = total.saturating_add(amount);
                    id
                }
                _ => named_record(&tx, section, row, schemas, &mut names).map_err(context)?,
            };
            tx.execute(
                "INSERT INTO bootstrap_keys(source,section,external_id,local_id,digest)
                VALUES (?1,?2,?3,?4,?5)",
                params![source, section, external, id, digest.as_slice()],
            )?;
            ids.insert(external, id);
            added += 1;
        }
        records.insert(
            section.to_owned(),
            StarterCounts {
                added,
                matched,
                ids,
            },
        );
    }
    if cancelled.load(Ordering::Relaxed) {
        return Err(conflict("Cancelled bootstrap"));
    }
    if apply {
        tx.commit()?;
    } else {
        tx.rollback()?;
    }
    Ok(json!(StarterReport {
        source: source.to_owned(),
        applied: apply,
        records,
        credit_changes_cents: changes
    }))
}

fn named_record(
    tx: &Connection,
    section: &str,
    row: &Value,
    schemas: &Value,
    names: &mut HashSet<String>,
) -> Result<i64, ApiError> {
    let name = row["name"].as_str().unwrap_or_default().trim();
    if !names.insert(name.to_lowercase()) {
        return Err(conflict(format!("Name already exists: {name}. Choose a distinct name or reference an existing player by player_id in credit.")));
    }
    match section {
        "players" => insert_player(tx, row),
        "seasons" => write_season(tx, None, row),
        "profiles" => {
            for (i, level) in row["levels"].as_array().into_iter().flatten().enumerate() {
                check_shape(level, &schemas["Level"])
                    .map_err(|e| bad(format!("levels[{i}]: {}", e.1)))?;
            }
            if let Some(opts) = row.get("options") {
                check_shape(opts, &schemas["Options"])?;
            }
            save_profile(tx, None, row)
        }
        _ => unreachable!(),
    }
}

fn ledger_entry(
    tx: &Connection,
    source: &str,
    row: &Value,
    credited: &mut HashMap<i64, i64>,
) -> Result<(i64, i64, i64), ApiError> {
    let player=match (row.get("player_ref"),row["player_id"].as_i64()){
        (Some(_),None)=>tx.query_row("SELECT local_id FROM bootstrap_keys WHERE source=?1 AND section='players' AND external_id=?2",
            params![source,key(row,"player_ref")?],|r|r.get(0)).optional()?.ok_or_else(||bad("Unknown player_ref for this source"))?,
        (None,Some(id))=>id,
        _=>return Err(bad("Supply exactly one of player_ref or player_id")),
    };
    if db::get_player(tx, player).map_err(internal)?.is_none() {
        return Err(bad("Unknown player_id"));
    }
    let amount = row["amount_cents"].as_i64().unwrap_or(0);
    let kind = row["kind"].as_str().unwrap_or_default();
    let date = row["created_at"].as_i64().unwrap_or(-1);
    let note = row["note"].as_str().unwrap_or_default();
    check_len(note, limits::MAX_NOTES_CHARS, "Note")?;
    if !limits::timestamp_ok(date) || date > db::now_secs() {
        return Err(bad("Use a past Unix timestamp in seconds"));
    }
    let valid = match kind {
        "opening_balance" | "adjustment" => amount != 0,
        "deposit" | "repayment" => amount > 0,
        "borrow" | "withdrawal" | "interest" => amount < 0,
        _ => false,
    };
    if !valid || !(-limits::MAX_AMOUNT_CENTS..=limits::MAX_AMOUNT_CENTS).contains(&amount) {
        return Err(bad("Invalid credit kind, sign or amount. Use positive cents for deposits and repayments, negative for debt."));
    }
    if let Some(last) = credited.insert(player, date) {
        if date < last || kind == "opening_balance" {
            return Err(bad(
                "Order credit history oldest first with at most one opening balance at the start",
            ));
        }
    } else {
        let occupied: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM credit_transactions WHERE player_id=?1)",
            [player],
            |r| r.get(0),
        )?;
        if occupied {
            return Err(conflict("Credit bootstrap requires an empty account. Include all history for this player in one batch."));
        }
    }
    let id = credit::insert_txn(
        tx,
        player,
        &crate::credit::CreditTxn {
            id: 0,
            kind: if kind == "opening_balance" {
                "adjustment"
            } else {
                kind
            }
            .into(),
            note: if kind == "opening_balance" && note.is_empty() {
                "Opening balance".into()
            } else {
                note.into()
            },
            amount_cents: amount,
            created_at: date,
            recorded_at: date,
            tournament_id: None,
            reverses_id: None,
            interest_through_at: (kind == "interest").then_some(date),
        },
    )?;
    Ok((id, player, amount))
}
