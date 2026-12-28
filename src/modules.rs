//! Optional feature modules: which major features a deployment
//! runs. Everything is enabled by default except the host credit
//! ledger, which most deployments never need.
//!
//! Resolution follows the usual precedence (CLI flag, then
//! environment, then TOML `[modules]`, then default) and lives
//! in config.rs; this
//! module owns the resolved shape, the per-module override shape,
//! dependency rules and the route-to-module mapping the guard
//! middleware uses.
//!
//! Gating is uniform: a disabled module's pages and API routes
//! return 404 before auth, its nav links and admin cards are
//! hidden (via `/api/features`), exports omit its data and imports
//! skip its sections with a note. Add-on modules (credit, cash)
//! also create their tables only while enabled; tables are never
//! dropped on disable, so re-enabling restores the data. The
//! tournament/season tables are the original core schema and are
//! always created (empty tables are harmless, and roster/stats/
//! transfer code reads them unconditionally); for those modules
//! gating is routes, UI and transfer only.
//!
//! Players/roster, auth, help, data transfer and branding are
//! core, not modules: everything depends on the roster, and the
//! logo shows on every surface. Custom sounds are clock dressing,
//! so their admin surfaces gate with `tournaments`.

/// Resolved module switches for one deployment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Modules {
    /// Tournament clock, profiles/templates, structure planner,
    /// seating, custom sounds admin. The original core.
    pub tournaments: bool,
    /// Cash-game sessions (seats, waitlist, buy-ins, cash-outs).
    pub cash: bool,
    /// Host credit ledger (player bank). Off by default.
    pub credit: bool,
    /// Seasons: points formulas and standings. Requires
    /// `tournaments` (standings derive from tournament results).
    pub seasons: bool,
    /// Casting the clock to a TV. Requires `tournaments` (the
    /// clock page is what gets cast).
    pub casting: bool,
}

impl Default for Modules {
    fn default() -> Self {
        Self {
            tournaments: true,
            cash: true,
            credit: false,
            seasons: true,
            casting: true,
        }
    }
}

impl Modules {
    /// Seasons as actually served: off when tournaments are off,
    /// whatever the raw switch says.
    pub fn seasons_effective(&self) -> bool {
        self.seasons && self.tournaments
    }

    /// Casting as actually served: off when tournaments are off.
    pub fn casting_effective(&self) -> bool {
        self.casting && self.tournaments
    }

    /// Mixed nights (a cash session linked to a tournament, with
    /// combined nets/settle-up) are not a module of their own:
    /// they exist exactly while both cash and tournaments are on.
    pub fn mixed_effective(&self) -> bool {
        self.cash && self.tournaments
    }

    /// Dependency warnings for the config/startup banner: a module
    /// switched on whose prerequisite is off is served as off, and
    /// the operator should hear about it rather than guess.
    pub fn dependency_warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        if self.seasons && !self.tournaments {
            warnings.push(
                "modules: seasons is enabled but tournaments is disabled; \
                 seasons needs tournaments, so season pages and routes are off"
                    .into(),
            );
        }
        if self.casting && !self.tournaments {
            warnings.push(
                "modules: casting is enabled but tournaments is disabled; \
                 casting needs the tournament clock, so casting is off"
                    .into(),
            );
        }
        warnings
    }

    /// Whether the module that owns `path` is enabled. Paths owned
    /// by no module (core) are always allowed. This is the single
    /// route-to-module map; the guard middleware 404s when it
    /// returns false.
    pub fn path_enabled(&self, path: &str) -> bool {
        // Mixed-night routes need both source modules; checked
        // first so neither single-module prefix can claim them.
        if is_mixed_path(path) {
            return self.mixed_effective();
        }
        if is_credit_path(path) {
            return self.credit;
        }
        if is_cash_path(path) {
            return self.cash;
        }
        if is_seasons_path(path) {
            return self.seasons_effective();
        }
        if is_casting_path(path) {
            return self.casting_effective();
        }
        if is_tournaments_path(path) {
            return self.tournaments;
        }
        true
    }
}

/// CLI/env override layer for modules: `None` = not given.
#[derive(Debug, Default, Clone, Copy)]
pub struct ModuleOverrides {
    pub tournaments: Option<bool>,
    pub cash: Option<bool>,
    pub credit: Option<bool>,
    pub seasons: Option<bool>,
    pub casting: Option<bool>,
}

fn is_mixed_path(path: &str) -> bool {
    path == "/api/mixed" || path.starts_with("/api/mixed/")
}

fn is_credit_path(path: &str) -> bool {
    path == "/admin/credit"
        || path == "/api/credit"
        || path.starts_with("/api/credit/")
        || (path.starts_with("/api/tournaments/") && path.ends_with("/credit"))
}

fn is_cash_path(path: &str) -> bool {
    path == "/admin/cash"
        || path == "/admin/cash/drawer"
        || path == "/api/cash"
        || path.starts_with("/api/cash/")
}

fn is_seasons_path(path: &str) -> bool {
    path == "/admin/seasons"
        || path.starts_with("/admin/seasons/")
        || path.starts_with("/seasons/")
        || path == "/api/seasons"
        || path.starts_with("/api/seasons/")
}

fn is_casting_path(path: &str) -> bool {
    // The cast picker API. The /tv kiosk page itself gates with
    // tournaments (below): it is a clock picker, useful on any TV
    // browser even with casting switched off.
    path == "/api/cast" || path.starts_with("/api/cast/")
}

fn is_tournaments_path(path: &str) -> bool {
    path == "/admin/tournaments"
        || path.starts_with("/admin/tournaments/")
        || path == "/admin/profiles"
        || path.starts_with("/admin/profiles/")
        // Custom sounds are clock dressing: admin surfaces gate
        // with tournaments. Serving a sound to a clock screen
        // (/api/sounds/{id}, public) is a tournament path too —
        // with no clock there is nothing to play it on.
        || path == "/admin/sounds"
        || path == "/api/sounds"
        || path.starts_with("/api/sounds/")
        || path.starts_with("/clock/")
        // Public seat lookup (QR target) is tournament seating.
        || path.starts_with("/seat/")
        || path == "/tv"
        || path.starts_with("/ws/tournaments/")
        || path.starts_with("/tournaments/")
        || path.starts_with("/profiles/")
        || path == "/api/tournaments"
        || path.starts_with("/api/tournaments/")
        || path == "/api/profiles"
        || path.starts_with("/api/profiles/")
        || path.starts_with("/api/structure/")
        // Event credit accrues from tournament entries, so its
        // ledger gates with tournaments — not with the optional
        // host credit module. The per-profile amount is the toggle.
        || path == "/admin/event-credit"
        || path == "/api/event-credit"
        || path.starts_with("/api/event-credit/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_all_on_except_credit() {
        let m = Modules::default();
        assert!(m.tournaments && m.cash && m.seasons && m.casting);
        assert!(!m.credit);
        assert!(m.dependency_warnings().is_empty());
    }

    #[test]
    fn dependents_need_tournaments() {
        let m = Modules {
            tournaments: false,
            ..Modules::default()
        };
        assert!(!m.seasons_effective());
        assert!(!m.casting_effective());
        assert_eq!(m.dependency_warnings().len(), 2);
        // Cash and credit stand alone.
        assert!(m.cash);
        assert!(m.path_enabled("/api/cash/sessions"));
        assert!(!m.path_enabled("/api/seasons"));
        assert!(!m.path_enabled("/api/cast/devices"));
    }

    #[test]
    fn path_mapping_covers_modules_and_leaves_core_alone() {
        let off = Modules {
            tournaments: false,
            cash: false,
            credit: false,
            seasons: false,
            casting: false,
        };
        for path in [
            "/admin/tournaments",
            "/admin/tournaments/3",
            "/admin/profiles",
            "/admin/profiles/new",
            "/admin/sounds",
            "/api/sounds",
            "/api/sounds/1",
            "/clock/3",
            "/seat/3",
            "/api/tournaments/3/seats",
            "/ws/tournaments/3",
            "/tournaments/3/structure",
            "/profiles/2/structure",
            "/api/tournaments",
            "/api/tournaments/3/state",
            "/api/profiles/2",
            "/api/structure/plan",
            "/admin/event-credit",
            "/api/event-credit",
            "/api/event-credit/players/3",
            "/admin/cash",
            "/api/cash/sessions",
            // Settle-up gates per source: cash settle with cash,
            // tournament settle with tournaments.
            "/api/cash/sessions/3/settle",
            "/api/cash/sessions/3/settle.txt",
            "/api/tournaments/3/settle",
            "/api/tournaments/3/settle/generate",
            // Mixed nights need cash AND tournaments.
            "/api/mixed/tournaments/3",
            "/api/mixed/tournaments/3/link",
            "/api/mixed/cash-sessions/3/combined",
            "/api/mixed/cash-sessions/3/settle",
            "/admin/credit",
            "/api/credit",
            "/api/credit/players/1",
            "/api/tournaments/3/credit",
            "/admin/seasons",
            "/seasons/2",
            "/api/seasons/2/standings",
            "/api/cast/devices",
            "/tv",
        ] {
            assert!(!off.path_enabled(path), "{path} should be gated off");
        }
        for path in [
            "/",
            "/admin",
            "/admin/players",
            "/admin/data",
            "/admin/login",
            "/api/players",
            "/api/players/1/stats",
            "/api/dashboard",
            "/api/features",
            "/api/data/export",
            "/api/branding",
            "/help",
            "/help/tournaments",
            "/health",
        ] {
            assert!(off.path_enabled(path), "{path} is core, always on");
        }
        // Credit inside a tournament path belongs to credit, not
        // tournaments: credit on + tournaments off still serves it
        // (the handler 404s on its own if the tournament is gone).
        // Cash-only deployment: cash settle-up serves, tournament
        // settle-up 404s, and vice versa.
        let cash_only = Modules {
            tournaments: false,
            cash: true,
            ..off
        };
        assert!(cash_only.path_enabled("/api/cash/sessions/3/settle"));
        assert!(!cash_only.path_enabled("/api/tournaments/3/settle"));
        assert!(!cash_only.path_enabled("/api/mixed/cash-sessions/3/combined"));
        assert!(!cash_only.mixed_effective());
        let tournaments_only = Modules {
            tournaments: true,
            cash: false,
            ..off
        };
        assert!(tournaments_only.path_enabled("/api/tournaments/3/settle"));
        assert!(!tournaments_only.path_enabled("/api/cash/sessions/3/settle"));
        assert!(!tournaments_only.path_enabled("/api/mixed/tournaments/3/link"));
        assert!(!tournaments_only.mixed_effective());
        let both = Modules::default();
        assert!(both.mixed_effective());
        assert!(both.path_enabled("/api/mixed/cash-sessions/3/settle"));
        let credit_only = Modules {
            tournaments: false,
            credit: true,
            ..off
        };
        assert!(credit_only.path_enabled("/api/tournaments/3/credit"));
        assert!(!credit_only.path_enabled("/api/tournaments/3/state"));
    }
}
