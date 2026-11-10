//! Keep-or-mull case study: a slow interactive seven (2 Thoughtseize, Fatal Push, Delta, Sea,
//! Brainstorm, Street Wraith) on the play, post-board, against Cradle Control.
//!
//! Opponent = four equally weighted scripted openers (HateBot kits): T1 Thoughtseize;
//! T1 Wasteland; T1 Thoughtseize then T2 Wasteland; T1 dork then Wasteland on T2 and T3.
//! Layer 1 = Doomsday resolves. Layer 2 = half of their openers also hold Endurance, which
//! we beat iff we hold Force / Thoughtseize at the send or cast a Thoughtseize earlier.
//!
//!   GAMES=2000 cargo run --release -p libmtg-doomsday --example cradle_keep_or_mull
//!   ONLY=B ... runs one section (A = forms, B = mulligan branch, C = keep branch).
//!   TRACE=1 ... prints one full game per kit for the kept seven (sanity check).

use libmtg_doomsday::goldfish::GoldfishObjective;
use libmtg_doomsday::{
    dd_goldfish_evaluator, run_goldfish_case, CaseConfig, DDGoldfishStrategy, GoldfishStats,
    HateBot, HateKit, HateProfile, MullMode, PlayMode,
};
use libmtg_engine::{build_catalog, run_game, PlayerId, Scenario};
use rand::rngs::SmallRng;
use rand::SeedableRng;

/// HJ_Kaiser's Legacy Challenge list (2026-10-04), post-board vs Cradle Control:
/// +2 Fatal Push, -2 Flow State.
fn deck() -> Vec<(String, i32, String)> {
    [
        ("Brainstorm", 4), ("Cavern of Souls", 1), ("Consider", 1), ("Dark Ritual", 4),
        ("Daze", 3), ("Doomsday", 4), ("Edge of Autumn", 2), ("Flooded Strand", 1),
        ("Fatal Push", 2), ("Force of Will", 4), ("Jace, Wielder of Mysteries", 1),
        ("Lion's Eye Diamond", 1), ("Lotus Petal", 3), ("Misty Rainforest", 1),
        ("Personal Tutor", 3), ("Polluted Delta", 4), ("Ponder", 4), ("Scalding Tarn", 1),
        ("Snow-Covered Island", 1), ("Snow-Covered Swamp", 1), ("Street Wraith", 4),
        ("Thassa's Oracle", 1), ("Thoughtseize", 3), ("Undercity Sewers", 1),
        ("Underground Sea", 4), ("Verdant Catacombs", 1),
    ]
    .iter()
    .map(|(n, q)| (n.to_string(), *q, "main".to_string()))
    .collect()
}

fn hand() -> Vec<String> {
    ["Thoughtseize", "Fatal Push", "Polluted Delta", "Underground Sea", "Brainstorm",
     "Thoughtseize", "Street Wraith"]
        .iter().map(|s| s.to_string()).collect()
}

fn kits() -> Vec<(&'static str, Option<HateProfile>)> {
    let p = |k| Some(HateProfile::new(k, 1.0, 1));
    vec![
        ("inert", None),
        ("t1-ts", p(HateKit::Discard)),
        ("t1-waste", p(HateKit::Wasteland)),
        ("ts-then-waste", p(HateKit::DiscardThenWasteland)),
        ("dork+2waste", p(HateKit::DorkWasteland)),
    ]
}

fn pct(x: f64) -> String { format!("{:>5.1}%", 100.0 * x) }

fn by_turn_row(s: &GoldfishStats, turns: &[u8]) -> String {
    turns.iter().map(|&t| pct(s.cast_by(t))).collect::<Vec<_>>().join(" ")
}

/// Layer 2 at turn `t`: resolved AND (no Endurance | Endurance but beaten) = ½·P(by t) + ½·P(safe by t).
fn layer2(s: &GoldfishStats, t: u8) -> f64 { 0.5 * s.cast_by(t) + 0.5 * s.endurance_safe_by(t) }

fn form_table(title: &str, counts: &std::collections::BTreeMap<String, u32>,
              sends: Option<&std::collections::BTreeMap<String, u32>>, total: u32) {
    println!("{title}");
    let order = ["fast-dd", "quick-dd", "quick-tutor", "slow-dd", "interactive", "dig", "bad"];
    for f in order {
        let n = *counts.get(f).unwrap_or(&0);
        let mut line = format!("  {:<12} {:>6}  {}", f, n, pct(n as f64 / total.max(1) as f64));
        if let Some(sd) = sends {
            let k = *sd.get(f).unwrap_or(&0);
            line += &format!("   sends {}", pct(k as f64 / n.max(1) as f64));
        }
        println!("{line}");
    }
}

fn trace(kit: &str, hate: Option<HateProfile>, interact: bool) {
    let catalog = build_catalog();
    let mut rng = SmallRng::seed_from_u64(0xC2AD_1E00 + kit.len() as u64);
    let scenario = Scenario {
        us_label: "doomsday".into(),
        opp_label: "cradle".into(),
        catalog,
        us_deck: deck(),
        opp_deck: hate.map(|h| h.deck()).unwrap_or_else(|| vec![("Island".into(), 60, "main".into())]),
        us_strategy: Box::new(
            DDGoldfishStrategy::with_mull_mode(6, MullMode::Keep7).with_interaction(interact),
        ),
        opp_strategy: match hate {
            Some(h) => Box::new(HateBot::new(PlayerId::Opp, h)),
            None => Box::new(libmtg_engine::AlwaysPass::new(PlayerId::Opp)),
        },
        evaluate_card: dd_goldfish_evaluator(),
        objective: Box::new(GoldfishObjective::default()),
        max_turns: 6,
        on_play: Some(true),
        fixed_us_hand: Some(hand()),
        fixed_opp_hand: hate.and_then(|h| h.fixed_hand()),
    };
    let state = run_game(scenario, &mut rng);
    println!("\n===== TRACE vs {kit} (interact={interact}) — terminal={} turn={}", state.terminal, state.current_turn);
    for l in &state.log { println!("  {l}"); }
    println!("  -- decisions --");
    for l in &state.decision_log { println!("  {l}"); }
}

fn main() {
    let games: u32 = std::env::var("GAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(2000);
    if std::env::var("TRACE").is_ok() {
        for (name, hate) in kits() { trace(name, hate, true); }
        return;
    }
    let only = std::env::var("ONLY").unwrap_or_else(|_| "ABC".into());
    let deck = deck();
    let base = CaseConfig {
        cutoff: 4, mull: MullMode::Keep7, mull_cutoff: None, on_play: Some(true), car: false,
        hate: None, play: PlayMode::Unprotected, interact: false, desperation: true, fixed_hand: None,
    };

    // A. What do our sevens look like? (Keep7, inert opponent, horizon T4.)
    if only.contains('A') {
        eprintln!("A: forms of dealt sevens ({games} games)…");
        let s = run_goldfish_case(&deck, games, &base);
        form_table(&format!("A. Forms of the opening seven (Keep7, inert, {games} hands) — sends = resolved by T4"),
                   &s.form7, Some(&s.form_kept_sends), s.games);
    }

    // B. Mulligan branch: mull to a deterministic-T2 hand, horizon T6, vs each kit.
    let mut mull_runs = Vec::new();
    if only.contains('B') {
        println!("\nB. Mulligan branch — mull toward a deterministic-T2 hand, horizon T6");
        println!("   Aggressive = det T2, or Doomsday + BB + a look; floor 4.  Breakneck = det T2 only; floor 5.");
        println!("   {:<11} {:<9} {:<14} {:>7} {:>7} {:>7} {:>7}   {:>7} {:>7} {:>7}   kept at 7/6/5/4",
                 "mull", "pilot", "opener", "by T2", "by T3", "by T4", "by T6", "L2@T2", "L2@T4", "L2@T6");
        for (mull, mname) in [(MullMode::Aggressive, "aggressive"), (MullMode::Breakneck, "breakneck")] {
            for interact in [false, true] {
                for (name, hate) in kits() {
                    let cfg = CaseConfig {
                        cutoff: 6, mull, mull_cutoff: Some(2), hate, interact, ..base.clone()
                    };
                    let s = run_goldfish_case(&deck, games, &cfg);
                    let depth: Vec<String> = (0..4u8).map(|k| format!("{}", s.mull_count.get(&k).unwrap_or(&0))).collect();
                    println!("   {:<11} {:<9} {:<14} {}   {} {} {}   {}", mname,
                             if interact { "interact" } else { "goldfish" }, name,
                             by_turn_row(&s, &[2, 3, 4, 6]),
                             pct(layer2(&s, 2)), pct(layer2(&s, 4)), pct(layer2(&s, 6)), depth.join("/"));
                    if name == "inert" && !interact {
                        form_table(&format!("   kept-hand forms under {mname} (inert, goldfish pilot) — sends = by T6"),
                                   &s.form_kept, Some(&s.form_kept_sends), s.games);
                    }
                    if mull == MullMode::Breakneck && interact { mull_runs.push((name, s)); }
                }
            }
        }
    }

    // C. Keep branch: the fixed seven vs each kit, horizon T6, with and without interaction.
    if !only.contains('C') { return; }
    println!("\nC. Keep branch — the seven [TS, Push, Delta, Sea, Brainstorm, TS, Wraith], horizon T6");
    println!("   {:<14} {:<9} {:>7} {:>7} {:>7} {:>7} {:>7}   {:>7} {:>7}   mean T", "opener", "pilot", "by T2", "by T3", "by T4", "by T5", "by T6", "L2@T4", "L2@T6");
    let mut keep_runs = Vec::new();
    for (name, hate) in kits() {
        for interact in [false, true] {
            let cfg = CaseConfig {
                cutoff: 6, hate, interact, fixed_hand: Some(hand()), ..base.clone()
            };
            let s = run_goldfish_case(&deck, games, &cfg);
            println!("   {:<14} {:<9} {}   {} {}   {:.2}", name,
                     if interact { "interact" } else { "goldfish" },
                     by_turn_row(&s, &[2, 3, 4, 5, 6]), pct(layer2(&s, 4)), pct(layer2(&s, 6)),
                     s.mean_cast_turn());
            if interact { keep_runs.push((name, s)); }
        }
    }

    // D. Summary over the four hate openers (equal weight; inert excluded).
    let avg = |runs: &[(&str, GoldfishStats)], f: &dyn Fn(&GoldfishStats) -> f64| {
        let v: Vec<f64> = runs.iter().filter(|(n, _)| *n != "inert").map(|(_, s)| f(s)).collect();
        v.iter().sum::<f64>() / v.len().max(1) as f64
    };
    println!("\nD. Summary, averaged over the four hate openers");
    if !mull_runs.is_empty() {
        println!("   mull (breakneck, interact): by T2 {}  L2 {}   | by T4 {}  L2 {}   | by T6 {}  L2 {}",
                 pct(avg(&mull_runs, &|s| s.cast_by(2))), pct(avg(&mull_runs, &|s| layer2(s, 2))),
                 pct(avg(&mull_runs, &|s| s.cast_by(4))), pct(avg(&mull_runs, &|s| layer2(s, 4))),
                 pct(avg(&mull_runs, &|s| s.cast_by(6))), pct(avg(&mull_runs, &|s| layer2(s, 6))));
    }
    println!("   keep (interact):            by T4 {}  L2 {}   | by T6 {}  L2 {}",
             pct(avg(&keep_runs, &|s| s.cast_by(4))), pct(avg(&keep_runs, &|s| layer2(s, 4))),
             pct(avg(&keep_runs, &|s| s.cast_by(6))), pct(avg(&keep_runs, &|s| layer2(s, 6))));
}
