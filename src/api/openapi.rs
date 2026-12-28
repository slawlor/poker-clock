//! The REST contract shares the starter importer’s validated schemas. Serve
//! the same serialized bytes to Swagger UI and non-browser clients.
use axum::http::header;
use serde_json::{json, Value};
use std::sync::OnceLock;

pub async fn document() -> impl axum::response::IntoResponse {
    static JSON: OnceLock<String> = OnceLock::new();
    (
        [(header::CONTENT_TYPE, "application/json")],
        JSON.get_or_init(|| spec().to_string()).as_str(),
    )
}

fn reference(name: &str) -> Value {
    json!({"$ref":format!("#/components/schemas/{name}")})
}

fn array(item: Value) -> Value {
    json!({"type":"array","items":item})
}

fn object(properties: Value, required: &[&str]) -> Value {
    let mut schema = json!({"type":"object","properties":properties});
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    schema
}

fn choices(values: &[&str]) -> Value {
    json!({"type":"string","enum":values})
}

fn schemas(s: &mut Value) {
    let int = json!({"type":"integer","format":"int64"});
    let nullable = json!({"type":"integer","format":"int64","nullable":true});
    let text = json!({"type":"string"});
    let flag = json!({"type":"boolean"});
    let row = json!({"type":"object"});
    let rows = array(row.clone());
    let confirm = json!({"type":"boolean","default":false,"description":"Only after reviewing the warnings in a 409 response."});
    s["Error"] = object(
        json!({"error":text,"warnings":array(text.clone()),"requires_confirmation":flag}),
        &["error"],
    );
    s["PromoRules"] = object(
        json!({"name":text,"kind":choices(&["high_hand","bad_beat","progressive","royal_flush","splash_pot","hot_seat","attendance","target","finale","custom"]),"rules":text,"prize_cents":int,"reserve_cents":int,"first_end":int,"interval_minutes":int,"split_ties":flag,"minimum_rank":int,"loser_percent":int,"winner_percent":int}),
        &[
            "name",
            "kind",
            "rules",
            "prize_cents",
            "reserve_cents",
            "first_end",
            "interval_minutes",
            "split_ties",
            "minimum_rank",
            "loser_percent",
            "winner_percent",
        ],
    );
    s["PromoChange"] = object(
        json!({"action":choices(&["create","contribute","rollover","allocate","claim","award","draw","pay","reverse","publish","archive"]),"rules":reference("PromoRules"),"fund":int,"destination":int,"cents":int,"note":text,"tournament_id":int,"entries":int,"slices":array(object(json!({"fund":int,"cents":int}),&["fund","cents"])),"player":int,"players":array(int.clone()),"table":int,"cards":text,"round":int,"award":int,"event":int,"reason":text,"visible":flag,"entrants":array(object(json!({"player":int,"tickets":int}),&["player","tickets"])),"winner":int,"draw":int}),
        &["action"],
    );
    s["PromoRequest"] = object(
        json!({"revision":int,"change":reference("PromoChange")}),
        &["revision", "change"],
    );
    s["PromoRequest"]["example"] = json!({"revision":0,"change":{"action":"create","rules":{"kind":"high_hand","name":"Friday best hand","rules":"Show both cards","prize_cents":2500,"reserve_cents":0,"first_end":0,"interval_minutes":30,"minimum_rank":0,"split_ties":true,"loser_percent":50,"winner_percent":25}}});
    s["PromoBackup"] = object(
        json!({"version":int,"players":row,"tournaments":{"type":"object","additionalProperties":object(json!({"name":text,"game":text,"created_at":int,"buyin_cents":int}),&["name","game","created_at","buyin_cents"])},"events":array(object(json!({"at":int,"change":reference("PromoChange")}),&["at","change"]))}),
        &["version", "players", "events"],
    );
    s["PromoBook"] = object(json!({"now":int,"book":row}), &["now", "book"]);
    s["PromoBoard"] = object(json!({"now":int,"funds":rows}), &["now", "funds"]);
    s["PromoImport"] = object(
        json!({"applied":flag,"funds":int,"events":int}),
        &["applied", "funds", "events"],
    );
    s["DrawerCount"] = object(
        json!({"opening_cents":int,"counted_cents":int,"other_cents":int,"label":text,"note":text,"sessions":array(int.clone()),"tournaments":array(int.clone()),"promotions":array(int.clone()),"review":text}),
        &[
            "label",
            "opening_cents",
            "counted_cents",
            "other_cents",
            "note",
            "sessions",
            "tournaments",
            "promotions",
        ],
    );
    s["DrawerHistory"] = object(
        json!({"history":rows,"promotions":row}),
        &["history", "promotions"],
    );
    s["DrawerReview"] = object(
        json!({"review":text,"snapshot":row}),
        &["review", "snapshot"],
    );
    s["GameNight"] = object(
        json!({"label":text,"starts_at":int,"invitation":text,"guests":array(object(json!({"player_id":int,"response":choices(&["invited","yes","maybe","no"])}),&["player_id","response"])),"tournament_id":nullable,"published":flag,"games":array(text.clone()),"mode":choices(&["level","manual","orbit","hands","minutes"]),"interval":int,"offset":int,"hands":int}),
        &[
            "label",
            "starts_at",
            "invitation",
            "guests",
            "published",
            "games",
            "mode",
            "interval",
            "offset",
            "hands",
        ],
    );
    s["NightRequest"] = object(
        json!({"id":nullable,"revision":int,"night":reference("GameNight"),"repeats":array(int.clone())}),
        &["night", "revision", "repeats"],
    );
    s["NightId"] = object(json!({"id":int,"revision":int}), &["id", "revision"]);
    s["Nights"] = object(
        json!({"nights":array(reference("NightRequest"))}),
        &["nights"],
    );
    s["Rotation"] = object(
        json!({"now":int,"rotation":object(json!({"current":text,"next":text,"id":int,"change_at":nullable}),&["current","next","id"])}),
        &["now", "rotation"],
    );
    s["Ok"] = object(json!({"ok":flag}), &["ok"]);
    s["Login"] = object(
        json!({"pin":{"type":"string","format":"password","writeOnly":true}}),
        &["pin"],
    );
    s["Features"] = object(
        json!({"cash":flag,"credit":flag,"tournaments":flag,"mixed":flag,"seasons":flag,"casting":flag}),
        &[],
    );
    s["Tls"] = object(
        json!({"enabled":flag,"fingerprint":text,"cert_url":text,"generated":flag,"sans":array(text.clone())}),
        &[],
    );
    s["Update"] = object(
        json!({"enabled":flag,"current_version":text,"update_available":flag,"dismissed":flag}),
        &[],
    );
    s["Dismiss"] = object(json!({"version":text}), &["version"]);
    s["Search"] = array(object(
        json!({"chapter":text,"chapter_url":text,"section":text,"url":text,"snippet_html":text,"score":int}),
        &[],
    ));
    s["Dashboard"] = object(
        json!({"live":array(reference("State")),"upcoming":rows,"recent":rows,"profiles":rows,"standings_top":rows}),
        &[],
    );

    // The REST handlers use local IDs and accept sound assignments. Never
    // modify the closed allowlists that validate starter batches.
    s["DisplayOptions"] = s["Options"].clone();
    s["DisplayOptions"]["properties"]["layout"] = choices(&["", "hero", "broadcast"]);
    s["EventLevel"] = s["Level"].clone();
    s["EventLevel"]["properties"]["level_no"] = int.clone();
    s["EventLevel"]["properties"]["play_level_no"] = nullable.clone();
    s["DisplayOptions"]["properties"]["sounds"] =
        json!({"type":"object","additionalProperties":nullable});
    for (key, name) in [
        ("players", "Player"),
        ("profiles", "Profile"),
        ("seasons", "Season"),
    ] {
        let mut props = s[key]["properties"].clone();
        props.as_object_mut().unwrap().remove("external_id");
        let input = format!("{name}Input");
        let mut required = vec!["name"];
        if name == "Profile" {
            props["options"] = reference("DisplayOptions");
            props["levels"]["items"] = reference("EventLevel");
            required.push("levels");
            let mut event = props.clone();
            event.as_object_mut().unwrap().remove("notes");
            event["profile_id"] = int.clone();
            event["season_id"] = nullable.clone();
            event["scheduled_at"] = text.clone();
            s["Schedule"] = object(event, &["profile_id"]);
            s["Schedule"]["example"] = json!({"profile_id":1,"name":"Friday night"});
        }
        s[&input] = object(props.clone(), &required);
        props["id"] = int.clone();
        if name == "Player" {
            // Response/export identity only; never accepted as input.
            props["portable_id"] = text.clone();
        }
        if name == "Season" {
            props["points_formula"]["nullable"] = json!(true);
        }
        s[name] = object(props, &["id", "name"]);
        s[&format!("{name}Result")] = object(
            json!({(name.to_lowercase()):reference(name)}),
            &[&name.to_lowercase()],
        );
        s[&format!("{name}List")] = object(json!({(key):array(reference(name))}), &[key]);
    }
    s["SeasonList"]["properties"]["active_season_id"] = nullable.clone();
    s["PlayerInput"]["example"] = json!({"name":"Alex Morgan","nickname":"Ace"});
    s["ProfileInput"]["example"] = json!({"name":"Friday PLO","game":"PLO","buyin_cents":10000,"starting_stack":20000,
        "levels":[{"small_blind":100,"big_blind":100,"ante":0,"duration_secs":1200},{"small_blind":200,"big_blind":200,"ante":0,"duration_secs":1200}]});
    s["SeasonInput"]["example"] = json!({"name":"Winter series","best_n_results":8});
    s["PlayerStats"] = object(
        json!({"player":reference("Player"),"history":rows,"summary":row}),
        &[],
    );
    s["Standings"] = object(
        json!({"season":reference("Season"),"standings":rows,"tournaments":rows}),
        &[],
    );
    let mut tournament = s["Schedule"]["properties"].clone();
    tournament.as_object_mut().unwrap().remove("levels");
    tournament["id"] = int.clone();
    tournament["profile_id"] = nullable.clone();
    tournament["status"] = text.clone();
    tournament["created_at"] = int.clone();
    tournament["finished_at"] = nullable.clone();
    tournament["current_level"] = int.clone();
    tournament["entries"] = int.clone();
    tournament["players_remaining"] = int.clone();
    s["Tournament"] = object(tournament, &["id", "name"]);
    s["TournamentList"] = object(
        json!({"tournaments":array(reference("Tournament"))}),
        &["tournaments"],
    );
    s["TournamentResult"] = object(
        json!({"tournament":reference("Tournament"),"state":reference("State")}),
        &["tournament"],
    );
    s["Participant"] = object(
        json!({"player_id":int,"name":text,"nickname":text,"alive":flag,"chip_count":int,"seat":int,
        "entries":int,"bounties_won":int,"bounty_cents":int,"payout_cents":int,"spent_cents":int,"finish_position":nullable,
        "points":{"type":"number"},"eliminated_by_player_id":nullable}),
        &["player_id", "name"],
    );
    s["State"] = object(
        json!({"id":int,"name":text,"status":text,"game":text,"current_level":reference("EventLevel"),"seconds_remaining":int,
        "server_now":int,"level_ends_at":nullable,"registration_open":flag,"players_remaining":int,"total_entries":int,
        "prize_pool_cents":int,"bounty_pool_cents":int,"players":array(reference("Participant")),
        "payouts":array(object(json!({"place":int,"amount_cents":int}), &[])),"levels":array(reference("EventLevel")),"options":reference("DisplayOptions"),
        "undo_token":text}),
        &["id", "status"],
    );
    s["Seats"] = object(
        json!({"players":array(object(json!({"name":text,"nickname":text,"alive":flag,"table":nullable,"seat":nullable,"finish_position":nullable}), &[])),"tournament":row}),
        &[],
    );
    s["Arrivals"] = object(
        json!({"arrivals":array(object(json!({"player_id":int,"name":text,"waiting":flag}), &[]))}),
        &[],
    );
    s["Register"] = object(json!({"name":text,"player_id":int}), &[]);
    s["Register"]["example"] = json!({"player_id":1});
    s["Register"]["anyOf"] = json!([{"required":["player_id"]},{"required":["name"]}]);
    s["Clock"] = object(
        json!({"action":choices(&["start","pause","resume","next_level","prev_level","set_level","adjust_seconds","hand_for_hand_on","next_hand","hand_for_hand_off","dismiss_clock_notice","cancel","finish"]),
        "level":{"type":"integer","description":"One-based row for set_level."},
        "seconds":{"type":"integer","description":"Signed delta for adjust_seconds."}}),
        &["action"],
    );
    s["Clock"]["example"] = json!({"action":"pause"});
    let mut desk = json!({"action":choices(&["checkin","wait","remove","appearance","draw","edit_level"]),
        "player_id":int,"name":text,"size":int,"row":int,"original":row,"duration_secs":int,"small_blind":int,"big_blind":int,"ante":int});
    for field in [
        "theme",
        "layout",
        "brand",
        "background",
        "accent",
        "countdown",
        "locale",
        "time_zone",
        "time_format",
        "hide_finish",
        "voice_announcements",
        "panels_enabled",
        "seat_qr_enabled",
        "voice_rate",
        "panel_interval_secs",
    ] {
        desk[field] = s["DisplayOptions"]["properties"][field].clone();
    }
    s["Desk"] = object(desk, &["action"]);
    s["Desk"]["description"] = json!("Check in or wait by player_id or name. Remove by player_id. Draw with table size. Appearance patches display fields. For edit_level supply the upcoming one-based row, its original level object including level_no (omit play_level_no), duration_secs and all blinds and ante for a play level.");
    s["Desk"]["example"] = json!({"action":"appearance","hide_finish":true,"seat_qr_enabled":true});
    s["Entry"] = object(
        json!({"player_id":int,"kind":choices(&["rebuy","reentry","surrender","addon"])}),
        &["player_id", "kind"],
    );
    s["Bust"] = object(
        json!({"player_id":int,"eliminated_by_player_id":nullable}),
        &["player_id"],
    );
    s["Finish"] = object(
        json!({"player_id":int,"position":int}),
        &["player_id", "position"],
    );
    s["Counts"] = object(
        json!({"counts":array(object(json!({"player_id":int,"chips":nullable}),&["player_id","chips"]))}),
        &["counts"],
    );
    s["Deal"] = object(
        json!({"proposal_id":text,"method":choices(&["icm","chip_chop","even"]),"confirm_chip_mismatch":flag}),
        &["method", "proposal_id"],
    );
    s["Proposal"] = object(
        json!({"proposal_id":text,"players":rows,"can_apply":flag,"remaining_pool_cents":int,"bounties_excluded":flag,"chip_count_mismatch":flag,"chips_in_play":int,"total_chips":int}),
        &[],
    );
    let payment = json!({"player_id":int,"revision":int,"prize_paid":flag,"bounty_paid_cents":int});
    s["Payment"] = object(
        payment.clone(),
        &["player_id", "revision", "prize_paid", "bounty_paid_cents"],
    );
    let mut payout = payment;
    payout["due_cents"] = int.clone();
    payout["prize_cents"] = int.clone();
    payout["bounty_cents"] = int.clone();
    payout["name"] = text.clone();
    s["Payouts"] = object(
        json!({"net_started":flag,"players":array(object(payout,&["player_id","revision","due_cents"]))}),
        &["players"],
    );
    let mut params = json!({"entries":int,"starting_stack":int,"level_minutes":int,"starting_big_blind":int,"target_minutes":int,
        "ante_style":choices(&["none","bb","bb_from"]),"ante_from_level":int,"break_every_levels":int,"break_minutes":int,"pot_limit":flag,"chips":array(int.clone())});
    s["Generate"] = object(params.clone(), &[]);
    params["chips"] = array(object(
        json!({"value":int,"color":text,"inventory":nullable}),
        &[],
    ));
    params["suggest_chips"] = flag.clone();
    for field in [
        "extra_entries",
        "depth_bb",
        "smallest_chip",
        "denomination_count",
    ] {
        params[field] = int.clone();
    }
    s["Plan"] = object(params, &[]);
    for name in ["Plan", "Generate"] {
        s[name]["example"] =
            json!({"entries":18,"starting_stack":20000,"target_minutes":240,"level_minutes":15});
    }
    s["Structure"] = object(
        json!({"levels":array(reference("Level")),"play_levels":int,"total_minutes":int,"chips":rows,"colour_ups":rows,"warnings":array(text.clone())}),
        &["levels"],
    );

    let cash = json!({"name":text,"notes":text,"stakes_label":text,"seats":int,"small_blind_cents":int,"big_blind_cents":int,
        "min_buyin_cents":int,"max_buyin_cents":int,"season_id":nullable,"tournament_id":nullable});
    s["CashInput"] = object(cash.clone(), &[]);
    s["NewSession"] = object(cash.clone(), &["name"]);
    s["CashInput"]["example"] =
        json!({"name":"Friday cash","seats":9,"small_blind_cents":100,"big_blind_cents":200});
    s["NewSession"]["example"] = s["CashInput"]["example"].clone();
    let mut session = cash;
    session["id"] = int.clone();
    session["status"] = text.clone();
    let mut totals = json!({"in_cents":int,"out_cents":int,"adjustment_cents":int,"net_cents":int,"money_on_table_cents":int});
    session["totals"] = object(totals.clone(), &[]);
    totals["player_id"] = int.clone();
    totals["name"] = text.clone();
    totals["seat_status"] = text.clone();
    session["players"] = array(object(totals, &["player_id"]));
    let seat = object(
        json!({"id":int,"player_id":int,"name":text,"status":text,"seat_no":nullable,"waitlist_pos":nullable}),
        &["id"],
    );
    session["seats_list"] = array(seat.clone());
    session["waitlist"] = array(seat);
    session["entries"] = array(object(
        json!({"id":int,"player_id":int,"kind":text,"amount_cents":int,"created_at":int,"note":text,
        "chips":nullable,"edited_at":nullable,"voided_at":nullable}),
        &["id", "player_id", "amount_cents"],
    ));
    s["Session"] = object(session, &["id"]);
    s["Sessions"] = object(
        json!({"sessions":array(reference("Session"))}),
        &["sessions"],
    );
    s["Seat"] = object(
        json!({"player_id":int,"seat_no":int,"waitlist":flag}),
        &["player_id"],
    );
    s["Admit"] = object(json!({"seat_no":int}), &[]);
    s["CashEntry"] = object(
        json!({"operation_id":text,"player_id":int,"kind":choices(&["buyin","topup","cashout","adjustment"]),"amount_cents":int,"note":text,"chips":nullable,"confirm":confirm}),
        &["player_id", "kind", "amount_cents"],
    );
    s["EditEntry"] = object(
        json!({"revision":int,"expected_amount_cents":int,"amount_cents":int,"note":text,"chips":nullable,"confirm":confirm}),
        &[],
    );
    s["VoidEntry"] = object(json!({"revision":int,"note":text}), &[]);
    s["Close"] = object(
        json!({"counted_chips_cents":nullable,"confirm":confirm}),
        &[],
    );
    s["Mixed"] = object(
        json!({"tournament":row,"linked_sessions":rows,"available_sessions":rows}),
        &[],
    );
    s["Link"] = object(json!({"cash_session_id":int}), &["cash_session_id"]);
    s["SeatBusted"] = object(
        json!({"player_id":int,"buyin_cents":int,"waitlist":flag,"confirm":confirm}),
        &["player_id"],
    );
    s["Seated"] = object(
        json!({"player_id":int,"cash_session_id":int,"seat_status":text,"buyin_recorded":flag}),
        &[],
    );
    s["CashStats"] = object(json!({"players":rows}), &[]);
    s["Combined"] = object(
        json!({"cash_session_id":int,"linked_sessions":rows,"tournament_id":int,"withheld_event_credit_cents":int,"players":rows}),
        &[],
    );
    s["Settle"] = object(
        json!({"mode":choices(&["minimised","host_bank"]),"host_player_id":nullable,"absorb_residual":flag,"confirm":confirm}),
        &[],
    );
    s["Settle"]["example"] = json!({"mode":"minimised"});
    s["Paid"] = object(json!({"paid":flag}), &["paid"]);
    s["Confirm"] = object(json!({"confirm":confirm}), &[]);
    s["Transfer"] = object(
        json!({"id":nullable,"from_player_id":int,"from_name":text,"to_player_id":int,"to_name":text,
        "amount_cents":int,"paid_at":nullable,"credit_recorded_at":nullable,"payment":row}),
        &["from_player_id", "to_player_id", "amount_cents"],
    );
    s["Checklist"] = object(
        json!({"source_kind":text,"source_id":int,"mode":text,"nets":array(object(json!({"player_id":int,"name":text,"net_cents":int,"adjusted_net_cents":int}), &[])),
        "transfers":array(reference("Transfer")),"warnings":array(text.clone()),"generated":flag,"stale":flag,"paid_count":int,"residual_cents":int,"raw_residual_cents":int,
        "withheld_event_credit_cents":{"type":"integer","description":"Event credit withheld from the tournament entries. The host collects it in every settle mode (plain minimised routes exactly this slice to the host, so residual_cents then excludes it); saving or marking a minimised checklist over withheld credit requires host_player_id."}}),
        &[],
    );

    s["Policy"] = object(
        json!({"host_name":text,"currency_symbol":text,"statement_recent_count":int,"grace_days":int,"interest_rate_bps":int,
        "same_night_reminder":flag,"default_credit_limit_cents":nullable,"credit_limit_mode":choices(&["warn","block"]),"payment_instructions":text}),
        &[],
    );
    s["Settings"] = object(json!({"settings":reference("Policy")}), &["settings"]);
    s["Limit"] = object(json!({"credit_limit_cents":nullable}), &[]);
    s["Transaction"] = object(
        json!({"operation_id":text,"kind":choices(&["deposit","withdrawal","borrow","repayment","adjustment"]),
        "amount_cents":{"type":"integer","description":"Positive for all kinds except adjustment, which accepts either sign. Unlike starter data, borrow and withdrawal take positive amounts."},
        "created_at":int,"note":text,"tournament_id":nullable,"confirm":confirm}),
        &["kind", "amount_cents"],
    );
    s["Transaction"]["example"] = json!({"kind":"borrow","amount_cents":2500});
    s["VoidTransaction"] = object(json!({"note":text,"confirm":confirm,"keep_paid":flag}), &[]);
    s["Statement"] = object(
        json!({"text":text,"time_zone":text,"tz_offset_minutes":int}),
        &["text"],
    );
    s["LedgerEntry"] = object(
        json!({"id":int,"kind":text,"amount_cents":int,"balance_after_cents":int,"note":text,
        "created_at":int,"recorded_at":int,"reverses_id":nullable,"tournament_id":nullable}),
        &["id", "kind", "amount_cents"],
    );
    s["Account"] = object(
        json!({"player_id":int,"name":text,"balance_cents":int,"credit_limit_cents":nullable,"transactions":array(reference("LedgerEntry")),"transaction_id":int,"settings":reference("Policy")}),
        &[],
    );
    s["Ledger"] = object(
        json!({"accounts":array(reference("Account")),"settings":reference("Policy"),"totals":row}),
        &[],
    );
    s["EventCreditAdjustment"] = object(
        json!({"player_id":int,"kind":choices(&["redeem","adjustment"]),
        "amount_cents":{"type":"integer","description":"Signed balance delta: negative for redeem, either sign (non-zero) for adjustment. Only vested credit (from finished tournaments, plus positive manual adjustments, which vest immediately) can be spent; pending accruals from unfinished tournaments do not count. An adjustment may not create or deepen a negative balance, but a positive adjustment may partially cure a pre-existing negative balance."},
        "note":text}),
        &["player_id", "kind", "amount_cents"],
    );
    s["EventCreditAdjustment"]["example"] =
        json!({"player_id":1,"kind":"redeem","amount_cents":-2500,"note":"Main Event entry"});
    s["EventCredit"] = object(
        json!({"players":rows,"total_balance_cents":int,"total_pending_cents":int,
        "adjustments":rows,
        "player_id":int,"name":text,
        "accrued_cents":{"type":"integer","description":"Vested accruals (finished tournaments only); pending_cents is accrued in unfinished tournaments and is not redeemable until they finish, cancelled_cents was voided by cancellation."},
        "pending_cents":int,"cancelled_cents":int,"adjusted_cents":int,
        "balance_cents":int,"accruals":rows,"id":int,"kind":text,"amount_cents":int}),
        &[],
    );
    s["CastResult"] = object(
        json!({"ok":flag,"url":text,"device":row,"note":text,"current":{"type":"object","nullable":true}}),
        &["ok"],
    );
    s["Devices"] = object(
        json!({"devices":array(object(json!({"id":text,"name":text,"model":text,"video":flag}), &["id"])),"cached":flag,"current":{"type":"object","nullable":true}}),
        &[],
    );
    s["Cast"] = object(
        json!({"device":text,"tournament_id":int,"tv":flag,"promotions":flag,"sound":flag,"voice":flag}),
        &["device"],
    );
    s["Cast"]["oneOf"] = json!([{"required":["promotions"],"properties":{"promotions":{"type":"boolean","enum":[true]}}},{"required":["tournament_id"]},{"required":["tv"],"properties":{"tv":{"type":"boolean","enum":[true]}}}]);
    s["Cast"]["example"] =
        json!({"device":"device-id","tournament_id":1,"sound":true,"voice":false});
    s["Stop"] = object(json!({"device":text}), &[]);
    s["Brand"] = object(json!({"has_logo":flag}), &["has_logo"]);
    s["SoundInfo"] = object(
        json!({"id":int,"name":text,"content_type":text,"bytes":int,"created_at":int}),
        &["id", "name"],
    );
    s["Sounds"] = object(
        json!({"sounds":array(reference("SoundInfo")),"max_sounds":int,"max_library_bytes":int,"max_sound_bytes":int,"total_bytes":int}),
        &[],
    );
    s["Sound"] = object(json!({"sound":reference("SoundInfo")}), &[]);
    s["Deleted"] = object(json!({"deleted":flag,"unassigned":int}), &[]);
    s["Archive"] = object(
        json!({"format":choices(&["poker-clock"]),"version":int,"exported_at":int,"players":rows,"profiles":rows,"seasons":rows,"tournaments":rows,"sounds":rows,"credit":row,"cash":row,"branding":row,"settlements":rows,"settlement_checklists":rows,"event_credit_adjustments":rows,"event_credit_complete":flag}),
        &[
            "format",
            "version",
            "exported_at",
            "players",
            "profiles",
            "seasons",
            "tournaments",
        ],
    );
    s["Archive"]["description"] = json!("Pass an unmodified Poker Clock export. For external records use the starter data endpoint.");
    s["ImportCounts"] = object(json!({"added":int,"matched":int,"skipped":int}), &[]);
    s["ImportReport"] = object(
        json!({"players":reference("ImportCounts"),"profiles":reference("ImportCounts"),"seasons":reference("ImportCounts"),
        "tournaments":reference("ImportCounts"),"event_credit_adjustments":reference("ImportCounts"),"event_credit_changes":rows,"event_credit_warnings":array(text.clone()),"event_credit_requires_confirmation":flag,"event_credit_held":flag,"event_credit_digest":text,"credit_changes":rows,"payout_updates":int,"paused":int,"skipped":array(text.clone()),"notes":array(text.clone()),"conflicts":array(text)}),
        &[],
    );
}

fn parameters(path: &str, id: &str) -> Vec<Value> {
    let int = json!({"type":"integer","format":"int64"});
    let flag = json!({"type":"boolean"});
    let text = json!({"type":"string"});
    let mut params = Vec::new();
    for segment in path.split('/').filter(|s| s.starts_with('{')) {
        let name = segment.trim_matches(['{', '}']);
        params.push(json!({"in":"path","name":name,"required":true,"schema":if name=="token" {&text} else {&int}}));
    }
    let mut query = |name: &str, schema: &Value| {
        params.push(json!({"in":"query","name":name,"schema":schema,"required":name=="scope"}))
    };
    match id {
        "exportData" => {
            query(
                "scope",
                &choices(&[
                    "all",
                    "players",
                    "profiles",
                    "seasons",
                    "tournaments",
                    "season",
                ]),
            );
            query("id", &int);
        }
        "importData" => {
            for key in [
                "apply",
                "changed_as_copy",
                "preserve_legacy_bounties",
                "replace_credit_settings",
            ] {
                query(key, &flag);
            }
            query("confirm_event_credit", &text);
        }
        "changePromo" => query("preview", &json!({"type":"boolean","default":false})),
        "restorePromotions" => query("apply", &json!({"type":"boolean","default":false})),
        "dashboard" | "listSeasons" => query("today", &json!({"type":"string","format":"date"})),
        "listPlayers" => query("all", &choices(&["0", "1"])),
        "getSession" => query("counted_chips_cents", &int),
        "listDevices" => query("refresh", &flag),
        "uploadSound" => query("name", &text),
        "searchHelp" => query("q", &text),
        "qrCode" => {
            query("path", &text);
            query("scheme", &choices(&["http", "https"]));
        }
        "getAccount" | "getStatement" | "allStatements" => {
            query("tz_offset_minutes", &int);
            query("time_zone", &text);
            if id == "allStatements" {
                query("all", &choices(&["0", "1"]));
            }
        }
        _ if path.ends_with("/settle") || path.ends_with("/settle.txt") => {
            query("mode", &choices(&["minimised", "host_bank"]));
            query("host_player_id", &int);
            query("absorb_residual", &flag);
        }
        _ => {}
    }
    params
}

fn content(schema: &str) -> Value {
    match schema {
        "binary" => {
            json!({"application/octet-stream":{"schema":{"type":"string","format":"binary"}}})
        }
        "image/*" | "audio/*" | "image/svg+xml" => {
            json!({(schema):{"schema":{"type":"string","format":"binary"}}})
        }
        "text/plain" | "text/csv" => json!({(schema):{"schema":{"type":"string"}}}),
        _ => json!({"application/json":{"schema":reference(schema)}}),
    }
}

fn spec() -> Value {
    let mut doc = super::bootstrap::spec().clone();
    doc["info"] = json!({"title":"Poker Clock REST API","version":env!("CARGO_PKG_VERSION"),
        "description":"Try it out uses your current session and live database. Sign in on this host if a PIN is configured. Scripts can POST JSON to /admin/login and reuse the session cookie. Disabled modules return 404 (see GET /api/features). Money is integer cents. Unix timestamps are in seconds. Never retry a write blindly. Review 409 warnings before confirming."});
    doc["components"]["securitySchemes"] = json!({"admin":{"type":"apiKey","in":"cookie","name":crate::auth::SESSION_COOKIE_NAME,"description":"Returned by POST /admin/login when a PIN is configured. The browser supplies this cookie automatically."}});
    doc["security"] = json!([{"admin":[]}]);
    schemas(&mut doc["components"]["schemas"]);
    let paths = &mut doc["paths"];
    let starter = &mut paths["/api/data/bootstrap"]["post"];
    starter["operationId"] = json!("importStarter");
    starter["tags"] = json!(["Data"]);

    let mut add = |public: bool,
                   tag: &str,
                   method: &str,
                   path: &str,
                   id: &str,
                   summary: &str,
                   body: &str,
                   result: &str| {
        let mut op = json!({"operationId":id,"summary":summary,"tags":[tag],"parameters":parameters(path,id),
            "responses":{"200":{"description":"Success","content":content(result)},
            "default":{"description":"Request failed. Validation errors can also be plain text.","content":{"application/json":{"schema":reference("Error")},"text/plain":{"schema":{"type":"string"}}}}}});
        if id == "login" {
            op["responses"]["401"] = json!({"description":"Wrong PIN"});
        }
        if public {
            op["security"] = json!([]);
        } else {
            op["responses"]["401"] = json!({"description":"Admin login required"});
            op["responses"]["403"] =
                json!({"description":"Origin rejected or public-only listener"});
        }
        if method != "get" {
            op["responses"]["409"] = json!({"description":"Conflict. For a confirmation request review warnings before resubmitting with confirm=true.","content":{"application/json":{"schema":reference("Error")}}});
        }
        if !body.is_empty() {
            op["requestBody"] = json!({"required":body!="Confirm","content":content(body)});
        }
        paths[path][method] = op;
    };

    const PUBLIC: bool = true;
    const ADMIN: bool = false;
    // Keep the visibility, method and contract on the same line for review.
    macro_rules! group {
        ($public:ident, $tag:literal, $( $method:ident $path:literal => $id:literal, $summary:literal, $body:literal, $result:literal; )+) => {
            $(add($public,$tag,stringify!($method),$path,$id,$summary,$body,$result);)+
        };
    }
    group!(PUBLIC, "Server",
        post "/admin/login" => "login","Start an admin session with the PIN","Login","Ok";
        post "/admin/logout" => "logout","End the current session","","Ok";
        get "/api/features" => "features","Check which modules are enabled","","Features";
        get "/api/tls" => "tlsStatus","Inspect server TLS configuration","","Tls";
        get "/api/help/search" => "searchHelp","Search the built-in manual","","Search";
        get "/api/qr.svg" => "qrCode","Generate a QR code for a local path","","image/svg+xml";
        get "/api/dashboard" => "dashboard","Show live, upcoming and recent events","","Dashboard";
    );
    group!(ADMIN, "Server",
        get "/api/update" => "updateStatus","Check release status","","Update";
        post "/api/update/dismiss" => "dismissUpdate","Dismiss a release notification","Dismiss","Ok";
    );
    group!(PUBLIC, "Game nights",
        get "/api/nights/{id}/rotation" => "gameRotation","Read a published game rotation","","Rotation";
    );
    group!(ADMIN, "Game nights",
        get "/api/nights" => "listNights","Private event plans and guest responses","","Nights";
        post "/api/nights" => "saveNight","Create a night with extra occurrence timestamps or edit one at the listed revision","NightRequest","NightId";
    );
    group!(PUBLIC,"Promotions",
        get "/api/promotions/board" => "promotionBoard","Published promotion displays only","","PromoBoard";
    );
    group!(ADMIN,"Promotions",
        get "/api/promotions" => "promotionBook","Read funds and their journal. Revision is the event count","","PromoBook";
        post "/api/promotions" => "changePromo","Record one action at the reviewed revision. Amounts are integer cents. Include the zero-based round on timed claims to reject late submissions","PromoRequest","PromoBook";
        get "/api/promotions/export" => "exportPromotions","Download the promotion journal","","PromoBackup";
        post "/api/promotions/restore" => "restorePromotions","Preview or restore into an empty journal","PromoBackup","PromoImport";
    );
    group!(ADMIN, "Data",
        get "/api/data/export" => "exportData","Export an archive. Supply id for season and omit it for all","","Archive";
        post "/api/data/import" => "importData","Preview an archive up to 64 MiB. Set apply=true to save","Archive","ImportReport";
    );
    group!(PUBLIC, "Players",
        get "/api/players" => "listPlayers","List players. Use all=1 for inactive players. Private fields require admin","","PlayerList";
        get "/api/players/{id}" => "getPlayer","Read a player","","PlayerResult";
        get "/api/players/{id}/stats" => "playerStats","Read performance and history","","PlayerStats";
    );
    group!(ADMIN, "Players",
        post "/api/players" => "createPlayer","Create a player","PlayerInput","PlayerResult";
        put "/api/players/{id}" => "updatePlayer","Replace player details including contact and payment fields","PlayerInput","PlayerResult";
        post "/api/players/{id}/reactivate" => "reactivatePlayer","Restore a player to the active roster without changing profile details or history","","Ok";
        delete "/api/players/{id}" => "deactivatePlayer","Deactivate a player and retain history","","Ok";
    );
    group!(PUBLIC, "Profiles",
        get "/api/profiles" => "listProfiles","List tournament templates","","ProfileList";
        get "/api/profiles/{id}" => "getProfile","Read a tournament template","","ProfileResult";
    );
    group!(ADMIN, "Profiles",
        post "/api/profiles" => "createProfile","Create a tournament template","ProfileInput","ProfileResult";
        put "/api/profiles/{id}" => "updateProfile","Replace a tournament template","ProfileInput","ProfileResult";
        delete "/api/profiles/{id}" => "deleteProfile","Delete a template","","Ok";
        post "/api/profiles/{id}/duplicate" => "duplicateProfile","Copy a template","","ProfileResult";
        post "/api/structure/generate" => "generateStructure","Generate blinds and breaks","Generate","Structure";
        post "/api/structure/plan" => "planStructure","Plan stacks, chips and levels","Plan","Structure";
    );
    group!(PUBLIC, "Seasons",
        get "/api/seasons" => "listSeasons","List seasons","","SeasonList";
        get "/api/seasons/{id}/standings" => "standings","Read season standings","","Standings";
        get "/api/seasons/{id}/standings.csv" => "standingsCsv","Download standings","","text/csv";
    );
    group!(ADMIN, "Seasons",
        post "/api/seasons" => "createSeason","Create a season","SeasonInput","SeasonResult";
        put "/api/seasons/{id}" => "updateSeason","Replace season details","SeasonInput","SeasonResult";
        delete "/api/seasons/{id}" => "deleteSeason","Delete a season","","Ok";
    );
    group!(PUBLIC, "Tournaments",
        get "/api/tournaments" => "listTournaments","List events","","TournamentList";
        get "/api/tournaments/{id}" => "getTournament","Read an event and its live state","","TournamentResult";
        get "/api/tournaments/{id}/state" => "getState","Read the clock, players and prize pools","","State";
        get "/api/tournaments/{id}/seats" => "getSeats","Read seating assignments","","Seats";
        get "/api/tournaments/{id}/results.csv" => "resultsCsv","Download tournament results","","text/csv";
        get "/api/tournaments/{id}/deal" => "getDeal","Compare payout proposals","","Proposal";
    );
    group!(ADMIN, "Tournaments",
        post "/api/tournaments" => "createTournament","Schedule from a profile with optional overrides","Schedule","TournamentResult";
        delete "/api/tournaments/{id}" => "deleteTournament","Delete a tournament and its entries/results. Deleting a finished tournament erases its vested event credit and is refused (409) if that would take any player's event-credit balance below zero; record a correcting positive adjustment first. Pending (unfinished) or void (cancelled) credit does not block deletion.","","Ok";
        post "/api/tournaments/{id}/duplicate" => "duplicateTournament","Copy tournament settings to a new event","","TournamentResult";
        get "/api/tournaments/{id}/payouts" => "getPayouts","Read outstanding cash after finalization","","Payouts";
        put "/api/tournaments/{id}/payouts" => "updatePayout","Mark prize and cumulative bounty paid using the player's latest revision","Payment","Payouts";
    );
    group!(ADMIN, "Control room",
        get "/api/tournaments/{id}/desk" => "arrivals","List arrivals and waiting players","","Arrivals";
        post "/api/tournaments/{id}/desk" => "deskAction","Manage arrivals, seating, display settings or upcoming levels","Desk","State";
        post "/api/tournaments/{id}/clock" => "clockControl","Control the tournament clock. Finalizing vests the tournament's pending event credit; cancelling voids it (no ledger rows are written).","Clock","State";
        post "/api/tournaments/{id}/register" => "registerPlayer","Record a first buy-in by player ID or name","Register","State";
        post "/api/tournaments/{id}/entries" => "addEntry","Record a rebuy, re-entry, surrender or add-on","Entry","State";
        post "/api/tournaments/{id}/bust" => "bustPlayer","Record an elimination and return an undo token","Bust","State";
        post "/api/tournaments/{id}/undo_bust" => "undoBust","Undo the most recent eligible elimination","","State";
        post "/api/tournaments/{id}/undo_bust/{token}" => "undoSpecificBust","Undo only if the latest elimination matches this token","","State";
        post "/api/tournaments/{id}/set_finish" => "setFinish","Set a finishing position","Finish","State";
        post "/api/tournaments/{id}/finalize" => "finalize","Finalize results and prize amounts","","State";
        post "/api/tournaments/{id}/chip_counts" => "setChipCounts","Save chip counts","Counts","State";
        post "/api/tournaments/{id}/deal/apply" => "applyDeal","Finalize with the selected deal","Deal","State";
    );
    group!(ADMIN, "Cash games",
        get "/api/cash/drawer" => "drawerHistory","Read recent counts and eligible promotion movements","","DrawerHistory";
        post "/api/cash/drawer" => "countDrawer","Preview the selected cash movements. Repeat with the returned review string to save a snapshot","DrawerCount","DrawerReview";
        get "/api/cash/sessions" => "listSessions","List cash sessions","","Sessions";
        post "/api/cash/sessions" => "createSession","Open a cash game","NewSession","Session";
        get "/api/cash/sessions/{id}" => "getSession","Show seats, entries and balancing","","Session";
        patch "/api/cash/sessions/{id}" => "updateSession","Change cash game settings","CashInput","Session";
        delete "/api/cash/sessions/{id}" => "deleteSession","Delete an empty session","","Ok";
        post "/api/cash/sessions/{id}/seats" => "addSeat","Seat or waitlist a player","Seat","Session";
        post "/api/cash/sessions/{id}/seats/{seat}/admit" => "admitSeat","Admit a waiting player by seat record ID","Admit","Session";
        delete "/api/cash/sessions/{id}/seats/{seat}" => "removeSeat","Remove a seated or waiting player","","Session";
        post "/api/cash/sessions/{id}/entries" => "createEntry","Record a buy-in, top-up, cash-out or adjustment","CashEntry","Session";
        patch "/api/cash/sessions/{id}/entries/{entry}" => "updateEntry","Correct an entry. Supply the entry revision to detect concurrent changes to amounts, chips or notes","EditEntry","Session";
        post "/api/cash/sessions/{id}/entries/{entry}/void" => "voidEntry","Void a cash entry at its reviewed revision","VoidEntry","Session";
        post "/api/cash/sessions/{id}/close" => "closeSession","Reconcile and close a session","Close","Session";
        post "/api/cash/sessions/{id}/reopen" => "reopenSession","Reopen a cash session","","Session";
        get "/api/cash/players/stats" => "cashStats","Read player cash history summaries","","CashStats";
        get "/api/cash/sessions/{id}/entries.csv" => "entriesCsv","Download cash entries","","text/csv";
        get "/api/cash/sessions/{id}/summary.csv" => "summaryCsv","Download session totals","","text/csv";
    );
    group!(ADMIN, "Mixed nights",
        get "/api/mixed/tournaments/{id}" => "mixedOverview","List linked and available cash games","","Mixed";
        post "/api/mixed/tournaments/{id}/cash-sessions" => "openLinkedSession","Start a linked cash game","CashInput","Session";
        post "/api/mixed/tournaments/{id}/link" => "linkSession","Link a cash game","Link","Mixed";
        post "/api/mixed/tournaments/{id}/unlink" => "unlinkSession","Unlink a cash game","Link","Mixed";
        post "/api/mixed/tournaments/{id}/cash-sessions/{session}/seat-busted" => "seatBusted","Move a busted player into a cash game","SeatBusted","Seated";
        get "/api/mixed/cash-sessions/{id}/combined" => "combined","Read combined results","","Combined";
    );
    for (source, base) in [
        ("Cash", "/api/cash/sessions/{id}"),
        ("Tournament", "/api/tournaments/{id}"),
        ("Mixed", "/api/mixed/cash-sessions/{id}"),
    ] {
        for (method, suffix, action, summary, body, result) in [
            (
                "get",
                "",
                "preview",
                "Preview deferred payments",
                "",
                "Checklist",
            ),
            (
                "post",
                "/generate",
                "generate",
                "Save the deferred payment checklist",
                "Settle",
                "Checklist",
            ),
            (
                "post",
                "/transfers/{settlement}/paid",
                "markPaid",
                "Mark or unmark a payment",
                "Paid",
                "Checklist",
            ),
            (
                "post",
                "/transfers/{settlement}/record-credit",
                "recordCredit",
                "Record a transfer in the host ledger",
                "Confirm",
                "Checklist",
            ),
            (
                "get",
                ".txt",
                "download",
                "Download a payment recap",
                "",
                "text/plain",
            ),
        ] {
            add(
                ADMIN,
                "Deferred payments",
                method,
                &format!("{base}/settle{suffix}"),
                &format!("{action}{source}Settlement"),
                &format!("{source} · {summary}"),
                body,
                result,
            );
        }
    }
    group!(ADMIN, "Event credit",
        get "/api/event-credit" => "eventCreditOverview","Read per-player event-credit balances: accrued_cents/funded_entries are vested (finished tournaments only), pending_cents/pending_entries are accrued in unfinished tournaments and not yet redeemable, cancelled_cents was voided by cancellation; plus recent redemptions/adjustments","","EventCredit";
        get "/api/event-credit/players/{id}" => "eventCreditPlayer","Read one player's accrual audit trail (each accrual carries its tournament_status and vested flag) and adjustments","","EventCredit";
        post "/api/event-credit/adjustments" => "createEventCreditAdjustment","Record a redemption or manual adjustment against the vested balance; pending credit cannot be spent, and an adjustment may not create or deepen a negative balance (a positive adjustment may partially cure one and vests immediately)","EventCreditAdjustment","EventCredit";
    );
    group!(ADMIN, "Credit",
        get "/api/credit" => "creditOverview","Read balances and host policy","","Ledger";
        put "/api/credit/settings" => "updatePolicy","Replace the complete credit policy","Policy","Settings";
        get "/api/credit/statements.txt" => "allStatements","Download statements. Use all=1 to include every player","","text/plain";
        get "/api/credit/players/{id}" => "getAccount","Read account and transaction history","","Account";
        put "/api/credit/players/{id}/account" => "updateAccount","Change the player limit or send null for the host default","Limit","Account";
        post "/api/credit/players/{id}/transactions" => "createTransaction","Record a credit transaction","Transaction","Account";
        post "/api/credit/players/{id}/transactions/{txn}/void" => "voidTransaction","Reverse a transaction","VoidTransaction","Account";
        post "/api/credit/players/{id}/post-interest" => "postInterest","Post accrued interest","","Account";
        get "/api/credit/players/{id}/statement.txt" => "getStatement","Download a player statement","","text/plain";
        post "/api/credit/players/{id}/import-statement" => "importStatement","Load a Poker Clock statement","Statement","Account";
        get "/api/tournaments/{id}/credit" => "tournamentCredit","Read tournament player balances","","Ledger";
    );
    group!(PUBLIC, "Display and audio",
        get "/api/branding" => "brandingStatus","Check for a club logo","","Brand";
        get "/api/branding/logo" => "getLogo","Read the logo","","image/*";
        get "/api/sounds/{id}" => "getSound","Play a custom sound","","audio/*";
    );
    group!(ADMIN, "Display and audio",
        post "/api/branding/logo" => "uploadLogo","Upload raw PNG, JPEG, WebP or SVG bytes","binary","Brand";
        delete "/api/branding/logo" => "removeLogo","Remove the club logo","","Brand";
        get "/api/sounds" => "listSounds","List event sounds and library limits","","Sounds";
        post "/api/sounds" => "uploadSound","Upload raw MP3, WAV, Ogg or MP4 audio bytes","binary","Sound";
        delete "/api/sounds/{id}" => "deleteSound","Remove a sound and clear assignments","","Deleted";
        get "/api/cast/devices" => "listDevices","Discover Cast receivers","","Devices";
        post "/api/cast/start" => "startCast","Cast a tournament, TV picker or promotion board","Cast","CastResult";
        post "/api/cast/stop" => "stopCast","Stop casting on the given or current device","Stop","CastResult";
    );
    doc
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, HashSet};

    #[test]
    fn rest_contract_matches_axum_methods_and_access() {
        // Axum has no route iterator. Inspect the literal registrations,
        // including chained methods on a path shared by both routers.
        let source = include_str!("../main.rs");
        let (public, protected) = source.split_once("let admin_api = Router::new()").unwrap();
        let mut expected = BTreeMap::new();
        for (routes, admin) in [(public, false), (protected, true)] {
            for route in routes.split(".route(").skip(1) {
                let (path, handler) = route
                    .trim_start()
                    .trim_start_matches('"')
                    .split_once('"')
                    .unwrap();
                if !path.starts_with("/api/") || path.ends_with("/openapi.json") {
                    continue;
                }
                let handler = handler.split(".route_layer(").next().unwrap();
                for method in ["get", "post", "patch", "put", "delete"] {
                    if handler.contains(&format!("{method}(")) {
                        expected.insert((path, method), admin);
                    }
                }
            }
        }
        for path in ["/admin/login", "/admin/logout"] {
            expected.insert((path, "post"), false);
        }
        let doc = spec();
        let mut actual = BTreeMap::new();
        let mut ids = HashSet::new();
        for (path, methods) in doc["paths"].as_object().unwrap() {
            for (method, op) in methods.as_object().unwrap() {
                let id = op["operationId"].as_str().unwrap();
                assert!(ids.insert(id), "duplicate operation {id}");
                actual.insert(
                    (path.as_str(), method.as_str()),
                    op["security"] != json!([]),
                );
                for segment in path.split('/').filter(|s| s.starts_with('{')) {
                    assert!(
                        op["parameters"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|p| p["in"] == "path"
                                && p["required"] == true
                                && p["name"] == segment.trim_matches(['{', '}'])),
                        "{id} missing {segment}"
                    );
                }
            }
        }
        assert_eq!(expected, actual);
    }

    #[test]
    fn schema_references_resolve() {
        fn visit(doc: &Value, node: &Value) {
            match node {
                Value::Array(items) => items.iter().for_each(|v| visit(doc, v)),
                Value::Object(fields) => {
                    if let Some(target) = node["$ref"].as_str() {
                        assert!(
                            doc.pointer(target.strip_prefix('#').unwrap()).is_some(),
                            "missing {target}"
                        );
                    }
                    fields.values().for_each(|v| visit(doc, v));
                }
                _ => {}
            }
        }
        let doc = spec();
        visit(&doc, &doc);
    }
}
