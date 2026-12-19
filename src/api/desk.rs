//! Tournament desk operations and table balancing.
use super::*;

pub async fn arrivals(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult {
    require_admin(&state, &headers)?;
    let conn = state.db.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT p.id, p.name, a.waiting FROM arrivals a JOIN players p ON p.id=a.player_id
         WHERE a.tournament_id=?1 ORDER BY a.waiting,a.id",
    )?;
    let rows = stmt
        .query_map([id], |r| {
            Ok(json!({
                "player_id":r.get::<_,i64>(0)?,
                "name":r.get::<_,String>(1)?,
                "waiting":r.get::<_,bool>(2)?
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Json(json!({"arrivals":rows})))
}

pub async fn desk_action(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    require_admin(&state, &headers)?;
    {
        let mut conn = state.db.lock().unwrap();
        let tx = conn.transaction()?;
        let t = db::get_tournament(&tx, id)
            .map_err(internal)?
            .ok_or_else(|| not_found("tournament not found"))?;
        ensure_playable(&t)?;
        match body["action"].as_str().unwrap_or("") {
            "remove" => {
                let pid = body["player_id"]
                    .as_i64()
                    .ok_or_else(|| bad("Select a player"))?;
                tx.execute(
                    "DELETE FROM arrivals WHERE tournament_id=?1 AND player_id=?2",
                    params![id, pid],
                )?;
            }
            "checkin" | "wait" => {
                ensure_registration(&tx, &t)?;
                let pid = resolve_player(&tx, id, &body)?;
                let waiting = body["action"] == "wait";
                tx.execute(
                    "INSERT INTO arrivals(tournament_id,player_id,waiting) VALUES (?1,?2,?3)
                    ON CONFLICT(tournament_id,player_id) DO UPDATE SET waiting=excluded.waiting",
                    params![id, pid, waiting],
                )?;
            }
            "appearance" => {
                // A second host may have changed the seating since the editor opened.
                // Patch display fields only, using the latest event settings.
                let mut options = t.settings.options;
                for (key, field) in [
                    ("theme", &mut options.theme),
                    ("layout", &mut options.layout),
                    ("brand", &mut options.brand),
                    ("background", &mut options.background),
                    ("accent", &mut options.accent),
                    ("countdown", &mut options.countdown),
                    ("locale", &mut options.locale),
                    ("time_zone", &mut options.time_zone),
                    ("time_format", &mut options.time_format),
                ] {
                    if let Some(value) = body.get(key) {
                        *field = value
                            .as_str()
                            .ok_or_else(|| bad("Invalid display setting"))?
                            .trim()
                            .to_owned();
                    }
                }
                if let Some(value) = body.get("hide_finish") {
                    options.hide_finish = value
                        .as_bool()
                        .ok_or_else(|| bad("Expected a boolean for hide_finish"))?;
                }
                if let Some(value) = body.get("voice_announcements") {
                    options.voice_announcements = value
                        .as_bool()
                        .ok_or_else(|| bad("Expected a boolean for voice_announcements"))?;
                }
                if let Some(value) = body.get("voice_rate") {
                    let rate = value
                        .as_f64()
                        .filter(|r| (0.5..=2.0).contains(r))
                        .ok_or_else(|| bad("Voice rate must be between 0.5 and 2.0"))?;
                    options.voice_rate = rate;
                }
                if let Some(value) = body.get("panels_enabled") {
                    options.panels_enabled = value
                        .as_bool()
                        .ok_or_else(|| bad("Expected a boolean for panels_enabled"))?;
                }
                if let Some(value) = body.get("panel_interval_secs") {
                    let secs = value
                        .as_u64()
                        .filter(|s| (3..=120).contains(s))
                        .ok_or_else(|| bad("Panel interval must be between 3 and 120 seconds"))?;
                    options.panel_interval_secs = secs;
                }
                validate_appearance(&options)?;
                tx.execute(
                    "UPDATE tournaments SET options=?1 WHERE id=?2",
                    params![json!(options).to_string(), id],
                )?;
            }
            "draw" => {
                let size = body["size"]
                    .as_u64()
                    .filter(|v| (2..=12).contains(v))
                    .ok_or_else(|| bad("Choose 2–12 seats per table"))?
                    as usize;
                let mut options = t.settings.options;
                options.seats_per_table = size;
                tx.execute(
                    "UPDATE tournaments SET options=?1 WHERE id=?2",
                    params![json!(options).to_string(), id],
                )?;
                balance(&tx, id, size, true)?;
            }
            "edit_level" => {
                let row = body["row"].as_i64().ok_or_else(|| bad("Choose a level"))?;
                let mut levels = db::tournament_levels(&tx, id).map_err(internal)?;
                if row <= t.current_level
                    || row > levels.len() as i64
                    || t.level_ends_at.is_some_and(|end| end <= db::now_secs())
                {
                    return Err(conflict("Only upcoming levels can be edited"));
                }
                let level = &mut levels[row as usize - 1];
                if body["original"] != json!(level) {
                    return Err(conflict("Level changed. Reopen the editor."));
                }
                level.duration_secs = body["duration_secs"]
                    .as_i64()
                    .ok_or_else(|| bad("Enter a duration"))?;
                if !level.is_break {
                    for (field, target) in [
                        ("small_blind", &mut level.small_blind),
                        ("big_blind", &mut level.big_blind),
                        ("ante", &mut level.ante),
                    ] {
                        *target = body[field]
                            .as_i64()
                            .ok_or_else(|| bad("Enter blinds and ante"))?;
                    }
                }
                let (_, levels) = tournament_structure(&Value::Null, t.settings, levels)?;
                let l = &levels[row as usize - 1];
                tx.execute("UPDATE tournament_levels SET duration_secs=?1,small_blind=?2,big_blind=?3,ante=?4 WHERE tournament_id=?5 AND level_no=?6",
                    params![l.duration_secs,l.small_blind,l.big_blind,l.ante,id,row])?;
            }
            _ => return Err(bad("Unknown desk action")),
        }
        tx.commit()?;
    }
    state.broadcast(id);
    get_state(State(state), Path(id)).await
}

/// Retain seats whenever possible. Fill the fullest tables first when
/// distributing spare seats, and close the highest numbered table first.
pub(super) fn balance(conn: &Connection, id: i64, size: usize, draw: bool) -> rusqlite::Result<()> {
    if size == 0 {
        return Ok(());
    }
    let mut stmt = conn.prepare(
        "SELECT player_id,seat FROM results WHERE tournament_id=?1 AND alive=1 ORDER BY random()",
    )?;
    let players = stmt
        .query_map([id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, usize>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let n = players.len();
    if n == 0 {
        return Ok(());
    }
    let count = n.div_ceil(size);
    let mut tables = vec![Vec::new(); count];
    let mut moving = Vec::new();
    for (pid, seat) in players {
        if !draw && seat > 0 && seat <= count * size {
            tables[(seat - 1) / size].push((pid, seat));
        } else {
            moving.push(pid)
        }
    }
    let mut order: Vec<_> = (0..count).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(tables[i].len()));
    let mut vacancies = Vec::new();
    for (rank, i) in order.into_iter().enumerate() {
        let table = &mut tables[i];
        let target = n / count + usize::from(rank < n % count);
        while table.len() > target {
            moving.push(table.pop().unwrap().0);
        }
        let empty =
            (i * size + 1..=(i + 1) * size).filter(|seat| !table.iter().any(|(_, s)| s == seat));
        vacancies.extend(empty.take(target - table.len()));
    }
    debug_assert_eq!(moving.len(), vacancies.len());
    for (pid, seat) in moving.into_iter().zip(vacancies) {
        conn.execute(
            "UPDATE results SET seat=?1 WHERE tournament_id=?2 AND player_id=?3",
            params![seat, id, pid],
        )?;
    }
    Ok(())
}
