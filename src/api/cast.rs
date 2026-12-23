//! Admin casting API + the public QR SVG endpoint.
//!
//! `GET /api/cast/devices`, `POST /api/cast/start` and
//! `POST /api/cast/stop` live under `/api/cast/…`, which the
//! module guard 404s unless casting (and therefore tournaments)
//! is enabled; they sit in the admin router, so PIN + CSRF apply
//! like every other mutation. The protocol work is in
//! `crate::cast`; handlers here validate, resolve device ids
//! against discovery (never client-supplied addresses), and run
//! the blocking network work on `spawn_blocking`.
//!
//! `GET /api/qr.svg?path=/tv` is public and core (not gated by
//! the casting module): the /tv kiosk shows a QR to itself, and
//! later seat-lookup QRs reuse it. It encodes a local path on
//! the host the requesting screen used (the request's Host /
//! :authority, validated by `valid_host_header`) — the path can
//! never point at an arbitrary site, and IP-literal hosts must
//! be local addresses, but a hostname is echoed as sent because
//! reverse-proxy deployments legitimately use a public name.

use super::*;
use crate::cast::{self, CastDeviceInfo, CurrentCast};

fn device_view(device: &CastDeviceInfo) -> Value {
    json!({
        "id": device.id,
        "name": device.name,
        "model": device.model,
        "host": device.host.to_string(),
        "port": device.port,
        "video": device.video,
    })
}

fn current_view(current: &Option<CurrentCast>) -> Value {
    match current {
        Some(current) => json!({
            "device_id": current.device_id,
            "device_name": current.device_name,
            // The endpoint is rendered next to the (spoofable)
            // name so the host can see which address is casting.
            "host": current.host.to_string(),
            "port": current.port,
            "tournament_id": current.tournament_id,
            "url": current.url,
            "started_at": current.started_at,
        }),
        None => Value::Null,
    }
}

/// Discover (or reuse the short-lived cache) and remember the
/// result so start/stop can resolve ids against it.
async fn devices(state: &AppState, refresh: bool) -> Result<Vec<CastDeviceInfo>, ApiError> {
    if !refresh {
        if let Some(cached) = state.cast.cached_devices() {
            return Ok(cached);
        }
    }
    let found = tokio::task::spawn_blocking(|| cast::discover(cast::BROWSE_WINDOW))
        .await
        .map_err(|err| internal(anyhow::anyhow!("cast discovery task failed: {err}")))?;
    state.cast.store_devices(found.clone());
    Ok(found)
}

/// GET /api/cast/devices — picker data. An empty list is a normal
/// answer (no devices, multicast blocked, CI), never an error.
pub async fn list_devices(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult {
    let refresh = matches!(query.get("refresh").map(String::as_str), Some("1" | "true"));
    let cached = !refresh && state.cast.cached_devices().is_some();
    let found = devices(&state, refresh).await?;
    Ok(Json(json!({
        "devices": found.iter().map(device_view).collect::<Vec<_>>(),
        "current": current_view(&state.cast.current()),
        "cached": cached,
    })))
}

async fn resolve_device(state: &AppState, id: &str) -> Result<CastDeviceInfo, ApiError> {
    if let Some(device) = state.cast.device_by_id(id) {
        return Ok(device);
    }
    // Not in the last browse (stale picker, restarted server):
    // browse once more before giving up.
    let found = devices(state, true).await?;
    found.into_iter().find(|d| d.id == id).ok_or_else(|| {
        not_found(
            "That Cast device was not found on the network. \
             Check it is powered on and on the same network, then refresh the list.",
        )
    })
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Deserialize, Default)]
#[serde(default)]
pub(crate) struct CastStart {
    device: String,
    #[cfg_attr(test, ts(optional))]
    tournament_id: Option<i64>,
    #[cfg_attr(test, ts(optional))]
    tv: Option<bool>,
    #[cfg_attr(test, ts(optional))]
    promotions: Option<bool>,
    sound: bool,
    voice: bool,
}

impl CastStart {
    // Only forward the two per-display preferences, never arbitrary URL input.
    fn audio_query(&self) -> &'static str {
        match (self.sound, self.voice) {
            (false, false) => "",
            (true, false) => "?sound=1",
            (false, true) => "?voice=1",
            (true, true) => "?sound=1&voice=1",
        }
    }
}

/// POST /api/cast/start {device, tournament_id|tv, sound?, voice?}
/// — launch DashCast on the device and point it at the clock (or
/// the /tv kiosk). Re-casting closes and relaunches the receiver
/// session (see cast::start_cast).
pub async fn start(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let request: CastStart =
        serde_json::from_value(body).map_err(|e| bad(format!("Invalid Cast request: {e}")))?;
    let device_id = request.device.trim();
    if device_id.is_empty() {
        return Err(bad("Choose a Cast device first."));
    }
    check_len(device_id, 200, "Device id")?;
    let tournament_id = request.tournament_id;
    let want_tv = request.tv.unwrap_or(false);
    let path = match (tournament_id, want_tv, request.promotions.unwrap_or(false)) {
        (None, false, true) => "/promotions".to_string(),
        (Some(id), false, false) => {
            let conn = state.lock_db();
            if db::get_tournament(&conn, id).map_err(internal)?.is_none() {
                return Err(not_found("Tournament not found"));
            }
            format!("/clock/{id}")
        }
        (None, true, false) => "/tv".to_string(),
        _ => {
            return Err(bad(
                "Give exactly one of tournament_id, tv:true or promotions:true.",
            ))
        }
    };
    let path = path + request.audio_query();
    let device = resolve_device(&state, device_id).await?;
    if device.video == Some(false) {
        return Err(bad(format!(
            "{} is an audio-only device (no video output), so it cannot show the clock. \
             Pick a Chromecast or Google TV.",
            device.name
        )));
    }
    let origin = state.cast.origin().ok_or_else(|| {
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "Casting is not ready yet (server origin unknown); try again in a moment.".to_string(),
        )
    })?;
    let url = cast::clock_url(origin, device.host, &path, db::now_secs())
        .map_err(|err| bad(format!("{err:#}")))?;
    // The blocking task records the cast in state itself (and
    // serializes against other cast operations): if this
    // request times out at the HTTP guard while the launch is
    // still running, the task outlives it and the recorded
    // state still ends up matching what the TV is playing.
    let cast_state = state.cast.clone();
    let target = device.clone();
    let cast_url = url.clone();
    let current = tokio::task::spawn_blocking(move || {
        cast_state.run_start(&target, &cast_url, tournament_id)
    })
    .await
    .map_err(|err| internal(anyhow::anyhow!("cast task failed: {err}")))?
    .map_err(|err| {
        let browser_url = url
            .rsplit_once(['?', '&'])
            .map_or(url.as_str(), |(base, _)| base);
        ApiError(
            StatusCode::BAD_GATEWAY,
            format!(
                "Could not cast to {}: {err:#}. You can open {browser_url} in the TV browser.",
                device.name
            ),
        )
    })?;
    Ok(Json(json!({
        "ok": true,
        "device": device_view(&device),
        "url": url,
        "current": current_view(&Some(current)),
    })))
}

/// POST /api/cast/stop {device?} — stop DashCast on the given
/// device, or on whatever this server last cast to. Stopping
/// when nothing is casting (or the device is gone) is a success
/// with a note: the desired end state already holds.
pub async fn stop(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let (host, port, device_id) = match body.get("device").and_then(Value::as_str) {
        Some(id) if !id.trim().is_empty() => {
            check_len(id.trim(), 200, "Device id")?;
            // The current target is known even if it has since
            // vanished from discovery (that is when stop matters).
            match state
                .cast
                .current()
                .filter(|current| current.device_id == id.trim())
            {
                Some(current) => (current.host, current.port, Some(current.device_id)),
                None => {
                    let device = resolve_device(&state, id.trim()).await?;
                    (device.host, device.port, Some(device.id))
                }
            }
        }
        _ => match state.cast.current() {
            Some(current) => (current.host, current.port, Some(current.device_id)),
            None => {
                return Ok(Json(json!({
                    "ok": true,
                    "note": "Nothing is casting from this server.",
                    "current": Value::Null,
                })));
            }
        },
    };
    // As with start, the blocking task clears the recorded
    // state itself, so a guard timeout cannot leave the server
    // reporting a cast that was actually stopped (or vice
    // versa).
    let cast_state = state.cast.clone();
    let note =
        tokio::task::spawn_blocking(move || cast_state.run_stop(host, port, device_id.as_deref()))
            .await
            .map_err(|err| internal(anyhow::anyhow!("cast task failed: {err}")))?
            .map_err(|err| {
                ApiError(
                    StatusCode::BAD_GATEWAY,
                    format!("Could not stop casting: {err:#}"),
                )
            })?;
    Ok(Json(json!({
        "ok": true,
        "note": note,
        "current": current_view(&state.cast.current()),
    })))
}

/// A QR target must be a local path: absolute, no authority
/// (`//host`), no backslashes or controls, bounded length, so
/// the path half of the QR can never leave this server. The
/// host half is the request's own Host (see `valid_host_header`).
fn valid_qr_path(path: &str) -> bool {
    path.starts_with('/')
        && !path.starts_with("//")
        && path.len() <= 200
        && !path
            .chars()
            .any(|c| c == '\\' || c.is_control() || c == ' ')
}

/// Host header values we are willing to echo into a QR code:
/// hostnames, IPv4, bracketed IPv6, optional port. Anything else
/// (spaces, slashes, userinfo tricks, malformed ports/labels) is
/// refused, and an IP literal must be a local address — screens
/// reach this server over the LAN, loopback or a tunnel, so a
/// public IP in Host is someone minting QRs for another address.
/// Hostnames are echoed as sent: a reverse proxy with a real
/// domain name is a documented deployment, and its name cannot
/// be told apart from a spoofed one here.
fn qr_host<'a>(
    version: axum::http::Version,
    uri: &'a axum::http::Uri,
    headers: &'a HeaderMap,
) -> Option<&'a str> {
    if version == axum::http::Version::HTTP_2 {
        uri.authority().map(|a| a.as_str())
    } else {
        headers
            .get(header::HOST)
            .and_then(|value| value.to_str().ok())
    }
    .filter(|host| valid_host_header(host))
}

fn valid_host_header(host: &str) -> bool {
    if host.is_empty() || host.len() > 255 {
        return false;
    }
    // Bracketed IPv6, with an optional :port after the bracket.
    if let Some(rest) = host.strip_prefix('[') {
        let Some((addr, tail)) = rest.split_once(']') else {
            return false;
        };
        return valid_port_suffix(tail)
            && addr
                .parse::<std::net::Ipv6Addr>()
                .is_ok_and(|ip| local_ipv6(&ip));
    }
    let (name, tail) = match host.split_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (host, None),
    };
    if tail.is_some_and(|port| !valid_port(port)) || name.is_empty() {
        return false;
    }
    // A dotted all-numeric name is an IPv4 literal (or a malformed
    // one a browser might still resolve as an address): it must
    // parse and be local. Same for a bare hex number, which
    // browsers also accept as an IPv4 address.
    if name.chars().all(|c| c.is_ascii_digit() || c == '.')
        || name
            .strip_prefix("0x")
            .is_some_and(|hex| !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit()))
    {
        return name
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| local_ipv4(&ip));
    }
    // Hostname: dot-separated labels of letters, digits, hyphens
    // and underscores (some LAN names use them), none empty or
    // starting/ending with a hyphen. A trailing dot (FQDN form)
    // is fine.
    let name = name.strip_suffix('.').unwrap_or(name);
    !name.is_empty()
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        })
}

fn valid_port(port: &str) -> bool {
    !port.is_empty()
        && port.chars().all(|c| c.is_ascii_digit())
        && port.parse::<u32>().is_ok_and(|p| (1..=65535).contains(&p))
}

fn valid_port_suffix(tail: &str) -> bool {
    tail.is_empty() || tail.strip_prefix(':').is_some_and(valid_port)
}

/// Addresses a screen can legitimately use to reach this server:
/// loopback, private, link-local, and the CGNAT range Tailscale
/// assigns from.
fn local_ipv4(ip: &std::net::Ipv4Addr) -> bool {
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || (ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]))
}

/// Loopback, unique-local (fc00::/7) and link-local (fe80::/10).
fn local_ipv6(ip: &std::net::Ipv6Addr) -> bool {
    ip.is_loopback()
        || (ip.segments()[0] & 0xfe00) == 0xfc00
        || (ip.segments()[0] & 0xffc0) == 0xfe80
}

/// GET /api/qr.svg?path=/tv[&scheme=http|https] — QR code (SVG)
/// for a local path on this host, as the requesting screen sees
/// it. The /tv kiosk passes its own scheme so the QR matches the
/// listener the TV used; without it, HTTPS wins when TLS is on.
pub async fn qr_svg(
    State(state): State<AppState>,
    request: axum::extract::OriginalUri,
    version: axum::http::Version,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let path = query.get("path").map(String::as_str).unwrap_or("/tv");
    if !valid_qr_path(path) {
        return Err(bad("path must be a local path like /tv"));
    }
    let scheme = match query.get("scheme").map(String::as_str) {
        Some("http") => "http",
        Some("https") => "https",
        Some(_) => return Err(bad("scheme must be http or https")),
        None if state.tls.is_some() => "https",
        None => "http",
    };
    let host = qr_host(version, &request.0, &headers)
        .ok_or_else(|| bad("missing or invalid Host header"))?;
    let url = format!("{scheme}://{host}{path}");
    let code = qrcode::QrCode::new(url.as_bytes())
        .map_err(|err| bad(format!("could not encode QR code: {err}")))?;
    let svg = code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(240, 240)
        .dark_color(qrcode::render::svg::Color("#111111"))
        .light_color(qrcode::render::svg::Color("#ffffff"))
        .build();
    Ok((
        [
            (header::CONTENT_TYPE, "image/svg+xml; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        svg,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cast_audio_is_opt_in_and_independent() {
        let audio_query = |v| serde_json::from_value::<CastStart>(v).map(|r| r.audio_query());
        assert_eq!(audio_query(json!({})).unwrap(), "");
        assert_eq!(audio_query(json!({"sound":true})).unwrap(), "?sound=1");
        assert_eq!(
            audio_query(json!({"sound":false,"voice":true})).unwrap(),
            "?voice=1"
        );
        assert_eq!(
            audio_query(json!({"sound":true,"voice":true})).unwrap(),
            "?sound=1&voice=1"
        );
        assert!(audio_query(json!({"voice":"yes"})).is_err());
    }

    #[test]
    fn qr_uses_http2_authority_and_http1_host() {
        use axum::http::Version;
        let uri = "https://clock.local:8443/api/qr.svg?path=/tv"
            .parse()
            .unwrap();
        let mut headers = HeaderMap::new();
        assert_eq!(
            qr_host(Version::HTTP_2, &uri, &headers),
            Some("clock.local:8443")
        );
        headers.insert(header::HOST, "other.local".parse().unwrap());
        assert_eq!(
            qr_host(Version::HTTP_2, &uri, &headers),
            Some("clock.local:8443")
        );
        assert_eq!(
            qr_host(Version::HTTP_11, &uri, &headers),
            Some("other.local")
        );
    }

    #[test]
    fn qr_path_validation() {
        assert!(valid_qr_path("/tv"));
        assert!(valid_qr_path("/clock/3"));
        assert!(valid_qr_path("/seat/3?x=1"));
        assert!(!valid_qr_path("https://example.com/"));
        assert!(!valid_qr_path("//example.com/"));
        assert!(!valid_qr_path("/\\example.com"));
        assert!(!valid_qr_path("/tv page"));
        assert!(!valid_qr_path(""));
        assert!(!valid_qr_path(&format!("/{}", "a".repeat(250))));
    }

    #[test]
    fn host_header_validation() {
        assert!(valid_host_header("192.168.1.10:3001"));
        assert!(valid_host_header("10.0.0.5"));
        assert!(valid_host_header("172.16.0.5:8443"));
        assert!(valid_host_header("100.64.1.2:3000")); // Tailscale CGNAT
        assert!(valid_host_header("pokerclock.local:3000"));
        assert!(valid_host_header("pokerclock"));
        assert!(valid_host_header("clock.example.com.")); // reverse proxy FQDN
        assert!(valid_host_header("[::1]:3000"));
        assert!(valid_host_header("[fd7a:115c:a1e0::1]:3000"));
        assert!(valid_host_header("[fe80::1]"));
        // Public IP literals are refused: no minting QRs for
        // arbitrary addresses through a spoofed Host.
        assert!(!valid_host_header("8.8.8.8"));
        assert!(!valid_host_header("8.8.8.8:3000"));
        assert!(!valid_host_header("203.0.113.7:3000"));
        assert!(!valid_host_header("[2606:4700:4700::1111]:8443"));
        assert!(!valid_host_header("999.1.1.1"));
        assert!(!valid_host_header("0x7f000001"));
        assert!(!valid_host_header("evil.com@192.168.1.10"));
        assert!(!valid_host_header("a b"));
        assert!(!valid_host_header("a/b"));
        assert!(!valid_host_header(""));
        assert!(!valid_host_header("a..b"));
        assert!(!valid_host_header("-bad.local"));
        assert!(!valid_host_header("bad-.local"));
        assert!(!valid_host_header("pokerclock.local:0"));
        assert!(!valid_host_header("pokerclock.local:99999"));
        assert!(!valid_host_header("pokerclock.local:80:90"));
        assert!(!valid_host_header("[::1]x"));
        assert!(!valid_host_header("::1"));
    }
}
