# Security

Poker Clock is a LAN tool: one binary on the host machine, shared screens and phones on the same network, an optional admin PIN, and optional self-signed TLS. Anyone who can reach the server can view public tournament state; the PIN protects admin actions and private player/financial records.

## Reporting a vulnerability

Report security issues privately via GitHub private vulnerability reporting on this repository (or email the maintainer in git history) rather than opening a public issue. Include the version, how the server was started (HTTP or `--tls`), and reproduction steps.

## Dependency advisories

CI runs `cargo audit --deny warnings` on every push, PR, and weekly schedule; Dependabot proposes weekly Cargo, GitHub Actions, and Docker updates. Accepted advisories are tracked with rationale and expiry dates in `.cargo/audit.toml`, and CI fails once an expiry passes or a fix lands.

### Known accepted advisory: RUSTSEC-2026-0459 (Dec 2026)

Bundled SQLite 3.53.2 (`rusqlite 0.40.2` / `libsqlite3-sys 0.38.2`) is affected by CVE-2026-119375: opening a database paired with a crafted `-wal` file of a different page size can expose uninitialized page-cache memory. Fixed in `rusqlite 0.41` (`libsqlite3-sys 0.39.0`, SQLite 3.54.0).

Upgrade is blocked upstream until `tower-sessions-rusqlite-store` (`0.15.0`) and `tokio-rusqlite` (`0.8.0`) support `rusqlite 0.41`. When available, upgrade and remove the ignore entry from `.cargo/audit.toml`.

Risk is narrow — exploiting it requires opening an untrusted database + WAL pair. Until upgraded, never restore untrusted SQLite files and keep the data directory writable only by the server account.
