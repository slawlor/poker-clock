//! Poker tournament clock: single binary, SQLite, web UI + WebSocket clock.

// The live-state json! literal in state.rs outgrew the default limit.
#![recursion_limit = "256"]

mod api;
mod db;
mod money;
mod pages;
mod state;
mod structure;
mod tls;

use axum::routing::{get, post, put};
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

    /// With --tls, also serve plain HTTP on this port (same app).
    /// TV displays (Chromecast / Fire Stick browsers) can't click
    /// through self-signed warnings with a remote, so they use HTTP
    /// while phones use HTTPS. 0 disables the HTTP listener.
    #[arg(long, env = "HTTP_PORT", default_value_t = 3001)]
    http_port: u16,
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
            )
            .await?,
        )
    } else {
        None
    };

    let app_state = AppState::builder()
        .db(db::open(db_path)?)
        .maybe_admin_pin(args.admin_pin.filter(|pin| !pin.is_empty()))
        .maybe_tls(tls_setup.as_ref().map(|setup| setup.info.clone()))
        .build();

    tokio::spawn(state::run_engine(app_state.clone()));

    let app = Router::new()
        // Pages
        .route("/", get(pages::index))
        .route("/clock/{id}", get(pages::clock))
        .route("/tournaments/{id}/structure", get(pages::structure_sheet))
        .route("/profiles/{id}/structure", get(pages::structure_sheet))
        .route("/players/{id}", get(pages::player))
        .route("/seasons/{id}", get(pages::season))
        .route("/admin", get(pages::admin_home))
        .route("/admin/login", get(pages::login).post(api::login))
        .route("/admin/data", get(pages::admin_data))
        .route("/admin/players", get(pages::admin_players))
        .route("/admin/profiles", get(pages::admin_profiles))
        .route("/admin/profiles/new", get(pages::admin_profile_edit))
        .route("/admin/profiles/{id}", get(pages::admin_profile_edit))
        .route("/admin/seasons", get(pages::admin_seasons))
        .route("/admin/tournaments", get(pages::admin_tournaments))
        .route("/admin/tournaments/{id}", get(pages::admin_control))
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
        .route("/cert.pem", get(tls::download_cert))
        .route("/favicon.ico", get(api::branding::favicon))
        // WebSocket clock feed
        .route("/ws/tournaments/{id}", get(pages::tournament_ws))
        // JSON API
        .route("/api/data/export", get(api::transfer::export))
        .route(
            "/api/data/import",
            post(api::transfer::import)
                .layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .route("/api/dashboard", get(api::dashboard))
        .route(
            "/api/players",
            get(api::list_players).post(api::create_player),
        )
        .route(
            "/api/players/{id}",
            get(api::get_player)
                .put(api::update_player)
                .delete(api::delete_player),
        )
        .route("/api/players/{id}/stats", get(api::player_stats))
        .route(
            "/api/profiles",
            get(api::list_profiles).post(api::create_profile),
        )
        .route(
            "/api/profiles/{id}",
            get(api::get_profile)
                .put(api::update_profile)
                .delete(api::delete_profile),
        )
        .route("/api/profiles/{id}/duplicate", post(api::duplicate_profile))
        .route(
            "/api/seasons",
            get(api::list_seasons).post(api::create_season),
        )
        .route(
            "/api/seasons/{id}",
            put(api::update_season).delete(api::delete_season),
        )
        .route("/api/seasons/{id}/standings", get(api::get_standings))
        .route(
            "/api/seasons/{id}/standings.csv",
            get(api::season_standings_csv),
        )
        .route(
            "/api/tournaments",
            get(api::list_tournaments).post(api::create_tournament),
        )
        .route(
            "/api/tournaments/{id}",
            get(api::get_tournament).delete(api::delete_tournament),
        )
        .route(
            "/api/tournaments/{id}/desk",
            get(api::arrivals).post(api::desk_action),
        )
        .route("/api/tournaments/{id}/state", get(api::get_state))
        .route(
            "/api/tournaments/{id}/results.csv",
            get(api::tournament_results_csv),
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
        .route("/api/tournaments/{id}/deal", get(api::get_deal))
        .route("/api/tournaments/{id}/deal/apply", post(api::apply_deal))
        .route("/api/structure/generate", post(api::generate_structure))
        .route("/api/branding", get(api::branding::branding_status))
        .route(
            "/api/branding/logo",
            get(api::branding::serve_logo)
                .post(api::branding::upload_logo)
                .delete(api::branding::remove_logo)
                .layer(axum::extract::DefaultBodyLimit::max(
                    api::branding::MAX_LOGO_BYTES + 64 * 1024,
                )),
        )
        .with_state(app_state);

    if let Some(setup) = tls_setup {
        let listener = std::net::TcpListener::bind((args.bind, args.port))?;
        let addr = listener.local_addr()?;
        let port = addr.port();
        println!("poker-clock listening on https://{addr}  (db: {db_path})");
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
        if args.http_port != 0 {
            // Dual publish: the same app over plain HTTP for TV
            // browsers that can't handle self-signed warnings.
            // No redirect — TVs must reach HTTP directly.
            match tokio::net::TcpListener::bind((args.bind, args.http_port)).await {
                Ok(http_listener) => {
                    let http_addr = http_listener.local_addr()?;
                    println!("  also serving plain HTTP on http://{http_addr} (TV displays)");
                    let http_app = app.clone();
                    tokio::spawn(async move {
                        if let Err(err) = axum::serve(http_listener, http_app).await {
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
        axum_server::from_tcp_rustls(listener, setup.config)
            .serve(app.into_make_service())
            .await?;
    } else {
        let listener = tokio::net::TcpListener::bind((args.bind, args.port)).await?;
        let addr = listener.local_addr()?;
        let port = addr.port();
        println!("poker-clock listening on http://{addr}  (db: {db_path})");
        println!("  clock display:  http://<this-machine>:{port}/clock/<tournament-id>");
        println!("  admin:          http://<this-machine>:{port}/admin");
        axum::serve(listener, app).await?;
    }
    Ok(())
}
