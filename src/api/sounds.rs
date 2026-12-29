//! Custom event sounds for the clock display. Audio files live as
//! blobs in the `sounds` table (like the club logo in `branding`)
//! so they persist with the database and travel in JSON exports as
//! base64. Profiles/tournaments assign sounds to clock events by ID
//! in their options JSON; deleting a sound unassigns it everywhere.
//!
//! Uploads are identified by magic bytes, never by filename or the
//! claimed content type, and capped per file and for the library.

use super::*;
use axum::body::Bytes;

pub const MAX_SOUND_BYTES: usize = limits::MAX_SOUND_BYTES;

/// Identify an audio file by content. Returns the content type to
/// serve it with. Accepts MP3, WAV, Ogg (Vorbis/Opus/FLAC) and
/// M4A/MP4-audio containers — the formats browsers play natively.
pub fn sniff_audio(bytes: &[u8]) -> Option<&'static str> {
    // WAV: RIFF container with a WAVE form type.
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        return Some("audio/wav");
    }
    // Ogg: capture pattern, then a Vorbis/Opus/FLAC identification
    // header in the first page (an Ogg video file is not a sound).
    if bytes.starts_with(b"OggS") {
        let head = &bytes[..bytes.len().min(128)];
        if head.windows(7).any(|w| w == b"\x01vorbis")
            || head.windows(8).any(|w| w == b"OpusHead")
            || head.windows(5).any(|w| w == b"\x7fFLAC")
        {
            return Some("audio/ogg");
        }
        return None;
    }
    // M4A: ISO-BMFF ftyp box with an audio (or generic MP4) brand.
    // Generic brands can wrap video, but browsers play the audio
    // track in an <audio> element and the file is served nosniff
    // with a sandboxed CSP, so the worst case is a silent clock.
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        if matches!(
            brand,
            b"M4A " | b"M4B " | b"M4P " | b"mp41" | b"mp42" | b"isom" | b"iso2" | b"dash"
        ) {
            return Some("audio/mp4");
        }
        return None;
    }
    // MP3: ID3v2 tag, or a bare MPEG audio frame sync. Validate the
    // frame header fields so random 0xFF bytes don't pass: sync bits
    // set, layer not reserved, bitrate index not free/bad, sample
    // rate index not reserved.
    if bytes.starts_with(b"ID3") && bytes.len() >= 10 {
        return Some("audio/mpeg");
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] & 0xE0 == 0xE0 {
        let layer = (bytes[1] >> 1) & 0x03;
        let bitrate = bytes[2] >> 4;
        let sample_rate = (bytes[2] >> 2) & 0x03;
        if layer != 0 && bitrate != 0 && bitrate != 0x0F && sample_rate != 0x03 {
            return Some("audio/mpeg");
        }
    }
    None
}

#[derive(Debug, Clone)]
pub struct SoundRow {
    pub id: i64,
    pub name: String,
    pub content_type: String,
    pub data: Vec<u8>,
    pub created_at: i64,
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<SoundRow> {
    Ok(SoundRow {
        id: r.get(0)?,
        name: r.get(1)?,
        content_type: r.get(2)?,
        data: r.get(3)?,
        created_at: r.get(4)?,
    })
}

pub fn list_sounds(conn: &Connection) -> anyhow::Result<Vec<SoundRow>> {
    let mut stmt = conn
        .prepare("SELECT id, name, content_type, data, created_at FROM sounds ORDER BY name, id")?;
    let rows = stmt
        .query_map([], row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn get_sound(conn: &Connection, id: i64) -> anyhow::Result<Option<SoundRow>> {
    let result = conn.query_row(
        "SELECT id, name, content_type, data, created_at FROM sounds WHERE id = ?1",
        params![id],
        row,
    );
    match result {
        Ok(sound) => Ok(Some(sound)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// (count, total bytes) of the library, for cap checks.
pub fn library_usage(conn: &Connection) -> anyhow::Result<(usize, usize)> {
    let (count, bytes): (i64, i64) = conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(LENGTH(data)), 0) FROM sounds",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok((count as usize, bytes as usize))
}

/// Insert a sound, enforcing the library caps. Callers validate the
/// name and sniff the content first. Returns the new ID.
pub fn insert_sound(
    conn: &Connection,
    name: &str,
    content_type: &str,
    data: &[u8],
    created_at: i64,
) -> Result<i64, ApiError> {
    let (count, total) = library_usage(conn).map_err(internal)?;
    if count >= limits::MAX_SOUNDS {
        return Err(bad(format!(
            "The sound library is full ({} sounds); delete one first",
            limits::MAX_SOUNDS
        )));
    }
    if total + data.len() > limits::MAX_SOUND_LIBRARY_BYTES {
        return Err(bad(format!(
            "The sound library would exceed {} MiB; delete a sound or use a smaller file",
            limits::MAX_SOUND_LIBRARY_BYTES / (1024 * 1024)
        )));
    }
    conn.execute(
        "INSERT INTO sounds (name, content_type, data, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![name, content_type, data, created_at],
    )
    .map_err(|e| internal(e.into()))?;
    Ok(conn.last_insert_rowid())
}

fn sound_json(sound: &SoundRow) -> Value {
    json!({
        "id": sound.id,
        "name": sound.name,
        "content_type": sound.content_type,
        "bytes": sound.data.len(),
        "created_at": sound.created_at,
    })
}

pub async fn list(State(state): State<AppState>) -> ApiResult {
    let conn = state.lock_db();
    // Query metadata + byte length only so listing never loads up to
    // 24 MiB of audio blobs into memory under the global DB mutex.
    let mut stmt = conn
        .prepare(
            "SELECT id, name, content_type, LENGTH(data), created_at FROM sounds ORDER BY name, id",
        )
        .map_err(|e| internal(e.into()))?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?.max(0) as usize,
                r.get::<_, i64>(4)?,
            ))
        })
        .map_err(|e| internal(e.into()))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| internal(e.into()))?;
    let total: usize = rows.iter().map(|s| s.3).sum();
    let sounds: Vec<Value> = rows
        .into_iter()
        .map(|(id, name, content_type, bytes, created_at)| {
            json!({
                "id": id,
                "name": name,
                "content_type": content_type,
                "bytes": bytes,
                "created_at": created_at,
            })
        })
        .collect();
    Ok(Json(json!({
        "sounds": sounds,
        "total_bytes": total,
        "max_sounds": limits::MAX_SOUNDS,
        "max_sound_bytes": MAX_SOUND_BYTES,
        "max_library_bytes": limits::MAX_SOUND_LIBRARY_BYTES,
    })))
}

#[derive(Deserialize)]
pub struct UploadQuery {
    pub name: Option<String>,
}

pub async fn upload(
    State(state): State<AppState>,
    Query(query): Query<UploadQuery>,
    body: Bytes,
) -> ApiResult {
    let name = query.name.unwrap_or_default();
    let name = name.trim();
    if name.is_empty() {
        return Err(bad("Give the sound a name"));
    }
    check_len(name, limits::MAX_SOUND_NAME_CHARS, "Sound name")?;
    if body.is_empty() {
        return Err(bad("Choose an audio file to upload"));
    }
    if body.len() > MAX_SOUND_BYTES {
        return Err(bad(format!(
            "Sound is too large ({:.1} MiB); the limit is {} MiB",
            body.len() as f64 / (1024.0 * 1024.0),
            MAX_SOUND_BYTES / (1024 * 1024)
        )));
    }
    let content_type = sniff_audio(&body)
        .ok_or_else(|| bad("That file is not an MP3, WAV, Ogg or M4A audio file"))?;
    let sound = {
        let conn = state.lock_db();
        let duplicate: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sounds WHERE name = ?1 COLLATE NOCASE)",
                params![name],
                |r| r.get(0),
            )
            .map_err(|e| internal(e.into()))?;
        if duplicate {
            return Err(bad(format!(
                "A sound named “{name}” already exists; pick another name"
            )));
        }
        let id = insert_sound(&conn, name, content_type, &body, db::now_secs())?;
        get_sound(&conn, id)
            .map_err(internal)?
            .expect("just inserted")
    };
    Ok(Json(json!({ "sound": sound_json(&sound) })))
}

/// Remove every assignment of `sound_id` from profile/tournament
/// options JSON. Returns how many assignments were removed. Done
/// with JSON value surgery so unknown option fields survive.
pub fn unassign_everywhere(conn: &Connection, sound_id: i64) -> anyhow::Result<usize> {
    let mut removed = 0;
    for table in ["profiles", "tournaments"] {
        let rows: Vec<(i64, String)> = {
            let mut stmt = conn.prepare(&format!("SELECT id, options FROM {table}"))?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        for (id, options) in rows {
            let mut value: Value = serde_json::from_str(&options).unwrap_or_else(|_| json!({}));
            let mut changed = false;
            let mut cleared = Vec::new();
            if let Some(sounds) = value.get_mut("sounds").and_then(Value::as_object_mut) {
                for event in db::SOUND_EVENTS {
                    if sounds.get(event).and_then(Value::as_i64) == Some(sound_id) {
                        sounds.insert(event.into(), Value::Null);
                        cleared.push(event);
                        changed = true;
                        removed += 1;
                    }
                }
            }
            // A custom mode without its sound would be invalid (and
            // silent); fall back to the equivalent built-in mode:
            // custom → tone, custom+voice → tone+voice. Legacy
            // options without sound_modes need no surgery — their
            // modes re-derive from the cleared assignment.
            if let Some(modes) = value.get_mut("sound_modes").and_then(Value::as_object_mut) {
                for event in cleared {
                    let fallback = match modes.get(event).and_then(Value::as_str) {
                        Some("custom") => Some("tone"),
                        Some("custom_voice") => Some("tone_voice"),
                        _ => None,
                    };
                    if let Some(fallback) = fallback {
                        modes.insert(event.into(), json!(fallback));
                    }
                }
            }
            if changed {
                conn.execute(
                    &format!("UPDATE {table} SET options = ?1 WHERE id = ?2"),
                    params![value.to_string(), id],
                )?;
            }
        }
    }
    Ok(removed)
}

pub async fn delete(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let unassigned = {
        let conn = state.lock_db();
        let tx = conn
            .unchecked_transaction()
            .map_err(|e| internal(e.into()))?;
        let n = tx
            .execute("DELETE FROM sounds WHERE id = ?1", params![id])
            .map_err(|e| internal(e.into()))?;
        if n == 0 {
            return Err(not_found("sound not found"));
        }
        let unassigned = unassign_everywhere(&tx, id).map_err(internal)?;
        tx.commit().map_err(|e| internal(e.into()))?;
        unassigned
    };
    // Clock screens may be showing a tournament that referenced it.
    state.broadcast_watched();
    Ok(Json(json!({ "deleted": true, "unassigned": unassigned })))
}

/// Validate that every assigned sound ID exists in the library.
/// Called when profiles/tournaments are saved through the API;
/// imports remap IDs first, so they satisfy this by construction.
pub fn validate_assignments(conn: &Connection, options: &db::Options) -> Result<(), ApiError> {
    for (event, id) in options.sounds.iter() {
        if let Some(id) = id {
            if id <= 0 {
                return Err(bad(format!("Invalid sound assignment for {event}")));
            }
            let exists: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sounds WHERE id = ?1)",
                    params![id],
                    |r| r.get(0),
                )
                .map_err(|e| internal(e.into()))?;
            if !exists {
                return Err(bad(format!(
                    "The sound assigned to {event} is not in the library; \
                     upload it under Admin → Sounds first"
                )));
            }
        }
    }
    Ok(())
}

/// Parse a single HTTP byte range. Returns (start, end inclusive),
/// or None for a malformed/unsatisfiable range.
fn parse_range(header: &str, len: usize) -> Option<(usize, usize)> {
    let spec = header.strip_prefix("bytes=")?;
    // Multi-range responses need multipart bodies; browsers asking
    // for audio ranges send a single range, so refuse the rest.
    if spec.contains(',') || len == 0 {
        return None;
    }
    let (start, end) = spec.split_once('-')?;
    if start.is_empty() {
        // Suffix range: last N bytes.
        let suffix: usize = end.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        return Some((len.saturating_sub(suffix), len - 1));
    }
    let start: usize = start.parse().ok()?;
    if start >= len {
        return None;
    }
    let end = if end.is_empty() {
        len - 1
    } else {
        end.parse::<usize>().ok()?.min(len - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

pub async fn serve(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    let sound = {
        let conn = state.lock_db();
        get_sound(&conn, id)
    };
    let sound = match sound {
        Ok(Some(sound)) => sound,
        Ok(None) => return (StatusCode::NOT_FOUND, "no such sound").into_response(),
        Err(e) => return internal(e).into_response(),
    };
    // Content is immutable per ID (AUTOINCREMENT never reuses IDs),
    // so the ETag is stable and caches may keep it.
    let etag = format!(
        "\"sound-{}-{}-{}\"",
        sound.id,
        sound.created_at,
        sound.data.len()
    );
    if headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        == Some(etag.as_str())
    {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
    }
    let base_headers = [
        (header::CONTENT_TYPE, sound.content_type.clone()),
        (
            header::CACHE_CONTROL,
            "public, max-age=86400, immutable".to_string(),
        ),
        (header::ETAG, etag),
        (header::ACCEPT_RANGES, "bytes".to_string()),
        // An uploaded file must never run script in our origin.
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; sandbox".to_string(),
        ),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
    ];
    if let Some(range) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        return match parse_range(range, sound.data.len()) {
            Some((start, end)) => {
                let slice = sound.data[start..=end].to_vec();
                (
                    StatusCode::PARTIAL_CONTENT,
                    base_headers,
                    [(
                        header::CONTENT_RANGE,
                        format!("bytes {start}-{end}/{}", sound.data.len()),
                    )],
                    slice,
                )
                    .into_response()
            }
            None => (
                StatusCode::RANGE_NOT_SATISFIABLE,
                [(
                    header::CONTENT_RANGE,
                    format!("bytes */{}", sound.data.len()),
                )],
            )
                .into_response(),
        };
    }
    (base_headers, sound.data).into_response()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn mp3() -> Vec<u8> {
        let mut v = b"ID3\x04\x00\x00\x00\x00\x00\x00".to_vec();
        v.extend([0xFF, 0xFB, 0x90, 0x00]);
        v.resize(256, 0);
        v
    }

    #[test]
    fn sniffing_by_content() {
        assert_eq!(sniff_audio(&mp3()), Some("audio/mpeg"));
        assert_eq!(
            sniff_audio(&[0xFF, 0xFB, 0x90, 0x00, 1, 2, 3]),
            Some("audio/mpeg")
        );
        assert_eq!(
            sniff_audio(b"RIFF\x24\x00\x00\x00WAVEfmt "),
            Some("audio/wav")
        );
        let mut ogg = b"OggS\x00\x02".to_vec();
        ogg.resize(27, 0);
        ogg.extend(b"\x01vorbis");
        assert_eq!(sniff_audio(&ogg), Some("audio/ogg"));
        let mut opus = b"OggS\x00\x02".to_vec();
        opus.resize(27, 0);
        opus.extend(b"OpusHead");
        assert_eq!(sniff_audio(&opus), Some("audio/ogg"));
        assert_eq!(
            sniff_audio(b"\x00\x00\x00\x18ftypM4A \x00\x00\x00\x00"),
            Some("audio/mp4")
        );
        assert_eq!(
            sniff_audio(b"\x00\x00\x00\x18ftypisom\x00\x00\x00\x00"),
            Some("audio/mp4")
        );
        // Not audio: image, script, Ogg video, reserved MP3 header.
        assert_eq!(
            sniff_audio(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
            None
        );
        assert_eq!(sniff_audio(b"#!/bin/sh\necho hi"), None);
        let mut ogv = b"OggS\x00\x02".to_vec();
        ogv.resize(27, 0);
        ogv.extend(b"\x80theora");
        assert_eq!(sniff_audio(&ogv), None);
        assert_eq!(sniff_audio(&[0xFF, 0xF9, 0x90, 0x00]), None); // reserved layer
        assert_eq!(sniff_audio(&[0xFF, 0xFB, 0xF0, 0x00]), None); // bad bitrate
        assert_eq!(sniff_audio(b""), None);
        assert_eq!(sniff_audio(b"RIFF"), None);
    }

    #[test]
    fn range_parsing() {
        assert_eq!(parse_range("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(parse_range("bytes=500-", 1000), Some((500, 999)));
        assert_eq!(parse_range("bytes=-100", 1000), Some((900, 999)));
        assert_eq!(parse_range("bytes=-2000", 1000), Some((0, 999)));
        assert_eq!(parse_range("bytes=0-99999", 1000), Some((0, 999)));
        assert_eq!(parse_range("bytes=1000-", 1000), None);
        assert_eq!(parse_range("bytes=99-10", 1000), None);
        assert_eq!(parse_range("bytes=-0", 1000), None);
        assert_eq!(parse_range("bytes=0-1,5-6", 1000), None);
        assert_eq!(parse_range("items=0-1", 1000), None);
        assert_eq!(parse_range("bytes=abc-def", 1000), None);
        assert_eq!(parse_range("bytes=0-", 0), None);
    }
}
