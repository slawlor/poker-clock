//! Club logo upload/serving. Stored as a blob in the single-row
//! `branding` table so it persists with the database (including the
//! Docker volume) and travels in JSON exports as base64.

use super::*;
use axum::body::Bytes;

pub const MAX_LOGO_BYTES: usize = 2 * 1024 * 1024;

/// Identify an image by content, not by filename or claimed type.
/// Returns the content type to serve it with.
pub fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some("image/png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    // SVG is text: optional BOM/whitespace/XML declaration, then <svg.
    let text = std::str::from_utf8(bytes).ok()?;
    let text = text.trim_start_matches('\u{feff}').trim_start();
    let text = if let Some(rest) = text.strip_prefix("<?xml") {
        rest.split_once("?>").map(|(_, after)| after.trim_start())?
    } else {
        text
    };
    // Allow comments/doctype before the root element, but require an
    // <svg root within the first kilobyte.
    // Byte search, never a &str slice: byte 1024 may fall inside a
    // multi-byte char in a crafted file, and slicing there panics.
    let head = &text.as_bytes()[..text.len().min(1024)];
    if head.windows(4).any(|w| w == b"<svg") && text.starts_with('<') {
        return Some("image/svg+xml");
    }
    None
}

pub fn get_logo(conn: &Connection) -> anyhow::Result<Option<(Vec<u8>, String, i64)>> {
    let row = conn.query_row(
        "SELECT logo, content_type, updated_at FROM branding WHERE id = 1",
        [],
        |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        },
    );
    match row {
        Ok(logo) => Ok(Some(logo)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn set_logo(conn: &Connection, bytes: &[u8], content_type: &str) -> anyhow::Result<i64> {
    let now = db::now_secs();
    conn.execute(
        "INSERT INTO branding (id, logo, content_type, updated_at) VALUES (1, ?1, ?2, ?3) \
         ON CONFLICT(id) DO UPDATE SET logo=?1, content_type=?2, updated_at=?3",
        params![bytes, content_type, now],
    )?;
    Ok(now)
}

pub async fn branding_status(State(state): State<AppState>) -> ApiResult {
    let conn = state.lock_db();
    match get_logo(&conn).map_err(internal)? {
        Some((bytes, content_type, updated_at)) => Ok(Json(json!({
            "has_logo": true,
            "content_type": content_type,
            "bytes": bytes.len(),
            "updated_at": updated_at,
        }))),
        None => Ok(Json(json!({"has_logo": false}))),
    }
}

pub async fn upload_logo(State(state): State<AppState>, body: Bytes) -> ApiResult {
    if body.is_empty() {
        return Err(bad("Choose an image file to upload"));
    }
    if body.len() > MAX_LOGO_BYTES {
        return Err(bad(format!(
            "Logo is too large ({:.1} MiB); the limit is 2 MiB",
            body.len() as f64 / (1024.0 * 1024.0)
        )));
    }
    let content_type =
        sniff_image(&body).ok_or_else(|| bad("That file is not a PNG, JPEG, WebP or SVG image"))?;
    let updated_at = {
        let conn = state.lock_db();
        set_logo(&conn, &body, content_type).map_err(internal)?
    };
    state.broadcast_watched();
    Ok(Json(json!({
        "has_logo": true,
        "content_type": content_type,
        "bytes": body.len(),
        "updated_at": updated_at,
    })))
}

pub async fn remove_logo(State(state): State<AppState>) -> ApiResult {
    {
        let conn = state.lock_db();
        conn.execute("DELETE FROM branding WHERE id = 1", [])
            .map_err(|e| internal(e.into()))?;
    }
    state.broadcast_watched();
    Ok(Json(json!({"has_logo": false})))
}

pub async fn serve_logo(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let logo = {
        let conn = state.lock_db();
        get_logo(&conn)
    };
    let (bytes, content_type, updated_at) = match logo {
        Ok(Some(logo)) => logo,
        Ok(None) => return (StatusCode::NOT_FOUND, "no logo set").into_response(),
        Err(e) => return internal(e).into_response(),
    };
    let etag = format!("\"logo-{updated_at}-{}\"", bytes.len());
    if headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        == Some(etag.as_str())
    {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
    }
    (
        [
            (header::CONTENT_TYPE, content_type),
            // Pages cache-bust with ?v=<updated_at>; revalidate otherwise.
            (header::CACHE_CONTROL, "public, max-age=86400".to_string()),
            (header::ETAG, etag),
            // An uploaded SVG must never run script in our origin.
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; sandbox".to_string(),
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        bytes,
    )
        .into_response()
}

// ---------------------------------------------------------------------------
// Base64 (standard alphabet, padded) for JSON export/import — small
// enough to hand-roll rather than add a crate for one field.
// ---------------------------------------------------------------------------

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let value = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a' + 26) as u32),
            b'0'..=b'9' => Some((c - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let bytes: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let last_chunk = bytes.len() / 4;
    for (chunk_idx, chunk) in bytes.chunks(4).enumerate() {
        let pad = chunk.iter().filter(|c| **c == b'=').count();
        if pad > 2 || (pad > 0 && chunk_idx + 1 != last_chunk) {
            return None;
        }
        if chunk[2] == b'=' && chunk[3] != b'=' {
            return None;
        }
        let mut n: u32 = 0;
        for (i, c) in chunk.iter().enumerate() {
            let v = if *c == b'=' {
                if i < 2 {
                    return None;
                }
                0
            } else {
                value(*c)?
            };
            n = (n << 6) | v;
        }
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// Favicon = the uploaded club logo when there is one; otherwise a
/// designed fallback (accent tile + spade) so unbranded installs still
/// look intentional in tabs and bookmarks.
pub async fn favicon(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let has_logo = {
        let conn = state.lock_db();
        matches!(get_logo(&conn), Ok(Some(_)))
    };
    if has_logo {
        return serve_logo(State(state), headers).await;
    }
    (
        [
            (header::CONTENT_TYPE, "image/svg+xml".to_string()),
            (header::CACHE_CONTROL, "public, max-age=3600".to_string()),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; sandbox".to_string(),
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 64 64\">\
         <rect width=\"64\" height=\"64\" rx=\"14\" fill=\"#2fbf71\"/>\
         <text x=\"32\" y=\"45\" font-size=\"36\" text-anchor=\"middle\" fill=\"#0d1117\">♠</text></svg>",
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffing_by_content() {
        assert_eq!(
            sniff_image(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2]),
            Some("image/png")
        );
        assert_eq!(sniff_image(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(
            sniff_image(b"RIFF\x24\x00\x00\x00WEBPVP8 "),
            Some("image/webp")
        );
        assert_eq!(
            sniff_image(b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"),
            Some("image/svg+xml")
        );
        assert_eq!(
            sniff_image(b"<?xml version=\"1.0\"?>\n<svg></svg>"),
            Some("image/svg+xml")
        );
        assert_eq!(sniff_image(b"GIF89a"), None);
        assert_eq!(sniff_image(b"#!/bin/sh\necho hi"), None);
        assert_eq!(sniff_image(b"<html><body>hi</body></html>"), None);
        assert_eq!(sniff_image(b""), None);
    }

    #[test]
    fn sniff_svg_multibyte_char_at_head_boundary_does_not_panic() {
        // Regression (C1): 'é' occupies bytes 1023..1025, so slicing
        // the text at byte 1024 used to panic — under the DB lock
        // during import, poisoning the mutex and bricking the server.
        let svg = format!("<svg>{}é</svg>", "a".repeat(1018));
        assert_eq!(svg.as_bytes()[1023], 0xC3);
        assert_eq!(sniff_image(svg.as_bytes()), Some("image/svg+xml"));
        let not_svg = format!("<html>{}é</html>", "a".repeat(1018));
        assert_eq!(sniff_image(not_svg.as_bytes()), None);
    }

    #[test]
    fn base64_round_trip() {
        for data in [&b""[..], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar"] {
            assert_eq!(base64_decode(&base64_encode(data)).unwrap(), data);
        }
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_decode("Zm9v\nYmFy").unwrap(), b"foobar");
        assert!(base64_decode("not!base64").is_none());
        assert!(base64_decode("abc").is_none());
        assert!(base64_decode("AA=A").is_none());
        assert!(base64_decode("AA==AAAA").is_none());
    }
}
