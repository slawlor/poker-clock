//! Poker tournament clock: single binary, SQLite, web UI + WebSocket clock.

// The live-state json! literal in state.rs outgrew the default limit.
#![recursion_limit = "256"]

mod api;
mod auth;
mod credit;
mod db;
mod limits;
mod mdns;
mod money;
mod pages;
mod state;
mod structure;
mod tls;

use axum::routing::{delete, get, post, put};
use axum::Router;
use clap::Parser;
use state::AppState;
use std::net::IpAddr;
use std::path::PathBuf;

#[derive(Parser)]
#[command(version, about)]
struct Args {
    /// Network interface to listen on.
    #[arg(long, env = "BIND_ADDRESS", default_value = "0.0.0.0")]
    bind: IpAddr,

    /// HTTP and WebSocket port.
    #[arg(short, long, env = "PORT", default_value_t = 3000)]
    port: u16,

    /// SQLite file. The containing directory must be writable.
    #[arg(long, env="DATABASE_PATH", default_value="./poker-clock.db", value_parser=clap::builder::NonEmptyStringValueParser::new())]
    database_path: String,

    /// Use in-memory SQLite and discard all data on exit.
    #[arg(long, conflicts_with = "database_path")]
    ephemeral: bool,

    /// Require a PIN to access the admin pages and modify data.
    #[arg(long, env = "ADMIN_PIN", hide_env_values = true)]
    admin_pin: Option<String>,

    /// Serve HTTPS instead of HTTP. Without --tls-cert/--tls-key a
    /// self-signed certificate is generated on first run and reused.
    /// Needed for the PWA install prompt on a LAN (secure context).
    #[arg(long, env = "TLS")]
    tls: bool,

    /// TLS certificate PEM file (bring your own, e.g. mkcert).
    /// Implies --tls; requires --tls-key.
    #[arg(long, env = "TLS_CERT", requires = "tls_key")]
    tls_cert: Option<PathBuf>,

    /// TLS private key PEM file. Implies --tls; requires --tls-cert.
    #[arg(long, env = "TLS_KEY", requires = "tls_cert")]
    tls_key: Option<PathBuf>,

    /// Directory holding the generated self-signed cert.pem/key.pem.
    /// Defaults to a `tls` directory next to the database file.
    #[arg(long, env = "TLS_DIR")]
    tls_dir: Option<PathBuf>,

    /// Regenerate the self-signed certificate (devices must re-trust).
    #[arg(long)]
    tls_regenerate: bool,

    /// With --tls, also serve plain HTTP on this port. TV displays
    /// (Chromecast / Fire Stick browsers) can't click through
    /// self-signed warnings with a remote, so they use HTTP while
    /// phones use HTTPS. The HTTP listener is public/read-only
    /// (clock, dashboard, standings) unless --http-admin is given.
    /// 0 disables the HTTP listener.
    #[arg(long, env = "HTTP_PORT", default_value_t = 3001)]
    http_port: u16,

    /// Also allow admin pages, login and mutations on the plain-HTTP
    /// listener. Off by default with --tls: the admin PIN and session
    /// cookie would cross the LAN in cleartext, and a sniffed session
    /// is valid on the HTTPS side too. Only enable on a network you
    /// fully trust. (Without --tls, HTTP is the only listener and
    /// admin works there as before.)
    #[arg(long, env = "HTTP_ADMIN")]
    http_admin: bool,

    /// mDNS/Bonjour host name to advertise on the LAN, so devices
    /// can use e.g. https://pokerclock.local:3000 instead of a LAN
    /// IP. Best effort: if multicast is blocked, startup continues
    /// and the IP URLs still work. A single label; ".local" is
    /// added for you.
    #[arg(long, env = "MDNS_NAME", default_value = mdns::DEFAULT_NAME,
          value_parser = mdns::parse_name)]
    mdns_name: String,

    /// Do not advertise an mDNS/Bonjour name.
    #[arg(long, env = "NO_MDNS")]
    no_mdns: bool,

    /// Enable the optional host credit ledger module (player bank:
    /// deposits, borrowing, repayments, statements). Off by
    /// default; most deployments never need it. When off, credit
    /// routes return 404, the admin UI hides credit entirely, and
    /// exports omit credit data (existing credit tables and data
    /// are left untouched, so re-enabling restores them).
    #[arg(long, env = "CREDIT_ENABLED",
          value_parser = clap::builder::BoolishValueParser::new())]
    credit: bool,
}

/// Take the advisory single-instance lock next to the database file.
fn acquire_instance_lock(database_path: &str) -> anyhow::Result<std::fs::File> {
    let lock_path = format!("{database_path}.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)?;
    file.try_lock().map_err(|_| {
        anyhow::anyhow!(
            "another poker-clock instance is already using {database_path} \
             (lock file {lock_path}); stop it first"
        )
    })?;
    Ok(file)
}

/// Bound in-flight requests and handler time. Without this, slow or
/// numerous clients could queue unboundedly behind the global DB
/// mutex and starve the clock engine. Excess load gets a fast 503;
/// handlers exceeding their budget get 408. (Partial-header
/// slow-loris is bounded by hyper/axum-server defaults, not here;
/// WebSocket sockets themselves are capped in pages.rs — the permit
/// is only held for the upgrade request.)
async fn request_guard(
    axum::extract::State(state): axum::extract::State<AppState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let Ok(_permit) = state.request_semaphore.clone().try_acquire_owned() else {
        return (
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            axum::Json(serde_json::json!({"error": "server busy; try again shortly"})),
        )
            .into_response();
    };
    let budget = match request.uri().path() {
        "/api/data/import" => std::time::Duration::from_secs(300),
        "/api/data/export" => std::time::Duration::from_secs(120),
        _ => std::time::Duration::from_secs(60),
    };
    match tokio::time::timeout(budget, next.run(request)).await {
        Ok(response) => response,
        Err(_) => (
            axum::http::StatusCode::REQUEST_TIMEOUT,
            axum::Json(serde_json::json!({"error": "request timed out"})),
        )
            .into_response(),
    }
}

/// Names the self-signed certificate must cover for mDNS: the
/// advertised `name.local`, unless mDNS is disabled.
fn mdns_cert_names(name: &str, disabled: bool) -> Vec<String> {
    if disabled {
        Vec::new()
    } else {
        vec![format!("{name}.local")]
    }
}

/// Best-effort mDNS registration. Never blocks startup: disabled,
/// loopback-only and multicast failures all just mean no friendly
/// name this run (the IP URLs still work).
fn register_mdns(
    name: &str,
    disabled: bool,
    bind: IpAddr,
    services: &[mdns::AdvertisedService],
) -> Option<mdns::Advertiser> {
    if disabled {
        return None;
    }
    if bind.is_loopback() {
        println!("  mDNS: skipped (bound to loopback; {name}.local would not reach this server)");
        return None;
    }
    match mdns::start(name, bind, services) {
        Ok(advertiser) => Some(advertiser),
        Err(err) => {
            eprintln!(
                "warning: mDNS registration failed ({err});                  use the IP URLs above (--no-mdns silences this)"
            );
            None
        }
    }
}

/// Ctrl-C everywhere, plus SIGTERM on Unix (systemd/Docker stop).
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let db_path = if args.ephemeral {
        ":memory:"
    } else {
        &args.database_path
    };
    let tls_enabled = args.tls || args.tls_cert.is_some();
    let tls_setup = if tls_enabled {
        let dir = args.tls_dir.clone().unwrap_or_else(|| {
            if args.ephemeral {
                PathBuf::from("./poker-clock-tls")
            } else {
                PathBuf::from(&args.database_path)
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                    .map(|parent| parent.join("tls"))
                    .unwrap_or_else(|| PathBuf::from("./tls"))
            }
        });
        Some(
            tls::setup(
                &dir,
                args.tls_cert.clone(),
                args.tls_key.clone(),
                args.tls_regenerate,
                args.bind,
                &mdns_cert_names(&args.mdns_name, args.no_mdns),
            )
            .await?,
        )
    } else {
        None
    };

    // Single-instance guard: two processes on one DB file would run
    // two clock engines with only per-process mutexes between them.
    // The advisory lock is held for the life of the process and
    // released by the OS on exit (including kill -9).
    let _instance_lock = if args.ephemeral {
        None
    } else {
        Some(acquire_instance_lock(&args.database_path)?)
    };
    let conn = db::open_with_credit(db_path, args.credit)?;

    // Admin sessions (tower-sessions) in the same SQLite file, so
    // logins survive restarts. Ephemeral mode gets its own in-memory
    // store. Expired rows are swept hourly.
    let session_conn = if args.ephemeral {
        tower_sessions_rusqlite_store::tokio_rusqlite::Connection::open_in_memory().await?
    } else {
        tower_sessions_rusqlite_store::tokio_rusqlite::Connection::open(&args.database_path).await?
    };
    // Same busy_timeout as the main connection: a session write
    // colliding with an import/clock write must wait, not fail.
    session_conn
        .call_raw(|conn| conn.execute_batch("PRAGMA busy_timeout = 5000;"))
        .await??;
    let session_store = tower_sessions_rusqlite_store::RusqliteStore::new(session_conn);
    session_store.migrate().await?;
    if !args.ephemeral {
        // The session store may have (re)created WAL/SHM sidecars.
        db::tighten_permissions(&args.database_path);
    }

    // PIN epoch + verifier (see auth.rs): the verifier is HMACed
    // under a secret kept outside the database, and a PIN change
    // rotates the epoch and deletes stored sessions — which is why
    // this loads after the session store has migrated.
    let secret = auth::server_secret(db_path)?;
    let admin_auth =
        auth::AdminAuth::load(&conn, args.admin_pin.filter(|pin| !pin.is_empty()), &secret)?;
    let app_state = AppState::builder()
        .db(conn)
        .maybe_db_path(if args.ephemeral {
            None
        } else {
            Some(args.database_path.clone())
        })
        .auth(std::sync::Arc::new(admin_auth))
        .maybe_tls(tls_setup.as_ref().map(|setup| setup.info.clone()))
        .credit_enabled(args.credit)
        .build();
    {
        let store = session_store.clone();
        tokio::spawn(async move {
            use tower_sessions::ExpiredDeletion;
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
            loop {
                tick.tick().await;
                let _ = store.delete_expired().await;
            }
        });
    }

    tokio::spawn(state::run_engine(app_state.clone()));

    // Public routes: clock/dashboard/standings and read-only API.
    let public = Router::new()
        .route("/", get(pages::index))
        .route("/clock/{id}", get(pages::clock))
        .route("/tournaments/{id}/structure", get(pages::structure_sheet))
        .route("/profiles/{id}/structure", get(pages::structure_sheet))
        .route("/players/{id}", get(pages::player))
        .route("/seasons/{id}", get(pages::season))
        .route("/static/app.css", get(pages::app_css))
        .route("/static/app.js", get(pages::app_js))
        .route("/static/structure.js", get(pages::structure_js))
        // PWA (installable web app; the server still runs on the LAN host)
        .route("/manifest.webmanifest", get(pages::manifest))
        .route("/sw.js", get(pages::service_worker))
        .route("/offline.html", get(pages::offline))
        .route("/static/icons/icon-192.png", get(pages::icon_192))
        .route("/static/icons/icon-512.png", get(pages::icon_512))
        .route(
            "/static/icons/icon-maskable-512.png",
            get(pages::icon_maskable_512),
        )
        .route(
            "/static/icons/apple-touch-icon.png",
            get(pages::apple_touch_icon),
        )
        .route("/health", get(pages::health))
        .route("/api/tls", get(tls::status))
        .route("/api/features", get(api::features))
        .route("/cert.pem", get(tls::download_cert))
        .route("/favicon.ico", get(api::branding::favicon))
        // WebSocket clock feed
        .route("/ws/tournaments/{id}", get(pages::tournament_ws))
        // Read-only JSON API
        .route("/api/dashboard", get(api::dashboard))
        .route("/api/players", get(api::list_players))
        .route("/api/players/{id}", get(api::get_player))
        .route("/api/players/{id}/stats", get(api::player_stats))
        .route("/api/profiles", get(api::list_profiles))
        .route("/api/profiles/{id}", get(api::get_profile))
        .route("/api/seasons", get(api::list_seasons))
        .route("/api/seasons/{id}/standings", get(api::get_standings))
        .route(
            "/api/seasons/{id}/standings.csv",
            get(api::season_standings_csv),
        )
        .route("/api/tournaments", get(api::list_tournaments))
        .route("/api/tournaments/{id}", get(api::get_tournament))
        .route("/api/tournaments/{id}/state", get(api::get_state))
        .route(
            "/api/tournaments/{id}/results.csv",
            get(api::tournament_results_csv),
        )
        .route("/api/tournaments/{id}/deal", get(api::get_deal))
        .route("/api/branding", get(api::branding::branding_status))
        .route("/api/branding/logo", get(api::branding::serve_logo))
        // Custom event sounds: clock screens are public, so serving
        // is too; listing/uploading/deleting is admin-only below.
        .route("/api/sounds/{id}", get(api::sounds::serve));

    // Login/logout: public routes, but the POSTs are CSRF-guarded
    // like every other mutation.
    let auth_routes = Router::new()
        .route("/admin/login", get(pages::login).post(auth::login))
        .route("/admin/logout", post(auth::logout))
        .route_layer(axum::middleware::from_fn(auth::csrf_guard));

    // Admin pages: redirect to /admin/login without a session.
    let admin_pages = Router::new()
        .route("/admin", get(pages::admin_home))
        .route("/admin/data", get(pages::admin_data))
        .route("/admin/players", get(pages::admin_players))
        .route("/admin/profiles", get(pages::admin_profiles))
        .route("/admin/profiles/new", get(pages::admin_profile_edit))
        .route("/admin/profiles/{id}", get(pages::admin_profile_edit))
        .route("/admin/seasons", get(pages::admin_seasons))
        .route("/admin/sounds", get(pages::admin_sounds))
        .route("/admin/credit", get(pages::admin_credit))
        .route("/admin/tournaments", get(pages::admin_tournaments))
        .route("/admin/tournaments/{id}", get(pages::admin_control))
        .route_layer(axum::middleware::from_fn_with_state(
            app_state.clone(),
            auth::require_admin_page,
        ))
        // Optional-module guard runs first: with credit disabled the
        // credit page is a plain 404, signed in or not.
        .route_layer(axum::middleware::from_fn_with_state(
            app_state.clone(),
            api::credit::require_enabled,
        ));

    // Protected API: mutations, check-in desk, data transfer.
    // 401 JSON without a session.
    let admin_api = Router::new()
        .route("/api/data/export", get(api::transfer::export))
        .route(
            "/api/data/import",
            post(api::transfer::import)
                .layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .route("/api/players", post(api::create_player))
        .route(
            "/api/players/{id}",
            put(api::update_player).delete(api::delete_player),
        )
        .route("/api/profiles", post(api::create_profile))
        .route(
            "/api/profiles/{id}",
            put(api::update_profile).delete(api::delete_profile),
        )
        .route("/api/profiles/{id}/duplicate", post(api::duplicate_profile))
        .route("/api/seasons", post(api::create_season))
        .route(
            "/api/seasons/{id}",
            put(api::update_season).delete(api::delete_season),
        )
        .route("/api/tournaments", post(api::create_tournament))
        .route("/api/tournaments/{id}", delete(api::delete_tournament))
        .route(
            "/api/tournaments/{id}/duplicate",
            post(api::duplicate_tournament),
        )
        .route(
            "/api/tournaments/{id}/desk",
            get(api::arrivals).post(api::desk_action),
        )
        .route("/api/tournaments/{id}/clock", post(api::clock_control))
        .route("/api/tournaments/{id}/register", post(api::register_player))
        .route(
            "/api/tournaments/{id}/entries",
            post(api::add_entry_endpoint),
        )
        .route("/api/tournaments/{id}/bust", post(api::bust_player))
        .route("/api/tournaments/{id}/undo_bust", post(api::undo_bust))
        .route("/api/tournaments/{id}/set_finish", post(api::set_finish))
        .route("/api/tournaments/{id}/finalize", post(api::finalize))
        .route(
            "/api/tournaments/{id}/chip_counts",
            post(api::set_chip_counts),
        )
        .route("/api/tournaments/{id}/deal/apply", post(api::apply_deal))
        .route("/api/structure/generate", post(api::generate_structure))
        .route("/api/structure/plan", post(api::plan_structure))
        .route(
            "/api/branding/logo",
            post(api::branding::upload_logo)
                .delete(api::branding::remove_logo)
                .layer(axum::extract::DefaultBodyLimit::max(
                    api::branding::MAX_LOGO_BYTES + 64 * 1024,
                )),
        )
        .route(
            "/api/sounds",
            get(api::sounds::list).post(api::sounds::upload).layer(
                axum::extract::DefaultBodyLimit::max(api::sounds::MAX_SOUND_BYTES + 64 * 1024),
            ),
        )
        .route("/api/sounds/{id}", delete(api::sounds::delete))
        .route("/api/credit", get(api::credit::overview))
        .route("/api/credit/settings", put(api::credit::update_settings))
        .route(
            "/api/credit/statements.txt",
            get(api::credit::statements_all),
        )
        .route("/api/credit/players/{id}", get(api::credit::player_detail))
        .route(
            "/api/credit/players/{id}/account",
            put(api::credit::update_account),
        )
        .route(
            "/api/credit/players/{id}/transactions",
            post(api::credit::create_transaction),
        )
        .route(
            "/api/credit/players/{id}/transactions/{txn}/void",
            post(api::credit::void_transaction),
        )
        .route(
            "/api/credit/players/{id}/post-interest",
            post(api::credit::post_interest),
        )
        .route(
            "/api/credit/players/{id}/statement.txt",
            get(api::credit::statement),
        )
        .route(
            "/api/credit/players/{id}/import-statement",
            post(api::credit::import_statement),
        )
        .route(
            "/api/tournaments/{id}/credit",
            get(api::credit::tournament_credit),
        )
        .route_layer(axum::middleware::from_fn_with_state(
            app_state.clone(),
            auth::require_admin,
        ))
        // CSRF: cross-origin mutations are refused before auth, so a
        // hostile page cannot ride the admin's cookie (see auth.rs).
        .route_layer(axum::middleware::from_fn(auth::csrf_guard))
        // Optional-module guard runs first: with credit disabled
        // every credit route is a plain 404, signed in or not.
        .route_layer(axum::middleware::from_fn_with_state(
            app_state.clone(),
            api::credit::require_enabled,
        ));

    let app = public
        .merge(auth_routes)
        .merge(admin_pages)
        .merge(admin_api)
        .layer(axum::middleware::from_fn_with_state(
            app_state.clone(),
            request_guard,
        ))
        .with_state(app_state);

    if let Some(setup) = tls_setup {
        let listener = std::net::TcpListener::bind((args.bind, args.port))?;
        let addr = listener.local_addr()?;
        let port = addr.port();
        println!("poker-clock listening on https://{addr}  (db: {db_path})");
        if args.credit {
            println!("  host credit module: enabled (--credit)");
        }
        for ip in tls::lan_ips() {
            println!("  phones (installable app): https://{ip}:{port}/");
            if args.http_port != 0 {
                println!(
                    "  TV displays (plain HTTP): http://{ip}:{}/clock/<tournament-id>",
                    args.http_port
                );
            }
        }
        println!("  clock display:  https://<this-machine>:{port}/clock/<tournament-id>");
        println!("  admin:          https://<this-machine>:{port}/admin");
        println!(
            "  certificate:    {} ({})",
            setup.cert_path.display(),
            if setup.info.generated {
                "self-signed"
            } else {
                "provided"
            }
        );
        println!("  SHA-256 fingerprint: {}", setup.info.fingerprint);
        if setup.info.generated {
            println!("  Devices warn until they trust it once: Admin -> HTTPS has");
            println!("  the certificate download and per-device instructions.");
        }
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
        let mut http_bound_port = None;
        if args.http_port != 0 {
            // Dual publish: plain HTTP for TV browsers that can't
            // handle self-signed warnings. No redirect — TVs must
            // reach HTTP directly. By default the HTTP side is
            // public/read-only: admin, login and mutations are
            // HTTPS-only so the PIN and session cookie never cross
            // the LAN in cleartext (--http-admin opts back in).
            match tokio::net::TcpListener::bind((args.bind, args.http_port)).await {
                Ok(http_listener) => {
                    let http_addr = http_listener.local_addr()?;
                    http_bound_port = Some(http_addr.port());
                    if args.http_admin {
                        println!(
                            "  also serving plain HTTP on http://{http_addr} (TV displays + admin)"
                        );
                        eprintln!(
                            "warning: --http-admin allows admin login over plain HTTP; \
                             the PIN and session cookie cross the network in cleartext \
                             and a sniffed session is valid on HTTPS too"
                        );
                    } else {
                        println!(
                            "  also serving plain HTTP on http://{http_addr} \
                             (TV displays, public/read-only; admin is HTTPS-only)"
                        );
                    }
                    // Guard outside the session layer so it can strip
                    // cookies before sessions are read. Disabled only
                    // by the explicit --http-admin opt-in.
                    let http_app = app
                        .clone()
                        .layer(auth::session_layer(session_store.clone(), false))
                        .layer(axum::middleware::from_fn_with_state(
                            (port, !args.http_admin),
                            auth::http_public_only_guard,
                        ))
                        .into_make_service_with_connect_info::<std::net::SocketAddr>();
                    let mut http_shutdown = shutdown_rx.clone();
                    tokio::spawn(async move {
                        let served = axum::serve(http_listener, http_app)
                            .with_graceful_shutdown(async move {
                                let _ = http_shutdown.wait_for(|stop| *stop).await;
                            })
                            .await;
                        if let Err(err) = served {
                            eprintln!("warning: HTTP listener stopped: {err}");
                        }
                    });
                }
                Err(err) => {
                    eprintln!(
                        "warning: could not bind HTTP port {} ({err}); \
                         HTTPS only — TV displays unavailable",
                        args.http_port
                    );
                }
            }
        }
        // mDNS: friendly name for both listeners (best effort).
        let mut services = vec![mdns::AdvertisedService { tls: true, port }];
        if let Some(http_port) = http_bound_port {
            services.push(mdns::AdvertisedService {
                tls: false,
                port: http_port,
            });
        }
        let advertiser = register_mdns(&args.mdns_name, args.no_mdns, args.bind, &services);
        if let Some(advertiser) = &advertiser {
            println!(
                "  phones (installable app): https://{}:{port}/",
                advertiser.hostname
            );
            if let Some(http_port) = http_bound_port {
                println!(
                    "  TV displays (plain HTTP): http://{}:{http_port}/clock/<tournament-id>",
                    advertiser.hostname
                );
            }
        }
        let https_app = app.layer(auth::session_layer(session_store, true));
        let handle = axum_server::Handle::new();
        {
            let handle = handle.clone();
            tokio::spawn(async move {
                shutdown_signal().await;
                let _ = shutdown_tx.send(true);
                handle.graceful_shutdown(Some(std::time::Duration::from_secs(10)));
            });
        }
        // axum-server 0.9: from_tcp_rustls is fallible (socket options).
        let served = axum_server::from_tcp_rustls(listener, setup.config)?
            .handle(handle)
            .serve(https_app.into_make_service_with_connect_info::<std::net::SocketAddr>())
            .await;
        if let Some(advertiser) = advertiser {
            advertiser.shutdown();
        }
        served?;
    } else {
        let listener = tokio::net::TcpListener::bind((args.bind, args.port)).await?;
        let addr = listener.local_addr()?;
        let port = addr.port();
        println!("poker-clock listening on http://{addr}  (db: {db_path})");
        if args.credit {
            println!("  host credit module: enabled (--credit)");
        }
        println!("  clock display:  http://<this-machine>:{port}/clock/<tournament-id>");
        println!("  admin:          http://<this-machine>:{port}/admin");
        let advertiser = register_mdns(
            &args.mdns_name,
            args.no_mdns,
            args.bind,
            &[mdns::AdvertisedService { tls: false, port }],
        );
        if let Some(advertiser) = &advertiser {
            println!(
                "  mDNS name:      http://{}:{port}/  (clock: /clock/<tournament-id>)",
                advertiser.hostname
            );
        }
        let http_app = app.layer(auth::session_layer(session_store, false));
        let served = axum::serve(
            listener,
            http_app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown_signal())
        .await;
        if let Some(advertiser) = advertiser {
            advertiser.shutdown();
        }
        served?;
    }
    Ok(())
}
