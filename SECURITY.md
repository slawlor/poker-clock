# Security

poker-clock is a LAN tool: one binary on the host's machine, screens
and phones on the same network, an admin PIN, and an optional
self-signed TLS certificate that devices are asked to trust. Treat
anyone who can reach the port as able to see tournament state; the
PIN gates admin actions, not viewing.

## Reporting a vulnerability

Please report privately — GitHub private vulnerability reporting on
this repository if available, otherwise email the maintainer (see
the commit history) — rather than opening a public issue. Include
the version, how the server was run (plain HTTP or `--tls`), and
steps to reproduce.

## Dependency advisories

CI runs `cargo audit --deny warnings` on every push and pull request
and weekly on a schedule; Dependabot proposes cargo, GitHub Actions
and Docker base-image updates weekly. Accepted advisories are
recorded, with the reason and a review-by date, in
`.cargo/audit.toml`; CI fails once that date passes (or once the
lockfile contains the fixed version), so an ignore cannot quietly
become permanent.

### Known accepted advisory: RUSTSEC-2026-0459 (as of Dec 2026)

The bundled SQLite (3.53.2, via rusqlite 0.40.2 / libsqlite3-sys
0.38.2) is in the range affected by CVE-2026-119375: opening a
database whose sibling `-wal` file has a different page size can
return uninitialized page-cache memory through ordinary queries.
The fix is libsqlite3-sys 0.39.0 / rusqlite 0.41 (SQLite 3.54.0).

Adopting it is currently blocked upstream:
tower-sessions-rusqlite-store 0.15.0 (the latest release, used for
admin sessions) requires rusqlite `^0.40.2` and tokio-rusqlite
`^0.8.0`, which in turn requires rusqlite `^0.40.1`. There is no
compatible release to bump to yet; when one appears, Dependabot
should surface it and the ignore entry in `.cargo/audit.toml` must
be removed in the same change.

Practical exposure is narrow: it needs the operator to open a
crafted database+WAL pair supplied by someone else (for example
restoring an untrusted backup or sharing a writable data
directory). The app otherwise opens only its own database. Until
the bump lands, do not restore database files from untrusted
sources, and keep the data directory writable only by the account
running the server.
