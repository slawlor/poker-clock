//! Casting the clock to a Chromecast / Google TV via DashCast.
//!
//! DashCast is a third-party Cast receiver app that displays an
//! arbitrary web page full-screen: launch it, then send it a
//! `LOAD` message with the URL on its custom namespace. That is
//! exactly what pychromecast's `DashCastController.load_url` does
//! (app id `APP_DASHCAST` in pychromecast's `config.py`, namespace
//! `urn:x-cast:com.madmod.dashcast`); this module speaks the same
//! CASTV2 protocol directly.
//!
//! Why hand-rolled instead of the `rust_cast` crate (0.21.0,
//! checked 2026-12-21)? It is maintained and supports launching
//! apps, but:
//!
//! - it depends on rustls with default features, which pulls in
//!   aws-lc-rs — the native build this project deliberately avoids
//!   (cmake/NASM on the cross builds; see Cargo.toml) — and feature
//!   unification would compile it into our rustls too;
//! - it sets no connect or read timeouts, so a device that drops
//!   off the LAN mid-launch hangs the caller forever;
//! - its only custom-namespace send is a broadcast to `"*"`, not
//!   addressed to the launched app's transport id the way
//!   pychromecast addresses DashCast.
//!
//! CASTV2 framing is small: TLS to port 8009, then
//! length-prefixed protobuf `CastMessage`s whose payloads are JSON.
//! We encode/decode just that one message shape by hand (fields
//! below) on the rustls+ring stack already in the tree, with
//! timeouts on every step.
//!
//! Trust: Cast devices present a Google-issued certificate whose
//! name does not match the LAN IP we dial, so chain/hostname
//! verification cannot work the usual way (pychromecast connects
//! unverified too). We still verify the TLS handshake signatures
//! with ring; we accept any certificate. The risk accepted is a
//! LAN attacker impersonating the TV and receiving the clock URL
//! (a public page) — the same posture as every other Cast sender
//! that is not Google's own SDK. Nothing secret is ever sent: the
//! URL is the public clock/kiosk page, and admin stays behind the
//! PIN on the host's own browser.
//!
//! State is in-memory only (current target, device cache, server
//! origin); nothing is persisted, so a restart simply forgets
//! what was casting. The receiver app itself keeps running on the
//! TV until stopped from here, from another sender, or by the
//! device's own idle timeout.
//!
//! Discovery answers are untrusted input: any LAN host can
//! advertise `_googlecast._tcp` with a friendly TXT name pointing
//! at an arbitrary address and port. Devices are therefore only
//! accepted at a private/LAN unicast address on the Cast port
//! (8009) — see `is_lan_unicast` — the picker always renders the
//! host:port next to the (spoofable) name, and two endpoints
//! claiming the same device id are both listed rather than the
//! first answer shadowing the rest. Start/stop re-validate the
//! endpoint before dialing, so no caller can point this module
//! at a public host.
//!
//! Cast operations are serialized and record their result in
//! `CastState` from inside the blocking task that performed
//! them (`run_start` / `run_stop`), never from the request
//! handler after an await: a request that times out at the HTTP
//! guard must not leave the server reporting "not casting"
//! while the TV is playing. Every phase of an operation also
//! runs against an overall deadline threaded into the socket
//! reads/writes, so a peer dripping one byte at a time cannot
//! pin a blocking thread past its budget.

use anyhow::{anyhow, Context, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// DashCast receiver app id (`APP_DASHCAST` in pychromecast's
/// `config.py`; also seen in Home Assistant / catt logs as
/// "Launching app 84912283" / `display_name: DashCast`).
pub const DASHCAST_APP_ID: &str = "84912283";
/// DashCast custom namespace (`DashCastController.APP_NAMESPACE`).
pub const DASHCAST_NAMESPACE: &str = "urn:x-cast:com.madmod.dashcast";

const SERVICE_TYPE: &str = "_googlecast._tcp.local.";
const NS_CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
const NS_HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
const NS_RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
const SENDER_ID: &str = "sender-0";
const RECEIVER_ID: &str = "receiver-0";

/// How long a discovery browse listens. Devices answer mDNS
/// queries in well under a second on a healthy LAN; longer just
/// makes the picker feel stuck.
pub const BROWSE_WINDOW: Duration = Duration::from_millis(1500);
/// Discovery results are reused for this long (the picker refresh
/// button bypasses it).
pub const CACHE_TTL: Duration = Duration::from_secs(20);

/// CASTV2 always listens on 8009 (pychromecast's default port;
/// every Chromecast / Google TV advertises it in the SRV record).
/// A discovery answer naming any other port is not a Cast device
/// we will dial.
pub const CAST_PORT: u16 = 8009;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const IO_TIMEOUT: Duration = Duration::from_secs(5);
/// Overall bound on the TLS handshake, however slowly the peer
/// drips its flight.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Launching a receiver app involves the device fetching it from
/// Google; give that step a generous but bounded wait.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(30);
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
/// Overall budget for one start (connect + handshake + status +
/// stop-wait + launch + sends). The phase timeouts above sum to
/// ~65s in the worst legitimate case; this caps the total even
/// when a peer drips bytes inside every phase.
const START_BUDGET: Duration = Duration::from_secs(75);
/// Overall budget for one stop (connect + handshake + status +
/// stop-wait + sends).
const STOP_BUDGET: Duration = Duration::from_secs(45);
/// Discovery caps: a hostile or broken LAN must not make the
/// picker (or memory) unbounded. Real homes have a handful of
/// Cast devices; TXT name/model/id are short strings.
const MAX_RESOLVED: usize = 256;
const MAX_DEVICES: usize = 64;
const MAX_TXT_CHARS: usize = 128;
/// Sanity cap on one CastMessage frame (status payloads are a few
/// KiB; anything near this is a broken or hostile peer).
const MAX_FRAME: usize = 1024 * 1024;

/// One discovered Cast device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CastDeviceInfo {
    /// Stable id the UI sends back: the TXT `id` (device UUID)
    /// when present, else the mDNS fullname. Never a raw host:
    /// start/stop resolve ids against discovery, so the API cannot
    /// be pointed at arbitrary LAN addresses.
    pub id: String,
    /// Friendly name (TXT `fn`), e.g. "Living Room TV".
    pub name: String,
    /// Model (TXT `md`), e.g. "Chromecast" / "Google TV Streamer".
    pub model: Option<String>,
    pub host: IpAddr,
    pub port: u16,
    /// Video-out capability from the TXT `ca` bitmask (bit 0).
    /// `None` when the device did not advertise it. Audio-only
    /// devices (speakers) report `Some(false)` and cannot show
    /// DashCast.
    pub video: Option<bool>,
}

/// What is currently casting, as far as this process knows.
#[derive(Debug, Clone)]
pub struct CurrentCast {
    pub device_id: String,
    pub device_name: String,
    pub host: IpAddr,
    pub port: u16,
    pub tournament_id: Option<i64>,
    pub url: String,
    pub started_at: i64,
}

/// How the TV reaches this server: scheme + bind + port of the
/// listener to advertise. Set by main once listeners are bound
/// (the plain-HTTP TV port when there is one — DashCast's receiver
/// page is HTTPS, and browsers block it loading an HTTPS page with
/// a self-signed cert far more often than plain HTTP; see the
/// manual's casting section on mixed content).
#[derive(Debug, Clone, Copy)]
pub struct ServerOrigin {
    pub https: bool,
    pub bind: IpAddr,
    pub port: u16,
}

#[derive(Default)]
struct CastInner {
    devices: Vec<CastDeviceInfo>,
    devices_at: Option<Instant>,
    current: Option<CurrentCast>,
    connection: Option<CastConnection>,
    origin: Option<ServerOrigin>,
}

/// Shared casting state, held by `AppState`.
#[derive(Default)]
pub struct CastState {
    inner: Mutex<CastInner>,
    /// Serializes start/stop operations. Held inside the
    /// blocking task for the whole operation, so a request
    /// future dropped at the HTTP guard cannot release it while
    /// the cast it started is still running — the next operation
    /// queues behind the real work, and state is recorded in
    /// the order operations actually complete.
    op_lock: Mutex<()>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl CastState {
    pub fn set_origin(&self, origin: ServerOrigin) {
        lock(&self.inner).origin = Some(origin);
    }

    pub fn origin(&self) -> Option<ServerOrigin> {
        lock(&self.inner).origin
    }

    pub fn current(&self) -> Option<CurrentCast> {
        lock(&self.inner).current.clone()
    }

    fn started(&self, current: CurrentCast, connection: CastConnection) {
        let mut inner = lock(&self.inner);
        inner.current = Some(current);
        inner.connection = Some(connection);
    }

    fn stopped(&self, device_id: Option<&str>) {
        let mut inner = lock(&self.inner);
        if inner.current.as_ref().map(|c| c.device_id.as_str()) == device_id {
            inner.connection = None;
            inner.current = None;
        }
    }

    /// Run one cast operation under the op lock. The operation
    /// records its own result in this state before returning,
    /// so callers must run this on a blocking thread that
    /// outlives the HTTP request (see module docs).
    fn run_op<T>(&self, op: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        let _guard = lock(&self.op_lock);
        op(self)
    }

    /// Start casting `url` to `device` and record it as current.
    /// Blocking; call from `spawn_blocking`. If a different
    /// device was casting, it is stopped (best effort) once the
    /// new cast is up, so the old TV is not orphaned playing a
    /// clock the server no longer reports. A failed start leaves
    /// the previous cast recorded and untouched.
    pub fn run_start(
        &self,
        device: &CastDeviceInfo,
        url: &str,
        tournament_id: Option<i64>,
    ) -> Result<CurrentCast> {
        self.run_op(|state| {
            let connection = start_cast(device, url)?;
            if let Some(old) = state.current() {
                if (old.host, old.port) != (device.host, device.port) {
                    if let Err(err) = stop_cast(old.host, old.port) {
                        tracing::warn!(
                            "cast: stopping previous device {} ({}): {err:#}",
                            old.device_name,
                            endpoint_text(old.host, old.port)
                        );
                    }
                }
            }
            let current = CurrentCast {
                device_id: device.id.clone(),
                device_name: device.name.clone(),
                host: device.host,
                port: device.port,
                tournament_id,
                url: url.to_string(),
                started_at: epoch_secs(),
            };
            state.started(current.clone(), connection);
            Ok(current)
        })
    }

    /// Stop casting on `host:port` and clear the recorded
    /// current cast if it was that device. Blocking; call from
    /// `spawn_blocking`.
    pub fn run_stop(&self, host: IpAddr, port: u16, device_id: Option<&str>) -> Result<String> {
        self.run_op(|state| {
            let note = stop_cast(host, port)?;
            state.stopped(device_id);
            Ok(note)
        })
    }

    /// Cached devices when fresh enough, else `None` (browse).
    pub fn cached_devices(&self) -> Option<Vec<CastDeviceInfo>> {
        let inner = lock(&self.inner);
        match inner.devices_at {
            Some(at) if at.elapsed() < CACHE_TTL => Some(inner.devices.clone()),
            _ => None,
        }
    }

    pub fn store_devices(&self, devices: Vec<CastDeviceInfo>) {
        let mut inner = lock(&self.inner);
        inner.devices = devices;
        inner.devices_at = Some(Instant::now());
    }

    /// Resolve a UI-supplied device id against the last discovery
    /// (fresh or stale — a device seen a minute ago is still the
    /// right target; the connect step reports if it is gone).
    pub fn device_by_id(&self, id: &str) -> Option<CastDeviceInfo> {
        lock(&self.inner)
            .devices
            .iter()
            .find(|d| d.id == id)
            .cloned()
    }
}

fn epoch_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `192.168.1.50:8009` / `[fd00::5]:8009` for display and errors.
fn endpoint_text(host: IpAddr, port: u16) -> String {
    match host {
        IpAddr::V6(_) => format!("[{host}]:{port}"),
        IpAddr::V4(_) => format!("{host}:{port}"),
    }
}

/// Is this an address a Cast device on the local network can
/// legitimately have? mDNS answers are attacker-controlled, so
/// discovery and dialing accept only private/LAN unicast:
///
/// - IPv4: RFC 1918 private (10/8, 172.16/12, 192.168/16) and
///   link-local (169.254/16, a device that failed DHCP but is
///   still on the wire). Public, CGNAT (100.64/10), multicast,
///   broadcast, loopback, documentation and benchmarking ranges
///   are all rejected.
/// - IPv6: unique-local (fc00::/7), plus IPv4-mapped forms of
///   the IPv4 ranges above. Global addresses are rejected (not
///   LAN), and link-local (fe80::/10) is rejected because the
///   scope id needed to dial it is not retained — a device
///   reachable only that way could never connect anyway.
pub fn is_lan_unicast(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_lan_unicast(IpAddr::V4(v4)),
            None => v6.is_unique_local(),
        },
    }
}

/// The endpoint policy every dial must pass, checked at
/// discovery time and again in `start_cast` / `stop_cast` so a
/// spoofed or stale record can never point the TLS client at an
/// arbitrary host:port.
fn validate_cast_endpoint(host: IpAddr, port: u16) -> Result<()> {
    if port != CAST_PORT {
        return Err(anyhow!(
            "refusing to cast to {}: Cast devices listen on port {CAST_PORT}",
            endpoint_text(host, port)
        ));
    }
    if !is_lan_unicast(host) {
        return Err(anyhow!(
            "refusing to cast to {}: not a private/LAN address \
             (a spoofed discovery answer cannot point casting at \
             a public host)",
            endpoint_text(host, port)
        ));
    }
    Ok(())
}

/// Truncate an untrusted TXT/fullname string for display and id
/// use, on a char boundary.
fn cap_txt(value: &str) -> String {
    value.chars().take(MAX_TXT_CHARS).collect()
}

/// Build a device record from mDNS TXT properties. Pure so the
/// parsing rules are unit-testable without a LAN. `txt` carries
/// the keys we care about (`fn`, `md`, `id`, `ca`); missing keys
/// degrade gracefully (instance name, no model, fullname id,
/// unknown video capability). Name/model/id are capped: they are
/// attacker-controlled strings rendered in the picker.
pub fn device_from_txt(
    fullname: &str,
    host: IpAddr,
    port: u16,
    txt: &HashMap<String, String>,
) -> CastDeviceInfo {
    let name = cap_txt(
        &txt.get("fn")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| instance_name(fullname)),
    );
    let id = cap_txt(
        txt.get("id")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(fullname),
    );
    let model = txt
        .get("md")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(cap_txt);
    // `ca` is a decimal capability bitmask; bit 0 = video out,
    // bit 2 = audio out. Speakers advertise audio only.
    let video = txt
        .get("ca")
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(|ca| ca & 1 != 0);
    CastDeviceInfo {
        id,
        name,
        model,
        host,
        port,
        video,
    }
}

/// "Living Room TV._googlecast._tcp.local." -> "Living Room TV"
/// (mDNS escapes dots in the instance label as `\.`).
fn instance_name(fullname: &str) -> String {
    let suffix = format!(".{SERVICE_TYPE}");
    let instance = fullname.strip_suffix(&suffix).unwrap_or(fullname);
    let unescaped = instance.replace("\\.", ".").replace("\\\\", "\\");
    if unescaped.trim().is_empty() {
        "Cast device".to_string()
    } else {
        unescaped
    }
}

/// Collapse discovery answers into picker entries. Pure so the
/// rules are unit-testable without a LAN.
///
/// Answers are grouped by device id. Within a group, IPv6
/// answers are dropped when an IPv4 answer exists (IPv4 is the
/// family the rest of the LAN tooling assumes), and exact
/// endpoint duplicates collapse — but distinct endpoints
/// claiming the same id are all kept, with the endpoint
/// suffixed onto the id so each stays individually selectable.
/// That is the anti-shadowing rule: a spoofed answer racing the
/// real TV cannot silently replace it in the picker; both show,
/// with their host:port, and the host picks. A lone endpoint
/// keeps its bare id. Sorted by friendly name, then endpoint,
/// and capped at `MAX_DEVICES`.
fn dedupe_devices(resolved: Vec<CastDeviceInfo>) -> Vec<CastDeviceInfo> {
    let mut groups: Vec<Vec<CastDeviceInfo>> = Vec::new();
    for device in resolved {
        match groups.iter_mut().find(|g| g[0].id == device.id) {
            Some(group) => group.push(device),
            None => groups.push(vec![device]),
        }
    }
    let mut devices = Vec::new();
    for mut group in groups {
        if group.iter().any(|d| d.host.is_ipv4()) {
            group.retain(|d| d.host.is_ipv4());
        }
        group.sort_by_key(|d| (d.host, d.port));
        group.dedup_by_key(|d| (d.host, d.port));
        if group.len() > 1 {
            for device in &mut group {
                device.id = format!("{}@{}", device.id, endpoint_text(device.host, device.port));
            }
        }
        devices.extend(group);
    }
    devices.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| (a.host, a.port).cmp(&(b.host, b.port)))
            .then_with(|| a.id.cmp(&b.id))
    });
    devices.truncate(MAX_DEVICES);
    devices
}

/// Browse `_googlecast._tcp` for `window` and return what
/// resolved and passed endpoint validation (private/LAN unicast
/// on the Cast port — spoofed answers naming public hosts or
/// other ports are dropped), deduplicated by
/// `dedupe_devices`. Blocking: call from `spawn_blocking`.
/// Multicast failure is not an error here — an empty list is the
/// graceful answer the picker renders as "no devices found".
pub fn discover(window: Duration) -> Vec<CastDeviceInfo> {
    let daemon = match mdns_sd::ServiceDaemon::new() {
        Ok(daemon) => daemon,
        Err(err) => {
            tracing::warn!("cast discovery: mDNS daemon failed: {err}");
            return Vec::new();
        }
    };
    let receiver = match daemon.browse(SERVICE_TYPE) {
        Ok(receiver) => receiver,
        Err(err) => {
            tracing::warn!("cast discovery: browse failed: {err}");
            let _ = daemon.shutdown();
            return Vec::new();
        }
    };
    let deadline = Instant::now() + window;
    let mut found: Vec<CastDeviceInfo> = Vec::new();
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        match receiver.recv_timeout(remaining) {
            Ok(mdns_sd::ServiceEvent::ServiceResolved(resolved)) => {
                if found.len() >= MAX_RESOLVED {
                    continue;
                }
                // SRV port and addresses are attacker-controlled:
                // only the Cast port at a private/LAN address is
                // ever listed (or dialed).
                if resolved.port != CAST_PORT {
                    tracing::debug!(
                        "cast discovery: ignoring {} on non-Cast port {}",
                        resolved.fullname,
                        resolved.port
                    );
                    continue;
                }
                let Some(host) = pick_address(&resolved) else {
                    tracing::debug!(
                        "cast discovery: ignoring {} with no private/LAN address",
                        resolved.fullname
                    );
                    continue;
                };
                let mut txt = HashMap::new();
                for key in ["fn", "md", "id", "ca"] {
                    if let Some(value) = resolved.get_property_val_str(key) {
                        txt.insert(key.to_string(), value.to_string());
                    }
                }
                found.push(device_from_txt(
                    &resolved.fullname,
                    host,
                    resolved.port,
                    &txt,
                ));
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = daemon.stop_browse(SERVICE_TYPE);
    let _ = daemon.shutdown();
    dedupe_devices(found)
}

/// Pick the address to dial from one resolved service: the
/// lowest private/LAN IPv4 if any, else the lowest LAN IPv6.
/// Non-LAN addresses (public, multicast, loopback, …) are never
/// picked, even when they are all the answer offers.
fn pick_address(resolved: &mdns_sd::ResolvedService) -> Option<IpAddr> {
    let mut v4: Vec<IpAddr> = resolved
        .get_addresses_v4()
        .into_iter()
        .map(IpAddr::V4)
        .filter(|ip| is_lan_unicast(*ip))
        .collect();
    v4.sort();
    if let Some(ip) = v4.into_iter().next() {
        return Some(ip);
    }
    let mut v6: Vec<IpAddr> = resolved
        .get_addresses()
        .iter()
        .map(|scoped| scoped.to_ip_addr())
        .filter(|ip| ip.is_ipv6() && is_lan_unicast(*ip))
        // Normalize IPv4-mapped forms so the picker and the
        // dialer see the plain IPv4 address.
        .map(|ip| match ip {
            IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
            v4 => v4,
        })
        .collect();
    v6.sort();
    v6.into_iter().next()
}

/// The URL the TV loads for `path` (e.g. `/clock/3`, `/tv`).
/// Host resolution: a specific bind address is used as-is (a
/// loopback bind is an error — the TV cannot reach it); an
/// unspecified bind picks the LAN address on the device's subnet
/// when one is known, else the usual outbound-interface address.
/// `cache_buster` (epoch secs) defeats DashCast/browser caching
/// of a previous cast of the same page.
pub fn clock_url(
    origin: ServerOrigin,
    device_host: IpAddr,
    path: &str,
    cache_buster: i64,
) -> Result<String> {
    let host = if origin.bind.is_loopback() {
        return Err(anyhow!(
            "the server is bound to loopback ({}), so a TV cannot reach it; \
             bind a LAN address (the default 0.0.0.0) to cast",
            origin.bind
        ));
    } else if origin.bind.is_unspecified() {
        pick_lan_ip(device_host).ok_or_else(|| {
            anyhow!(
                "could not determine this machine's LAN address to give the TV; \
                 check the network connection"
            )
        })?
    } else {
        origin.bind
    };
    let scheme = if origin.https { "https" } else { "http" };
    let host_text = match host {
        IpAddr::V6(_) => format!("[{host}]"),
        IpAddr::V4(_) => host.to_string(),
    };
    let separator = if path.contains('?') { '&' } else { '?' };
    Ok(format!(
        "{scheme}://{host_text}:{}{path}{separator}cast={cache_buster}",
        origin.port
    ))
}

fn pick_lan_ip(device_host: IpAddr) -> Option<IpAddr> {
    let candidates = crate::tls::lan_ips();
    // Same /24 as the device wins (multi-homed hosts, VPNs).
    if let IpAddr::V4(device) = device_host {
        let prefix = &device.octets()[..3];
        if let Some(ip) = candidates.iter().find(|ip| match ip {
            IpAddr::V4(candidate) => &candidate.octets()[..3] == prefix,
            IpAddr::V6(_) => false,
        }) {
            return Some(*ip);
        }
    }
    candidates.into_iter().next()
}

/// DashCast `LOAD` payload, exactly as pychromecast's
/// `DashCastController.load_url(url, force=True)` sends it.
/// `force` makes the receiver navigate its top frame instead of
/// iframing (which our pages' framing headers would refuse).
pub fn load_url_message(url: &str) -> Value {
    json!({ "type": "LOAD", "url": url, "force": true })
}

fn launch_message(request_id: u32) -> Value {
    json!({
        "type": "LAUNCH",
        "appId": DASHCAST_APP_ID,
        "requestId": request_id,
        "language": "en",
        "launchedFromCloud": false,
    })
}

fn stop_message(request_id: u32, session_id: &str) -> Value {
    json!({
        "type": "STOP",
        "sessionId": session_id,
        "requestId": request_id,
    })
}

fn get_status_message(request_id: u32) -> Value {
    json!({ "type": "GET_STATUS", "requestId": request_id })
}

fn connect_message() -> Value {
    json!({
        "type": "CONNECT",
        "origin": {},
        "userAgent": concat!("poker-clock/", env!("CARGO_PKG_VERSION")),
    })
}

/// Dropping the active target interrupts the heartbeat worker immediately.
/// Closing this socket never sends STOP to another receiver application.
pub struct CastConnection(TcpStream);

impl Drop for CastConnection {
    fn drop(&mut self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

/// Launch DashCast on `device` and point it at `url`. A DashCast
/// session already running is stopped first (close + relaunch):
/// re-sending LOAD to a live receiver is the known flaky path —
/// it can keep showing the previous page — while a fresh launch
/// reliably loads. Blocking; call from `spawn_blocking`.
pub fn start_cast(device: &CastDeviceInfo, url: &str) -> Result<CastConnection> {
    validate_cast_endpoint(device.host, device.port)?;
    let mut session = CastSession::connect(device.host, device.port).with_context(|| {
        format!(
            "connecting to {} ({})",
            device.name,
            endpoint_text(device.host, device.port)
        )
    })?;
    session.set_op_deadline(Instant::now() + START_BUDGET);
    session
        .send(NS_CONNECTION, RECEIVER_ID, &connect_message())
        .context("opening the Cast connection")?;

    // Close any DashCast session already running (re-cast).
    if let Some(existing) = session.receiver_status(STOP_TIMEOUT)? {
        if let Some(app) = find_dashcast(&existing) {
            if let Some(session_id) = app.get("sessionId").and_then(Value::as_str) {
                let request_id = session.next_request_id();
                session.send(
                    NS_RECEIVER,
                    RECEIVER_ID,
                    &stop_message(request_id, session_id),
                )?;
                // Wait until it is gone (or the wait expires —
                // launching over a dying session still works, the
                // device replaces it).
                let _ =
                    session.wait_for_status(STOP_TIMEOUT, |status| find_dashcast(status).is_none());
            }
        }
    }

    let request_id = session.next_request_id();
    session
        .send(NS_RECEIVER, RECEIVER_ID, &launch_message(request_id))
        .context("launching DashCast")?;
    let status = session
        .wait_for_status(LAUNCH_TIMEOUT, |status| {
            find_dashcast(status)
                .and_then(|app| app.get("transportId"))
                .and_then(Value::as_str)
                .is_some()
        })
        .context("waiting for DashCast to launch")?;
    let transport_id = find_dashcast(&status)
        .and_then(|app| app.get("transportId"))
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("DashCast launched without a transport id"))?
        .to_string();

    // DashCast is up; the final sends get a fresh per-write
    // bound rather than whatever is left of the start budget —
    // failing here would strand a launched receiver with no URL.
    session.set_op_deadline(Instant::now() + IO_TIMEOUT);
    session
        .send(NS_CONNECTION, &transport_id, &connect_message())
        .context("connecting to the DashCast session")?;
    session
        .send(DASHCAST_NAMESPACE, &transport_id, &load_url_message(url))
        .context("sending the clock URL to DashCast")?;
    // Remain a connected sender for receivers that idle after the last
    // sender disconnects. This socket is independent of the clock WebSocket.
    let connection = CastConnection(session.stream.sock.tcp.try_clone()?);
    std::thread::Builder::new()
        .name("cast-heartbeat".into())
        .spawn(move || {
            if let Err(err) = session.keep_alive(&transport_id) {
                tracing::debug!("Cast sender disconnected: {err:#}");
            }
            let _ = session.stream.sock.tcp.shutdown(std::net::Shutdown::Both);
        })?;
    Ok(connection)
}

/// Stop DashCast on the device at `host:port`. A device that is
/// unreachable or not running DashCast is already in the desired
/// state, so those are successes with a note, not errors. An
/// endpoint that fails validation is an error, never a dial.
pub fn stop_cast(host: IpAddr, port: u16) -> Result<String> {
    validate_cast_endpoint(host, port)?;
    let mut session = match CastSession::connect(host, port) {
        Ok(session) => session,
        Err(err) => {
            return Ok(format!(
                "device unreachable ({err:#}); nothing to stop from here"
            ));
        }
    };
    session.set_op_deadline(Instant::now() + STOP_BUDGET);
    session.send(NS_CONNECTION, RECEIVER_ID, &connect_message())?;
    let Some(status) = session.receiver_status(STOP_TIMEOUT)? else {
        return Ok("device did not report a status; nothing stopped".into());
    };
    let Some(session_id) = find_dashcast(&status)
        .and_then(|app| app.get("sessionId"))
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return Ok("DashCast was not running on that device".into());
    };
    let request_id = session.next_request_id();
    session.send(
        NS_RECEIVER,
        RECEIVER_ID,
        &stop_message(request_id, &session_id),
    )?;
    let _ = session.wait_for_status(STOP_TIMEOUT, |status| find_dashcast(status).is_none());
    Ok("stopped".into())
}

fn find_dashcast(status: &Value) -> Option<&Value> {
    status
        .get("status")?
        .get("applications")?
        .as_array()?
        .iter()
        .find(|app| app.get("appId").and_then(Value::as_str) == Some(DASHCAST_APP_ID))
}

// ---------------------------------------------------------------------------
// CASTV2 wire format: 4-byte big-endian length + protobuf CastMessage.
// CastMessage fields (cast_channel.proto):
//   1 protocol_version (varint, 0 = CASTV2_1_0)
//   2 source_id (string)
//   3 destination_id (string)
//   4 namespace (string)
//   5 payload_type (varint, 0 = STRING)
//   6 payload_utf8 (string)
//   7 payload_binary (bytes, unused here)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct CastMessage {
    source: String,
    destination: String,
    namespace: String,
    payload: String,
}

fn encode_varint(mut value: u64, out: &mut Vec<u8>) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn encode_field_string(field: u64, value: &str, out: &mut Vec<u8>) {
    encode_varint((field << 3) | 2, out);
    encode_varint(value.len() as u64, out);
    out.extend_from_slice(value.as_bytes());
}

fn encode_message(message: &CastMessage) -> Vec<u8> {
    let mut body = Vec::new();
    encode_varint(1 << 3, &mut body); // protocol_version = 0
    encode_varint(0, &mut body);
    encode_field_string(2, &message.source, &mut body);
    encode_field_string(3, &message.destination, &mut body);
    encode_field_string(4, &message.namespace, &mut body);
    encode_varint(5 << 3, &mut body); // payload_type = STRING (0)
    encode_varint(0, &mut body);
    encode_field_string(6, &message.payload, &mut body);
    let mut framed = Vec::with_capacity(4 + body.len());
    framed.extend_from_slice(&(body.len() as u32).to_be_bytes());
    framed.extend_from_slice(&body);
    framed
}

fn decode_varint(bytes: &[u8], pos: &mut usize) -> Result<u64> {
    let mut value: u64 = 0;
    let mut shift = 0;
    loop {
        let byte = *bytes
            .get(*pos)
            .ok_or_else(|| anyhow!("truncated CastMessage"))?;
        *pos += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
        shift += 7;
        if shift >= 64 {
            return Err(anyhow!("oversized varint in CastMessage"));
        }
    }
}

/// Decode one CastMessage body (no length prefix). Unknown fields
/// are skipped by wire type, so device-side additions never break
/// parsing; binary payloads are surfaced as empty (we only ever
/// consume JSON status/heartbeat traffic).
fn decode_message(bytes: &[u8]) -> Result<CastMessage> {
    let mut message = CastMessage {
        source: String::new(),
        destination: String::new(),
        namespace: String::new(),
        payload: String::new(),
    };
    let mut pos = 0;
    while pos < bytes.len() {
        let tag = decode_varint(bytes, &mut pos)?;
        let (field, wire) = (tag >> 3, tag & 7);
        match wire {
            0 => {
                decode_varint(bytes, &mut pos)?;
            }
            2 => {
                let len = decode_varint(bytes, &mut pos)? as usize;
                let end = pos
                    .checked_add(len)
                    .filter(|end| *end <= bytes.len())
                    .ok_or_else(|| anyhow!("truncated CastMessage field"))?;
                let value = &bytes[pos..end];
                pos = end;
                let text = || String::from_utf8_lossy(value).into_owned();
                match field {
                    2 => message.source = text(),
                    3 => message.destination = text(),
                    4 => message.namespace = text(),
                    6 => message.payload = text(),
                    _ => {}
                }
            }
            1 => pos = pos.saturating_add(8).min(bytes.len()),
            5 => pos = pos.saturating_add(4).min(bytes.len()),
            other => return Err(anyhow!("unsupported wire type {other} in CastMessage")),
        }
    }
    Ok(message)
}

/// Accept-any-certificate verifier (see module docs): handshake
/// signatures are still checked with ring, so the peer must hold
/// the private key for whatever certificate it presents.
#[derive(Debug)]
struct AcceptAnyCert(Arc<rustls::crypto::CryptoProvider>);

// Some receivers use X.509 v1, which webpki rejects as a TLS end-entity
// certificate. Its trust-anchor parser understands v1. Use it only to
// extract the key, never to add trust or skip the handshake signature.
fn legacy_cast_key(
    cert: &rustls::pki_types::CertificateDer<'_>,
    error: &rustls::Error,
) -> Option<rustls::pki_types::SubjectPublicKeyInfoDer<'static>> {
    let rustls::Error::InvalidCertificate(rustls::CertificateError::Other(other)) = error else {
        return None;
    };
    if !matches!(
        other.0.downcast_ref::<webpki::Error>(),
        Some(webpki::Error::UnsupportedCertVersion)
    ) {
        return None;
    }
    let anchor = webpki::anchor_from_trusted_cert(cert).ok()?;
    Some(webpki::spki_for_anchor(&anchor))
}

impl rustls::client::danger::ServerCertVerifier for AcceptAnyCert {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> std::result::Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.0.signature_verification_algorithms;
        rustls::crypto::verify_tls12_signature(message, cert, dss, algorithms).or_else(|err| {
            let spki = legacy_cast_key(cert, &err).ok_or(err)?;
            let key = webpki::RawPublicKeyEntity::try_from(&spki)
                .map_err(|_| rustls::CertificateError::BadEncoding)?;
            // TLS 1.2 can map one advertised scheme to multiple key types.
            let candidates = algorithms
                .mapping
                .iter()
                .find(|(scheme, _)| *scheme == dss.scheme);
            if let Some((_, candidates)) = candidates {
                for algorithm in *candidates {
                    if key
                        .verify_signature(*algorithm, message, dss.signature())
                        .is_ok()
                    {
                        return Ok(rustls::client::danger::HandshakeSignatureValid::assertion());
                    }
                }
            }
            Err(rustls::CertificateError::BadSignature.into())
        })
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.0.signature_verification_algorithms;
        rustls::crypto::verify_tls13_signature(message, cert, dss, algorithms).or_else(|err| {
            let spki = legacy_cast_key(cert, &err).ok_or(err)?;
            rustls::crypto::verify_tls13_signature_with_raw_key(message, &spki, dss, algorithms)
        })
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// TCP transport enforcing an overall deadline on every read
/// and write. Per-read socket timeouts alone reset on each
/// byte, so a peer dripping one byte per interval could keep
/// `read_exact` (or rustls's `prepare_read` loop, or the TLS
/// handshake) alive forever and pin a blocking thread. Here
/// each underlying read/write gets `min(IO_TIMEOUT, remaining
/// to deadline)` and fails with `TimedOut` once the deadline
/// passes, however the bytes are paced. With no deadline set,
/// the plain per-operation `IO_TIMEOUT` applies.
struct DeadlineStream {
    tcp: TcpStream,
    deadline: Option<Instant>,
}

impl DeadlineStream {
    fn arm(&self, read: bool) -> std::io::Result<()> {
        let timeout = match self.deadline {
            Some(deadline) => {
                let remaining = deadline
                    .checked_duration_since(Instant::now())
                    .filter(|r| !r.is_zero())
                    .ok_or_else(|| {
                        std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            "cast operation deadline exceeded",
                        )
                    })?;
                remaining.min(IO_TIMEOUT)
            }
            None => IO_TIMEOUT,
        };
        if read {
            self.tcp.set_read_timeout(Some(timeout))
        } else {
            self.tcp.set_write_timeout(Some(timeout))
        }
    }
}

impl Read for DeadlineStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.arm(true)?;
        self.tcp.read(buf)
    }
}

impl Write for DeadlineStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.arm(false)?;
        self.tcp.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.tcp.flush()
    }
}

struct CastSession {
    stream: rustls::StreamOwned<rustls::ClientConnection, DeadlineStream>,
    request_id: u32,
    /// Overall budget for the operation in progress; caps every
    /// phase wait and is threaded into the transport.
    op_deadline: Option<Instant>,
}

impl CastSession {
    fn connect(host: IpAddr, port: u16) -> Result<Self> {
        Self::connect_by(host, port, Instant::now() + HANDSHAKE_TIMEOUT)
    }

    /// Connect and complete the TLS handshake by `deadline`,
    /// however slowly the peer drips its flight.
    fn connect_by(host: IpAddr, port: u16, deadline: Instant) -> Result<Self> {
        #[allow(deprecated)] // ring provider, same as tls.rs
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .context("building the Cast TLS configuration")?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAnyCert(provider)))
            .with_no_client_auth();
        let server_name = rustls::pki_types::ServerName::IpAddress(host.into());
        let connection = rustls::ClientConnection::new(Arc::new(config), server_name)
            .context("building the Cast TLS connection")?;
        let tcp = TcpStream::connect_timeout(&SocketAddr::new(host, port), CONNECT_TIMEOUT)
            .with_context(|| format!("TCP connect to {}", endpoint_text(host, port)))?;
        tcp.set_nodelay(true).ok();
        let mut stream = rustls::StreamOwned::new(
            connection,
            DeadlineStream {
                tcp,
                deadline: Some(deadline),
            },
        );
        // Drive the handshake now so TLS failures surface as
        // connect errors, not mid-protocol surprises. The
        // transport deadline bounds the whole flight.
        stream
            .conn
            .complete_io(&mut stream.sock)
            .context("TLS handshake with the Cast device")?;
        stream.sock.deadline = None;
        Ok(Self {
            stream,
            request_id: 0,
            op_deadline: None,
        })
    }

    fn set_op_deadline(&mut self, deadline: Instant) {
        self.op_deadline = Some(deadline);
        self.stream.sock.deadline = Some(deadline);
    }

    fn next_request_id(&mut self) -> u32 {
        self.request_id += 1;
        self.request_id
    }

    fn send(&mut self, namespace: &str, destination: &str, payload: &Value) -> Result<()> {
        let message = CastMessage {
            source: SENDER_ID.to_string(),
            destination: destination.to_string(),
            namespace: namespace.to_string(),
            payload: payload.to_string(),
        };
        self.stream
            .write_all(&encode_message(&message))
            .context("writing to the Cast device")?;
        self.stream.flush().context("writing to the Cast device")
    }

    fn receive(&mut self) -> Result<CastMessage> {
        let mut header = [0u8; 4];
        self.stream
            .read_exact(&mut header)
            .context("reading from the Cast device")?;
        let len = u32::from_be_bytes(header) as usize;
        if len > MAX_FRAME {
            return Err(anyhow!("Cast device sent an oversized frame ({len} bytes)"));
        }
        let mut body = vec![0u8; len];
        self.stream
            .read_exact(&mut body)
            .context("reading from the Cast device")?;
        decode_message(&body)
    }

    fn keep_alive(&mut self, transport: &str) -> Result<()> {
        let mut next_ping = Instant::now();
        let mut last_reply = Instant::now();
        loop {
            if last_reply.elapsed() >= Duration::from_secs(30) {
                return Err(anyhow!("Cast heartbeat timed out"));
            }
            // Bound every read/write by the heartbeat deadline:
            // a peer dripping a partial frame must not keep this
            // thread (or the recorded cast) alive past it. The
            // per-read IO_TIMEOUT cap still wakes the loop to
            // send the next PING.
            self.stream.sock.deadline = Some(last_reply + Duration::from_secs(30));
            if Instant::now() >= next_ping {
                self.send(NS_HEARTBEAT, RECEIVER_ID, &json!({"type":"PING"}))?;
                next_ping = Instant::now() + Duration::from_secs(5);
            }
            let message = match self.receive() {
                Ok(message) => message,
                Err(err) if is_timeout(&err) => continue,
                Err(err) => return Err(err),
            };
            let Ok(payload) = serde_json::from_str::<Value>(&message.payload) else {
                continue;
            };
            match (message.namespace.as_str(), payload["type"].as_str()) {
                (NS_HEARTBEAT, Some("PING")) => {
                    last_reply = Instant::now();
                    self.send(NS_HEARTBEAT, RECEIVER_ID, &json!({"type":"PONG"}))?;
                }
                (NS_HEARTBEAT, Some("PONG")) => last_reply = Instant::now(),
                (NS_CONNECTION, Some("CLOSE")) => return Ok(()),
                (NS_RECEIVER, Some("RECEIVER_STATUS"))
                    if find_dashcast(&payload).and_then(|app| app["transportId"].as_str())
                        != Some(transport) =>
                {
                    return Ok(())
                }
                _ => {}
            }
        }
    }

    /// Read messages until the phase deadline (the earlier of
    /// `timeout` from now and the operation budget), answering
    /// heartbeat PINGs, and return the first receiver-namespace
    /// payload `accept` approves. LAUNCH_ERROR is surfaced
    /// immediately. The deadline is threaded into the transport,
    /// so a frame dripped byte-by-byte still ends at the
    /// deadline instead of resetting a per-read timeout.
    fn wait_for_status(
        &mut self,
        timeout: Duration,
        accept: impl Fn(&Value) -> bool,
    ) -> Result<Value> {
        let deadline = match self.op_deadline {
            Some(op) => op.min(Instant::now() + timeout),
            None => Instant::now() + timeout,
        };
        self.stream.sock.deadline = Some(deadline);
        let result = self.wait_for_status_by(deadline, timeout, accept);
        self.stream.sock.deadline = self.op_deadline;
        result
    }

    fn wait_for_status_by(
        &mut self,
        deadline: Instant,
        timeout: Duration,
        accept: impl Fn(&Value) -> bool,
    ) -> Result<Value> {
        loop {
            if Instant::now() >= deadline {
                return Err(anyhow!(
                    "timed out after {}s waiting for the Cast device",
                    timeout.as_secs()
                ));
            }
            let message = match self.receive() {
                Ok(message) => message,
                // Read timeouts are the loop's clock tick, not a
                // failure, until the overall deadline passes.
                Err(err) if is_timeout(&err) => continue,
                Err(err) => return Err(err),
            };
            if message.namespace == NS_HEARTBEAT {
                if message.payload.contains("\"PING\"") {
                    let _ = self.send(NS_HEARTBEAT, RECEIVER_ID, &json!({ "type": "PONG" }));
                }
                continue;
            }
            if message.namespace != NS_RECEIVER {
                continue;
            }
            let Ok(payload) = serde_json::from_str::<Value>(&message.payload) else {
                continue;
            };
            match payload.get("type").and_then(Value::as_str) {
                Some("LAUNCH_ERROR") => {
                    let reason = payload
                        .get("reason")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown reason");
                    return Err(anyhow!("the device refused to launch DashCast ({reason})"));
                }
                Some("RECEIVER_STATUS") if accept(&payload) => return Ok(payload),
                _ => {}
            }
        }
    }

    /// Current receiver status, or `None` if the device does not
    /// answer in time (some devices only speak when spoken to
    /// twice; the launch path does not depend on this).
    fn receiver_status(&mut self, timeout: Duration) -> Result<Option<Value>> {
        let request_id = self.next_request_id();
        self.send(NS_RECEIVER, RECEIVER_ID, &get_status_message(request_id))?;
        match self.wait_for_status(timeout, |_| true) {
            Ok(status) => Ok(Some(status)),
            Err(err) if err.to_string().contains("timed out") => Ok(None),
            Err(err) => Err(err),
        }
    }
}

fn is_timeout(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        cause.downcast_ref::<std::io::Error>().is_some_and(|io| {
            matches!(
                io.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            )
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Build a v1 test certificate from rcgen's v3 fields. Version is
    // implicit and there are no extensions. No private key fixture.
    fn v1_certificate(key: &rcgen::KeyPair) -> rustls::pki_types::CertificateDer<'static> {
        use rcgen::SigningKey;
        let cert = rcgen::CertificateParams::default()
            .self_signed(key)
            .unwrap();
        let outer =
            yasna::parse_der(cert.der(), |r| r.collect_sequence_of(|r| r.read_der())).unwrap();
        let fields =
            yasna::parse_der(&outer[0], |r| r.collect_sequence_of(|r| r.read_der())).unwrap();
        let tbs = yasna::construct_der(|w| {
            w.write_sequence(|seq| {
                // Serial number through SubjectPublicKeyInfo.
                for field in &fields[1..=6] {
                    seq.next().write_der(field);
                }
            })
        });
        let signature = key.sign(&tbs).unwrap();
        yasna::construct_der(|w| {
            w.write_sequence(|seq| {
                seq.next().write_der(&tbs);
                seq.next().write_der(&outer[1]);
                seq.next()
                    .write_bitvec_bytes(&signature, signature.len() * 8);
            })
        })
        .into()
    }

    #[test]
    #[allow(deprecated)]
    fn cast_v1_handshake_requires_matching_key() {
        use rustls::pki_types::PrivatePkcs8KeyDer;
        use rustls::sign::{CertifiedKey, SingleCertAndKey};
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = v1_certificate(&key);
        assert!(matches!(
            webpki::EndEntityCert::try_from(&cert),
            Err(webpki::Error::UnsupportedCertVersion)
        ));
        for version in [&rustls::version::TLS12, &rustls::version::TLS13] {
            for matches in [true, false] {
                let provider = Arc::new(rustls::crypto::ring::default_provider());
                let signer = if matches {
                    key.serialize_der()
                } else {
                    rcgen::KeyPair::generate().unwrap().serialize_der()
                };
                let signer = provider
                    .key_provider
                    .load_private_key(PrivatePkcs8KeyDer::from(signer).into())
                    .unwrap();
                let identity = CertifiedKey::new(vec![cert.clone()], signer);
                let config = rustls::ServerConfig::builder_with_provider(provider)
                    .with_protocol_versions(&[version])
                    .unwrap()
                    .with_no_client_auth()
                    .with_cert_resolver(Arc::new(SingleCertAndKey::from(identity)));
                let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
                let addr = listener.local_addr().unwrap();
                let server = std::thread::spawn(move || {
                    let (mut tcp, _) = listener.accept().unwrap();
                    tcp.set_read_timeout(Some(IO_TIMEOUT)).unwrap();
                    tcp.set_write_timeout(Some(IO_TIMEOUT)).unwrap();
                    let mut tls = rustls::ServerConnection::new(Arc::new(config)).unwrap();
                    if !matches {
                        let _ = tls.complete_io(&mut tcp);
                        return;
                    }
                    let mut stream = rustls::StreamOwned::new(tls, tcp);
                    // Verify the sender initiates heartbeats, responds in kind
                    // and exits when the receiver closes the channel.
                    for (expected, ns, reply) in [
                        ("PING", NS_HEARTBEAT, "PING"),
                        ("PONG", NS_CONNECTION, "CLOSE"),
                    ] {
                        let mut header = [0; 4];
                        stream.read_exact(&mut header).unwrap();
                        let mut body = vec![0; u32::from_be_bytes(header) as usize];
                        stream.read_exact(&mut body).unwrap();
                        let message = decode_message(&body).unwrap();
                        assert_eq!(message.namespace, NS_HEARTBEAT);
                        assert_eq!(message.payload, json!({"type":expected}).to_string());
                        stream
                            .write_all(&encode_message(&CastMessage {
                                source: RECEIVER_ID.into(),
                                destination: SENDER_ID.into(),
                                namespace: ns.into(),
                                payload: json!({"type":reply}).to_string(),
                            }))
                            .unwrap();
                        stream.flush().unwrap();
                    }
                });
                let result = CastSession::connect(addr.ip(), addr.port());
                if matches {
                    result.unwrap().keep_alive("test").unwrap();
                } else {
                    let err = result.err().expect("mismatched key accepted");
                    assert!(format!("{err:#}").contains("BadSignature"), "{err:#}");
                }
                server.join().unwrap();
            }
        }
    }

    fn txt(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn txt_parsing_full_record() {
        let device = device_from_txt(
            "Chromecast-abc._googlecast._tcp.local.",
            "192.168.1.50".parse().unwrap(),
            8009,
            &txt(&[
                ("fn", "Living Room TV"),
                ("md", "Chromecast"),
                ("id", "abc-123"),
                ("ca", "4101"), // video out + audio out + ...
            ]),
        );
        assert_eq!(device.id, "abc-123");
        assert_eq!(device.name, "Living Room TV");
        assert_eq!(device.model.as_deref(), Some("Chromecast"));
        assert_eq!(device.video, Some(true));
        assert_eq!(device.port, 8009);
    }

    #[test]
    fn txt_parsing_audio_only_and_missing_fields() {
        // Speaker: ca without the video bit.
        let speaker = device_from_txt(
            "Kitchen\\ Speaker._googlecast._tcp.local.",
            "192.168.1.51".parse().unwrap(),
            8009,
            &txt(&[
                ("fn", "Kitchen"),
                ("md", "Google Home Mini"),
                ("ca", "2052"),
            ]),
        );
        assert_eq!(speaker.video, Some(false));
        assert_eq!(speaker.id, "Kitchen\\ Speaker._googlecast._tcp.local.");

        // No TXT at all: instance name (unescaped), unknown video.
        let bare = device_from_txt(
            "Den\\.TV._googlecast._tcp.local.",
            "192.168.1.52".parse().unwrap(),
            8009,
            &txt(&[]),
        );
        assert_eq!(bare.name, "Den.TV");
        assert_eq!(bare.model, None);
        assert_eq!(bare.video, None);

        // Garbage ca is unknown, not a crash or a false negative.
        let odd = device_from_txt(
            "X._googlecast._tcp.local.",
            "192.168.1.53".parse().unwrap(),
            8009,
            &txt(&[("ca", "not-a-number"), ("fn", "  ")]),
        );
        assert_eq!(odd.video, None);
        assert_eq!(odd.name, "X");
    }

    #[test]
    fn clock_url_building() {
        let origin = ServerOrigin {
            https: false,
            bind: "192.168.1.10".parse().unwrap(),
            port: 3001,
        };
        let device: IpAddr = "192.168.1.50".parse().unwrap();
        assert_eq!(
            clock_url(origin, device, "/clock/3", 12345).unwrap(),
            "http://192.168.1.10:3001/clock/3?cast=12345"
        );
        assert_eq!(
            clock_url(origin, device, "/tv?x=1", 7).unwrap(),
            "http://192.168.1.10:3001/tv?x=1&cast=7"
        );
        let https = ServerOrigin {
            https: true,
            ..origin
        };
        assert!(clock_url(https, device, "/tv", 1)
            .unwrap()
            .starts_with("https://"));
        // Loopback bind can never work for a TV: say so.
        let loopback = ServerOrigin {
            https: false,
            bind: "127.0.0.1".parse().unwrap(),
            port: 3000,
        };
        let err = clock_url(loopback, device, "/tv", 1).unwrap_err();
        assert!(err.to_string().contains("loopback"), "{err}");
    }

    #[test]
    fn dashcast_message_json() {
        assert_eq!(
            load_url_message("http://192.168.1.10:3001/clock/3?cast=1"),
            json!({
                "type": "LOAD",
                "url": "http://192.168.1.10:3001/clock/3?cast=1",
                "force": true,
            })
        );
        assert_eq!(launch_message(9)["appId"], DASHCAST_APP_ID);
        assert_eq!(launch_message(9)["type"], "LAUNCH");
        assert_eq!(stop_message(9, "sess")["sessionId"], "sess");
    }

    #[test]
    fn cast_message_round_trip() {
        let message = CastMessage {
            source: "sender-0".into(),
            destination: "web-5".into(),
            namespace: DASHCAST_NAMESPACE.into(),
            payload: load_url_message("http://x/clock/1").to_string(),
        };
        let framed = encode_message(&message);
        let len = u32::from_be_bytes(framed[..4].try_into().unwrap()) as usize;
        assert_eq!(len, framed.len() - 4);
        assert_eq!(decode_message(&framed[4..]).unwrap(), message);
    }

    #[test]
    fn cast_message_decode_skips_unknown_fields() {
        // A status frame with extra fields (binary payload field 7,
        // an unknown varint field 99) still decodes the JSON.
        let mut body = Vec::new();
        encode_varint(1 << 3, &mut body);
        encode_varint(0, &mut body);
        encode_field_string(2, "receiver-0", &mut body);
        encode_field_string(3, "sender-0", &mut body);
        encode_field_string(4, NS_RECEIVER, &mut body);
        encode_varint(5 << 3, &mut body);
        encode_varint(0, &mut body);
        encode_field_string(6, "{\"type\":\"RECEIVER_STATUS\"}", &mut body);
        encode_field_string(7, "binary-junk", &mut body);
        encode_varint(99 << 3, &mut body);
        encode_varint(123456, &mut body);
        let decoded = decode_message(&body).unwrap();
        assert_eq!(decoded.namespace, NS_RECEIVER);
        assert_eq!(decoded.payload, "{\"type\":\"RECEIVER_STATUS\"}");
        // Truncation is an error, not a panic.
        assert!(decode_message(&body[..body.len() - 3]).is_err());
    }

    #[test]
    fn spoofed_mdns_endpoint_is_rejected_without_dialing() {
        // A spoofed `_googlecast._tcp` answer naming a public host
        // on a non-Cast port must never be dialed: validation
        // rejects it before any connection attempt, so this is
        // fast and makes no network traffic.
        let spoof = CastDeviceInfo {
            id: "spoof".into(),
            name: "Living Room TV".into(),
            model: None,
            host: "8.8.8.8".parse().unwrap(),
            port: 443,
            video: Some(true),
        };
        let started = Instant::now();
        let err = start_cast(&spoof, "http://192.168.1.10:3001/tv")
            .err()
            .expect("public spoof endpoint accepted");
        assert!(started.elapsed() < Duration::from_secs(2), "{err:#}");
        assert!(format!("{err:#}").contains("8.8.8.8"), "{err:#}");

        // A LAN address on the wrong port is equally not a Cast
        // device (CASTV2 is always 8009).
        let wrong_port = CastDeviceInfo {
            host: "192.168.1.50".parse().unwrap(),
            ..spoof.clone()
        };
        assert!(start_cast(&wrong_port, "http://192.168.1.10:3001/tv").is_err());
        // Stop is held to the same policy.
        assert!(stop_cast("8.8.8.8".parse().unwrap(), 443).is_err());
        assert!(stop_cast("192.168.1.50".parse().unwrap(), 443).is_err());
    }

    #[test]
    fn txt_fields_are_capped() {
        let huge = "x".repeat(100_000);
        let device = device_from_txt(
            "TV._googlecast._tcp.local.",
            "192.168.1.50".parse().unwrap(),
            8009,
            &txt(&[("fn", &huge), ("md", &huge), ("id", &huge)]),
        );
        assert!(device.name.chars().count() <= 128, "{}", device.name.len());
        assert!(device.model.unwrap().chars().count() <= 128);
        assert!(device.id.chars().count() <= 128);
    }

    #[test]
    fn lan_unicast_policy() {
        for ip in [
            "10.0.0.5",
            "172.16.0.5",
            "172.31.255.5",
            "192.168.1.50",
            "169.254.10.20", // link-local
            "fd00::5",       // unique-local
            "fc12:3456::5",
            "::ffff:192.168.1.50", // mapped private
        ] {
            assert!(is_lan_unicast(ip.parse().unwrap()), "{ip} should pass");
        }
        for ip in [
            "8.8.8.8",              // public
            "1.1.1.1",              // public
            "172.32.0.5",           // just outside 172.16/12
            "100.64.0.5",           // CGNAT
            "192.0.2.5",            // documentation
            "198.18.0.5",           // benchmarking
            "224.0.0.251",          // multicast
            "255.255.255.255",      // broadcast
            "127.0.0.1",            // loopback
            "0.0.0.0",              // unspecified
            "2606:4700:4700::1111", // global v6
            "fe80::5",              // link-local v6 (no scope retained)
            "ff02::fb",             // multicast v6
            "::1",
            "::",
            "::ffff:8.8.8.8", // mapped public
        ] {
            assert!(!is_lan_unicast(ip.parse().unwrap()), "{ip} should fail");
        }
        // Port policy is exact: only 8009.
        assert!(validate_cast_endpoint("192.168.1.50".parse().unwrap(), 8009).is_ok());
        assert!(validate_cast_endpoint("192.168.1.50".parse().unwrap(), 8008).is_err());
        assert!(validate_cast_endpoint("8.8.8.8".parse().unwrap(), 8009).is_err());
    }

    fn discovered(id: &str, host: &str) -> CastDeviceInfo {
        CastDeviceInfo {
            id: id.into(),
            name: "Living Room TV".into(),
            model: None,
            host: host.parse().unwrap(),
            port: CAST_PORT,
            video: Some(true),
        }
    }

    #[test]
    fn dedupe_never_lets_a_spoof_shadow_the_real_tv() {
        // Same TXT id, two IPv4 endpoints (spoof answered first):
        // both are listed, individually selectable, so the real
        // TV is not hidden behind the first answer.
        let devices = dedupe_devices(vec![
            discovered("tv-uuid", "192.168.1.99"),
            discovered("tv-uuid", "192.168.1.50"),
            discovered("tv-uuid", "192.168.1.50"), // exact dup
        ]);
        assert_eq!(devices.len(), 2);
        let ids: Vec<&str> = devices.iter().map(|d| d.id.as_str()).collect();
        assert!(ids.contains(&"tv-uuid@192.168.1.50:8009"), "{ids:?}");
        assert!(ids.contains(&"tv-uuid@192.168.1.99:8009"), "{ids:?}");

        // A lone endpoint keeps its bare id, and an IPv6 answer
        // for the same device does not create a second entry
        // when IPv4 exists.
        let devices = dedupe_devices(vec![
            discovered("tv-uuid", "fd00::50"),
            discovered("tv-uuid", "192.168.1.50"),
        ]);
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].id, "tv-uuid");
        assert_eq!(devices[0].host, "192.168.1.50".parse::<IpAddr>().unwrap());

        // IPv6-only devices still list; the list is capped.
        let many: Vec<_> = (0..200)
            .map(|i| discovered(&format!("dev-{i}"), "fd00::1"))
            .collect();
        assert_eq!(dedupe_devices(many).len(), MAX_DEVICES);
    }

    #[test]
    fn slow_drip_handshake_hits_the_overall_deadline() {
        // A peer dripping one byte at a time must not keep the
        // handshake (and the blocking thread) alive past its
        // deadline, even though every individual read is fast.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut tcp, _) = listener.accept().unwrap();
            for _ in 0..100 {
                if tcp.write_all(&[0x16]).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let started = Instant::now();
        let result = CastSession::connect_by(
            addr.ip(),
            addr.port(),
            Instant::now() + Duration::from_millis(600),
        );
        assert!(result.is_err());
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "drip handshake took {:?}",
            started.elapsed()
        );
        drop(server);
    }

    #[test]
    fn slow_drip_frame_hits_the_wait_deadline() {
        // After a real handshake, a status frame dripped
        // byte-by-byte ends at the wait deadline instead of
        // resetting a per-read timeout forever.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = rcgen::CertificateParams::default()
            .self_signed(&key)
            .unwrap();
        let signer = provider
            .key_provider
            .load_private_key(
                rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
            )
            .unwrap();
        let identity = rustls::sign::CertifiedKey::new(vec![cert.der().clone()], signer);
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(rustls::sign::SingleCertAndKey::from(identity)));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            tcp.set_read_timeout(Some(IO_TIMEOUT)).unwrap();
            tcp.set_write_timeout(Some(IO_TIMEOUT)).unwrap();
            let tls = rustls::ServerConnection::new(Arc::new(config)).unwrap();
            let mut stream = rustls::StreamOwned::new(tls, tcp);
            // Drip a frame header claiming a large body, then
            // body bytes, far slower than the wait deadline.
            let mut frame = 500u32.to_be_bytes().to_vec();
            frame.extend_from_slice(&[b'x'; 500]);
            for byte in frame {
                if stream.write_all(&[byte]).is_err() || stream.flush().is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let mut session = CastSession::connect(addr.ip(), addr.port()).unwrap();
        let started = Instant::now();
        let err = session
            .wait_for_status(Duration::from_millis(600), |_| true)
            .expect_err("dripped frame accepted");
        assert!(err.to_string().contains("timed out"), "{err:#}");
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "drip frame took {:?}",
            started.elapsed()
        );
        drop(session);
        drop(server);
    }

    #[tokio::test]
    async fn cast_state_is_recorded_by_the_blocking_task_not_the_request() {
        // The request future may be dropped at the HTTP guard
        // while the cast operation is still running; the state
        // mutation lives in the blocking task, so it still lands.
        let state = Arc::new(CastState::default());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let tcp = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        state.started(
            CurrentCast {
                device_id: "tv".into(),
                device_name: "Living Room TV".into(),
                host: "192.168.1.50".parse().unwrap(),
                port: CAST_PORT,
                tournament_id: None,
                url: "http://192.168.1.10:3001/tv".into(),
                started_at: 0,
            },
            CastConnection(tcp),
        );
        let task_state = state.clone();
        let mut handle = tokio::task::spawn_blocking(move || {
            task_state.run_op(|s| {
                std::thread::sleep(Duration::from_millis(300));
                s.stopped(Some("tv"));
                Ok(())
            })
        });
        // Simulate the guard giving up on the request.
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut handle)
                .await
                .is_err(),
            "operation should outlive the simulated guard"
        );
        handle.await.unwrap().unwrap();
        assert!(state.current().is_none(), "stopped state never recorded");
    }

    #[test]
    fn cast_operations_serialize() {
        // While one operation holds the op lock, a second cannot
        // start — concurrent start/stop cannot interleave their
        // state recording.
        let state = Arc::new(CastState::default());
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let first_state = state.clone();
        let first = std::thread::spawn(move || {
            first_state.run_op(|_| {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                Ok(())
            })
        });
        entered_rx.recv().unwrap();
        let (second_tx, second_rx) = std::sync::mpsc::channel();
        let second_state = state.clone();
        let second = std::thread::spawn(move || {
            second_state
                .run_op(|_| {
                    second_tx.send(()).unwrap();
                    Ok(())
                })
                .unwrap();
        });
        assert!(
            second_rx.recv_timeout(Duration::from_millis(200)).is_err(),
            "second cast operation started while the first held the lock"
        );
        release_tx.send(()).unwrap();
        first.join().unwrap().unwrap();
        second_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        second.join().unwrap();
    }

    #[test]
    fn find_dashcast_in_status() {
        let status = json!({
            "type": "RECEIVER_STATUS",
            "status": { "applications": [
                { "appId": "CC1AD845", "sessionId": "a", "transportId": "web-1" },
                { "appId": DASHCAST_APP_ID, "sessionId": "b", "transportId": "web-2" },
            ]}
        });
        assert_eq!(find_dashcast(&status).unwrap()["transportId"], "web-2");
        assert!(find_dashcast(&json!({"status": {}})).is_none());
        assert!(find_dashcast(&json!({})).is_none());
    }
}
