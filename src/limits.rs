//! Sane upper bounds enforced at every input boundary (API, import,
//! structure generator). They are deliberately far above any real home
//! game, but small enough that aggregates over the maximum row counts
//! below can never overflow i64 in SQL `SUM` or Rust arithmetic:
//! worst case 100_000 entries × $100M = 10^15 cents, and
//! 100_000 entries × 10^9 chips = 10^14 chips, both ≪ i64::MAX.
//!
//! Anything beyond these is rejected with a 400 rather than stored.

/// Largest single money amount: $100,000,000 in cents.
pub const MAX_AMOUNT_CENTS: i64 = 10_000_000_000;
/// Largest single chip quantity (stack, blind, ante, chip count,
/// denomination): one billion chips.
pub const MAX_CHIPS: i64 = 1_000_000_000;
/// Longest single level/break, and largest paused remainder: 7 days.
pub const MAX_LEVEL_DURATION_SECS: i64 = 7 * 24 * 60 * 60;
/// Largest clock adjustment in one request: 7 days.
pub const MAX_ADJUST_SECS: i64 = MAX_LEVEL_DURATION_SECS;
/// Most rows in one blind structure.
pub const MAX_LEVELS: usize = 200;
/// Most registered players in one tournament.
pub const MAX_PLAYERS_PER_TOURNAMENT: usize = 10_000;
/// Most entries (buy-ins + rebuys + …) in one tournament.
pub const MAX_ENTRIES_PER_TOURNAMENT: usize = 100_000;
/// An individual payout can include contributions from the whole field.
pub const MAX_POOL_CENTS: i64 = MAX_AMOUNT_CENTS * MAX_ENTRIES_PER_TOURNAMENT as i64;
/// Most bounty events / arrivals in one tournament.
pub const MAX_EVENTS_PER_TOURNAMENT: usize = 100_000;
/// Per-player rebuy/re-entry cap setting ceiling (0 still = unlimited,
/// bounded by MAX_ENTRIES_PER_TOURNAMENT overall).
pub const MAX_ENTRY_CAP: i64 = 1_000;
/// Chip denominations in one profile / generator request.
pub const MAX_DENOMINATIONS: usize = 64;
/// Mystery prize denominations in one profile.
pub const MAX_MYSTERY_PRIZES: usize = 1_000;
/// Places in a custom payout table.
pub const MAX_PAYOUT_PLACES: usize = 100;
/// Places in a points table.
pub const MAX_POINTS_PLACES: usize = 100;
/// Places the auto payout table may generate for a huge field
/// (runtime math only; custom tables are capped tighter above).
pub const MAX_AUTO_PAYOUT_PLACES: usize = 1_000;
/// Season "best N results" ceiling.
pub const MAX_BEST_N_RESULTS: i64 = 10_000;
/// Hands counted in one hand-for-hand stretch.
pub const MAX_H4H_HANDS: i64 = 1_000_000;
/// Points values (formula inputs and recorded results).
pub const MAX_POINTS: f64 = 1_000_000.0;

// Import archive ceilings (the 64 MiB file cap alone allowed ~10^5–10^6
// rows to be merged under the database lock).
pub const MAX_IMPORT_PLAYERS: usize = 100_000;
pub const MAX_IMPORT_PROFILES: usize = 1_000;
pub const MAX_IMPORT_SEASONS: usize = 1_000;
pub const MAX_IMPORT_TOURNAMENTS: usize = 5_000;

/// Credit ledger ceilings: transactions per player in one import,
/// and rows accepted from one imported statement file.
pub const MAX_CREDIT_TRANSACTIONS: usize = 100_000;
pub const MAX_CREDIT_IMPORT_ROWS: usize = 100_000;

/// Settle-up ceilings: persisted settlement rows in one import.
pub const MAX_SETTLEMENTS: usize = 100_000;

/// Cash-game ceilings: seats at one table, and import archive rows
/// (sessions, seats and entries across the whole file).
pub const MAX_CASH_SEATS: i64 = 20;
pub const MAX_CASH_SESSIONS: usize = 10_000;
pub const MAX_CASH_SEAT_ROWS: usize = 100_000;
pub const MAX_CASH_ENTRIES: usize = 100_000;

// Custom sound library ceilings. The total keeps an all-data export
// (base64 inflates by 4/3) comfortably inside the 64 MiB import cap.
pub const MAX_SOUND_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_SOUNDS: usize = 64;
pub const MAX_SOUND_LIBRARY_BYTES: usize = 24 * 1024 * 1024;
pub const MAX_SOUND_NAME_CHARS: usize = 100;

// String ceilings, in characters.
pub const MAX_NAME_CHARS: usize = 200;
pub const MAX_EMAIL_CHARS: usize = 320;
/// Payment handle (PayPal.Me name, Interac email/phone, free text).
pub const MAX_PAYMENT_HANDLE_CHARS: usize = 320;
pub const MAX_NOTES_CHARS: usize = 5_000;
pub const MAX_SCHEDULED_CHARS: usize = 64;
pub const MAX_GAME_CHARS: usize = 50;
pub const MAX_DATE_CHARS: usize = 32;

/// Epoch seconds accepted in imported timestamps: 1970..=2100.
pub const MAX_TIMESTAMP: i64 = 4_102_444_800;

pub fn str_ok(s: &str, max_chars: usize) -> bool {
    s.chars().count() <= max_chars
}

pub fn timestamp_ok(t: i64) -> bool {
    (0..=MAX_TIMESTAMP).contains(&t)
}
