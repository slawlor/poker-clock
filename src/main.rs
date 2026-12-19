//! Poker tournament clock: single binary, SQLite, web UI + WebSocket clock.

// The live-state json! literal in state.rs outgrew the default limit.
#![recursion_limit = "256"]

mod api;
mod db;
mod money;
mod pages;
mod state;
mod structure;

use axum::routing::{get, post, put};
use axum::Router;
use clap::Parser;
use state::AppState;
use std::net::IpAddr;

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
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let db_path = if args.ephemeral {
        ":memory:"
    } else {
        &args.database_path
    };
    let app_state = AppState::builder()
        .db(db::open(db_path)?)
        .maybe_admin_pin(args.admin_pin.filter(|pin| !pin.is_empty()))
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

    let listener = tokio::net::TcpListener::bind((args.bind, args.port)).await?;
    let addr = listener.local_addr()?;
    let port = addr.port();
    println!("poker-clock listening on http://{addr}  (db: {db_path})");
    println!("  clock display:  http://<this-machine>:{port}/clock/<tournament-id>");
    println!("  admin:          http://<this-machine>:{port}/admin");
    axum::serve(listener, app).await?;
    Ok(())
}
