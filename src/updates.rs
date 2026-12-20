//! "Update available" check for the Admin page.
//!
//! Once a day at most, the server asks the GitHub Releases API
//! whether a newer poker-clock release exists and, if so, the Admin
//! page shows a dismissible banner linking to it. Nothing is ever
//! downloaded or installed automatically.
//!
//! Privacy/offline contract (also documented in the README): the
//! check is a single unauthenticated HTTPS GET to
//! `api.github.com/repos/slawlor/poker-clock/releases` with a
//! `User-Agent: poker-clock/<version>` header. No identifiers, no
//! usage data, no request body. Redirects are not followed and
//! proxy environment variables are ignored, so the request can
//! only ever go directly to that one HTTPS endpoint. The result (and the attempt time,
//! so an offline host does not retry on every Admin page load) is
//! cached in the database; any failure is silent. Opt out with
//! `[updates] check = false`, `--no-update-check`, or
//! `UPDATE_CHECK=false`.

use axum::extract::State;
use axum::Json;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::cmp::Ordering;

use crate::state::AppState;

/// The running version, from Cargo.toml.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const RELEASES_URL: &str = "https://api.github.com/repos/slawlor/poker-clock/releases?per_page=20";

/// Minimum seconds between checks (success or failure).
const CHECK_INTERVAL_SECS: i64 = 24 * 60 * 60;

// ---- Semver -----------------------------------------------------------------

/// A parsed semantic version. Build metadata (`+...`) is accepted
/// and ignored for ordering, per semver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    core: [u64; 3],
    /// Dot-separated prerelease identifiers; empty = stable release.
    pre: Vec<String>,
}

impl Version {
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().strip_prefix('v').unwrap_or(s.trim());
        let (s, _build) = match s.split_once('+') {
            Some((main, build)) => (main, Some(build)),
            None => (s, None),
        };
        let (core, pre) = match s.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (s, None),
        };
        let mut parts = core.split('.');
        let mut nums = [0u64; 3];
        for slot in &mut nums {
            *slot = parts.next()?.parse().ok()?;
        }
        if parts.next().is_some() {
            return None;
        }
        let pre: Vec<String> = if let Some(pre) = pre {
            let ids: Vec<String> = pre.split('.').map(str::to_string).collect();
            if ids.iter().any(|id| {
                id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            }) {
                return None;
            }
            ids
        } else {
            Vec::new()
        };
        Some(Self { core: nums, pre })
    }

    pub fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        match self.core.cmp(&other.core) {
            Ordering::Equal => {}
            ord => return ord,
        }
        // A stable release outranks any prerelease of the same core.
        match (self.pre.is_empty(), other.pre.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => {
                for (a, b) in self.pre.iter().zip(&other.pre) {
                    let ord = cmp_prerelease_id(a, b);
                    if ord != Ordering::Equal {
                        return ord;
                    }
                }
                // Shorter identifier list is smaller when prefix-equal.
                self.pre.len().cmp(&other.pre.len())
            }
        }
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn cmp_prerelease_id(a: &str, b: &str) -> Ordering {
    // Numeric identifiers compare numerically and rank below
    // alphanumeric ones (semver §11).
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => x.cmp(&y),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        (Err(_), Err(_)) => a.cmp(b),
    }
}

// ---- Release selection --------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// Tag as published, e.g. `v0.7.0`.
    pub tag: String,
    pub url: String,
    pub prerelease: bool,
}

/// Parse a GitHub Releases API list response. Entries that do not
/// look like releases (drafts, unparseable tags, missing URL) are
/// skipped rather than failing the whole check.
pub fn parse_releases(body: &str) -> Result<Vec<Release>, String> {
    let value: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let items = value.as_array().ok_or("releases response is not a list")?;
    let mut releases = Vec::new();
    for item in items {
        if item.get("draft").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let Some(tag) = item.get("tag_name").and_then(Value::as_str) else {
            continue;
        };
        let Some(version) = Version::parse(tag) else {
            continue;
        };
        let Some(url) = item.get("html_url").and_then(Value::as_str) else {
            continue;
        };
        // Only ever link to the project's own release pages, even
        // if the API response were somehow tampered with.
        if !valid_release_url(url) {
            continue;
        }
        let prerelease = item.get("prerelease").and_then(Value::as_bool) == Some(true)
            || version.is_prerelease();
        releases.push(Release {
            version,
            tag: tag.to_string(),
            url: url.to_string(),
            prerelease,
        });
    }
    Ok(releases)
}

/// The only URLs the banner may ever link to: this project's own
/// GitHub release pages. Applied both when a fetch is parsed and
/// when the cached value is read back — the cache lives in the
/// database, so a crafted restore bundle must not be able to
/// plant a `javascript:` (or any other) banner link.
fn valid_release_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://github.com/slawlor/poker-clock/releases/") else {
        return false;
    };
    !rest.is_empty()
        && !rest.contains("..")
        && !rest
            .chars()
            .any(|c| c.is_control() || c == ' ' || c == '\\' || c == '"' || c == '<' || c == '>')
}

/// The newest release worth telling this host about: strictly newer
/// than the running version, and prereleases only when the running
/// build is itself a prerelease (stable users are never nagged
/// about betas).
pub fn newest_update<'a>(current: &Version, releases: &'a [Release]) -> Option<&'a Release> {
    releases
        .iter()
        .filter(|r| r.version > *current)
        .filter(|r| current.is_prerelease() || !r.prerelease)
        .max_by(|a, b| a.version.cmp(&b.version))
}

// ---- Cache (app_meta table) ---------------------------------------------------

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Cache {
    pub last_checked_at: Option<i64>,
    pub latest_tag: Option<String>,
    pub latest_url: Option<String>,
    pub dismissed_tag: Option<String>,
}

fn meta_get(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM app_meta WHERE key = ?1", [key], |row| {
        row.get(0)
    })
    .optional()
    .ok()
    .flatten()
}

fn meta_set(conn: &Connection, key: &str, value: Option<&str>) {
    match value {
        Some(v) => {
            let _ = conn.execute(
                "INSERT INTO app_meta(key, value) VALUES (?1, ?2) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, v],
            );
        }
        None => {
            let _ = conn.execute("DELETE FROM app_meta WHERE key = ?1", [key]);
        }
    }
}

pub fn load_cache(conn: &Connection) -> Cache {
    Cache {
        last_checked_at: meta_get(conn, "update_last_checked_at").and_then(|v| v.parse().ok()),
        latest_tag: meta_get(conn, "update_latest_tag"),
        latest_url: meta_get(conn, "update_latest_url"),
        dismissed_tag: meta_get(conn, "update_dismissed_tag"),
    }
}

pub fn save_cache(conn: &Connection, cache: &Cache) {
    meta_set(
        conn,
        "update_last_checked_at",
        cache.last_checked_at.map(|v| v.to_string()).as_deref(),
    );
    meta_set(conn, "update_latest_tag", cache.latest_tag.as_deref());
    meta_set(conn, "update_latest_url", cache.latest_url.as_deref());
    meta_set(conn, "update_dismissed_tag", cache.dismissed_tag.as_deref());
}

/// Whether a check is due. A last-check timestamp in the future
/// (clock moved backwards) waits rather than hammering.
pub fn check_due(cache: &Cache, now: i64) -> bool {
    match cache.last_checked_at {
        None => true,
        Some(last) => now.saturating_sub(last) >= CHECK_INTERVAL_SECS,
    }
}

/// Apply a fetched releases response (or a fetch failure) to the
/// cache. The attempt time is always recorded so failures also
/// back off for a day; a failure keeps any previously known update.
pub fn apply_fetch(cache: &mut Cache, now: i64, fetched: Result<&str, String>) {
    cache.last_checked_at = Some(now);
    let Ok(body) = fetched else {
        tracing::debug!("update check failed; will retry tomorrow");
        return;
    };
    let Ok(releases) = parse_releases(body) else {
        tracing::debug!("update check response unparsable; ignoring");
        return;
    };
    let Some(current) = Version::parse(CURRENT_VERSION) else {
        return;
    };
    tracing::debug!(releases = releases.len(), "update check complete");
    match newest_update(&current, &releases) {
        Some(release) => {
            cache.latest_tag = Some(release.tag.clone());
            cache.latest_url = Some(release.url.clone());
        }
        None => {
            cache.latest_tag = None;
            cache.latest_url = None;
        }
    }
}

// ---- Status / handlers ----------------------------------------------------------

fn status_json(enabled: bool, cache: &Cache) -> Value {
    let current = Version::parse(CURRENT_VERSION);
    // Re-validate the cached tag against the running version: after
    // upgrading, a stale cache must not keep nagging.
    let update = match (&cache.latest_tag, &cache.latest_url, &current) {
        (Some(tag), Some(url), Some(current)) if valid_release_url(url) => Version::parse(tag)
            .filter(|v| v > current)
            .filter(|v| current.is_prerelease() || !v.is_prerelease())
            .map(|_| (tag.clone(), url.clone())),
        _ => None,
    };
    let dismissed = update
        .as_ref()
        .is_some_and(|(tag, _)| cache.dismissed_tag.as_deref() == Some(tag.as_str()));
    json!({
        "enabled": enabled,
        "current_version": CURRENT_VERSION,
        "update_available": update.is_some() && !dismissed,
        "latest_version": update.as_ref().map(|(tag, _)| tag.trim_start_matches('v')),
        "release_url": update.as_ref().map(|(_, url)| url),
        "dismissed": dismissed,
    })
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// The one outbound request. Blocking (ureq); call via
/// `spawn_blocking`. See the module docs for exactly what is sent.
/// HTTP agent for the one outbound request, pinned to the privacy
/// contract: HTTPS only, no redirects (a redirect could downgrade
/// to plain HTTP or another host), and no proxy from the
/// environment (ureq's default honours ALL_PROXY/HTTPS_PROXY,
/// which would silently reroute the request).
fn agent_config() -> ureq::config::Config {
    ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(5)))
        .user_agent(concat!("poker-clock/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .max_redirects(0)
        .proxy(None)
        .build()
}

fn fetch_releases() -> Result<String, String> {
    // Reuse the ring provider the TLS stack already depends on;
    // ureq is built without a bundled crypto provider.
    #[allow(deprecated)] // ring provider, as in tls.rs
    let _ = rustls::crypto::ring::default_provider().install_default();
    let agent: ureq::Agent = agent_config().into();
    let mut response = agent
        .get(RELEASES_URL)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("update check HTTP {}", response.status()));
    }
    response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_string()
        .map_err(|e| e.to_string())
}

/// `GET /api/update` (admin only). Returns the cached status,
/// refreshing first if a check is due and enabled. Never fails:
/// offline simply means no banner.
pub async fn status(State(state): State<AppState>) -> Json<Value> {
    if !state.update_check {
        return Json(status_json(false, &Cache::default()));
    }
    let cache = {
        let conn = state.lock_db();
        load_cache(&conn)
    };
    if !check_due(&cache, now_secs()) {
        return Json(status_json(true, &cache));
    }
    // Fetch without holding the DB lock; a concurrent Admin load
    // may duplicate one request a day, which is harmless.
    let fetched = tokio::task::spawn_blocking(fetch_releases)
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    let mut cache = cache;
    apply_fetch(
        &mut cache,
        now_secs(),
        fetched.as_deref().map_err(Clone::clone),
    );
    {
        let conn = state.lock_db();
        // Preserve a dismissal recorded while we were fetching.
        cache.dismissed_tag = load_cache(&conn).dismissed_tag;
        save_cache(&conn, &cache);
    }
    Json(status_json(true, &cache))
}

/// `POST /api/update/dismiss` with `{"version": "v0.7.0"}` (or
/// without the `v`). The banner stays hidden for that version; a
/// newer release brings it back.
pub async fn dismiss(State(state): State<AppState>, Json(body): Json<Value>) -> Json<Value> {
    let version = body
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if Version::parse(version).is_none() {
        return Json(json!({ "ok": false, "error": "invalid version" }));
    }
    let tag = if version.starts_with('v') {
        version.to_string()
    } else {
        format!("v{version}")
    };
    let conn = state.lock_db();
    let mut cache = load_cache(&conn);
    cache.dismissed_tag = Some(tag);
    save_cache(&conn, &cache);
    Json(status_json(state.update_check, &cache))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn semver_ordering() {
        assert!(v("0.7.0") > v("0.6.0"));
        assert!(v("1.0.0") > v("0.99.99"));
        assert_eq!(v("v1.2.3"), v("1.2.3"));
        assert_eq!(v("1.2.3+build.5"), v("1.2.3"));
        // Prerelease rules (semver §11 examples).
        assert!(v("1.0.0-alpha") < v("1.0.0-alpha.1"));
        assert!(v("1.0.0-alpha.1") < v("1.0.0-alpha.beta"));
        assert!(v("1.0.0-alpha.beta") < v("1.0.0-beta"));
        assert!(v("1.0.0-beta") < v("1.0.0-beta.2"));
        assert!(v("1.0.0-beta.2") < v("1.0.0-beta.11"));
        assert!(v("1.0.0-beta.11") < v("1.0.0-rc.1"));
        assert!(v("1.0.0-rc.1") < v("1.0.0"));
        assert!(Version::parse("1.2").is_none());
        assert!(Version::parse("banana").is_none());
        assert!(Version::parse("1.2.3-").is_none());
        assert!(Version::parse("1.2.3.4").is_none());
    }

    fn releases_json() -> String {
        json!([
            {"tag_name": "v0.8.0-beta.1", "prerelease": true, "draft": false,
             "html_url": "https://github.com/slawlor/poker-clock/releases/tag/v0.8.0-beta.1"},
            {"tag_name": "v0.7.0", "prerelease": false, "draft": false,
             "html_url": "https://github.com/slawlor/poker-clock/releases/tag/v0.7.0"},
            {"tag_name": "v0.6.0", "prerelease": false, "draft": false,
             "html_url": "https://github.com/slawlor/poker-clock/releases/tag/v0.6.0"},
            {"tag_name": "v9.9.9", "prerelease": false, "draft": true,
             "html_url": "https://github.com/slawlor/poker-clock/releases/tag/v9.9.9"},
            {"tag_name": "nightly", "prerelease": false, "draft": false,
             "html_url": "https://github.com/slawlor/poker-clock/releases/tag/nightly"},
            {"tag_name": "v9.9.8", "prerelease": false, "draft": false,
             "html_url": "https://example.com/evil"}
        ])
        .to_string()
    }

    #[test]
    fn stable_users_skip_prereleases() {
        let releases = parse_releases(&releases_json()).unwrap();
        let update = newest_update(&v("0.6.0"), &releases).unwrap();
        assert_eq!(update.tag, "v0.7.0");
        // Already current: nothing.
        assert!(newest_update(&v("0.7.0"), &releases).is_none());
        assert!(newest_update(&v("0.8.0"), &releases).is_none());
    }

    #[test]
    fn prerelease_users_see_prereleases() {
        let releases = parse_releases(&releases_json()).unwrap();
        let update = newest_update(&v("0.8.0-alpha.1"), &releases).unwrap();
        assert_eq!(update.tag, "v0.8.0-beta.1");
    }

    #[test]
    fn daily_cadence_and_failure_backoff() {
        let mut cache = Cache::default();
        assert!(check_due(&cache, 1_000_000));
        apply_fetch(&mut cache, 1_000_000, Err("offline".into()));
        assert!(!check_due(&cache, 1_000_000 + 3600));
        assert!(check_due(&cache, 1_000_000 + CHECK_INTERVAL_SECS));
        // Clock moved backwards: wait.
        assert!(!check_due(&cache, 500_000));
    }

    #[test]
    fn fetch_applies_and_failure_keeps_known_update() {
        let mut cache = Cache {
            latest_tag: Some("v99.0.0".into()),
            latest_url: Some("https://github.com/slawlor/poker-clock/releases/tag/v99.0.0".into()),
            ..Cache::default()
        };
        apply_fetch(&mut cache, 10, Err("offline".into()));
        assert_eq!(cache.latest_tag.as_deref(), Some("v99.0.0"));
        // A successful fetch with nothing newer clears the cache.
        // (CURRENT_VERSION is whatever Cargo.toml says; v0.0.1 is
        // never newer.)
        let body = json!([{
            "tag_name": "v0.0.1", "prerelease": false, "draft": false,
            "html_url": "https://github.com/slawlor/poker-clock/releases/tag/v0.0.1"
        }])
        .to_string();
        apply_fetch(&mut cache, 20, Ok(&body));
        assert!(cache.latest_tag.is_none());
    }

    #[test]
    fn status_revalidates_cache_and_dismissal() {
        let mut cache = Cache {
            latest_tag: Some("v99.0.0".into()),
            latest_url: Some("https://github.com/slawlor/poker-clock/releases/tag/v99.0.0".into()),
            ..Cache::default()
        };
        let status = status_json(true, &cache);
        assert_eq!(status["update_available"], true);
        assert_eq!(status["latest_version"], "99.0.0");
        cache.dismissed_tag = Some("v99.0.0".into());
        let status = status_json(true, &cache);
        assert_eq!(status["update_available"], false);
        assert_eq!(status["dismissed"], true);
        // Stale cache at/below the running version never nags.
        cache.latest_tag = Some(format!("v{CURRENT_VERSION}"));
        cache.dismissed_tag = None;
        assert_eq!(status_json(true, &cache)["update_available"], false);
    }

    #[test]
    fn cached_url_is_revalidated_before_serving() {
        // A crafted database/restore bundle plants a javascript:
        // banner link in the cache; it must never be served.
        for url in [
            "javascript:alert(document.domain)",
            "http://github.com/slawlor/poker-clock/releases/tag/v99.0.0",
            "https://example.com/slawlor/poker-clock/releases/tag/v99.0.0",
            "https://github.com/slawlor/poker-clock/releases/../../evil",
            "https://github.com/other/repo/releases/tag/v99.0.0",
        ] {
            let cache = Cache {
                latest_tag: Some("v99.0.0".into()),
                latest_url: Some(url.into()),
                ..Cache::default()
            };
            let status = status_json(true, &cache);
            assert_eq!(status["update_available"], false, "url {url}");
            assert!(status["release_url"].is_null(), "url {url}");
        }
    }

    #[test]
    fn fetch_agent_is_https_only_no_redirects_no_proxy() {
        let config = agent_config();
        assert!(config.https_only());
        assert_eq!(config.max_redirects(), 0);
        assert!(config.proxy().is_none());
    }

    #[test]
    fn cache_round_trips_through_db() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE app_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        let cache = Cache {
            last_checked_at: Some(123),
            latest_tag: Some("v1.0.0".into()),
            latest_url: Some("https://github.com/slawlor/poker-clock/releases/tag/v1.0.0".into()),
            dismissed_tag: None,
        };
        save_cache(&conn, &cache);
        assert_eq!(load_cache(&conn), cache);
    }
}
