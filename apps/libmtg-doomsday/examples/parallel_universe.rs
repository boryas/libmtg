//! "Two parallel universes": play the SAME seeded game (identical shuffle, opening hand,
//! opponent) under ProtectionOptimizing vs OnlyProtected and dump both traces for the games
//! where prot-opt WINS but only-prot LOSES — to see exactly where the two strategies diverge
//! and why only-protected does worse.
//!
//! Determinism: both runs seed the engine RNG identically, so the deal + mulligans (same
//! `Realistic` mull, mode-independent) are identical; the opponent fires at use_prob=1.0
//! (deterministic). The pilots therefore diverge only on in-game play, from a shared state.
//!
//!   cargo run --release -p libmtg-doomsday --example parallel_universe

use libmtg_doomsday::goldfish::GoldfishObjective;
use libmtg_doomsday::{
    dd_goldfish_evaluator, vroomsday_deck, DDGoldfishStrategy, HateBot, HateKit, HateProfile,
    MullMode, PlayMode,
};
use libmtg_engine::{build_catalog, run_game, PlayerId, Scenario, SimState};
use rand::rngs::SmallRng;
use rand::SeedableRng;

struct Run {
    won: bool,
    hand: String,
    trace: Vec<String>,
}

fn play(mode: PlayMode, seed: u64, cutoff: u32,
        catalog: &std::collections::HashMap<String, libmtg_engine::CardDef>,
        deck: &[(String, i32, String)], hate: HateProfile) -> Run {
    let mut rng = SmallRng::seed_from_u64(seed);
    let scenario = Scenario {
        us_label: "doomsday".into(),
        opp_label: "hate".into(),
        catalog: catalog.clone(),
        us_deck: deck.to_vec(),
        opp_deck: hate.deck(),
        us_strategy: Box::new(
            DDGoldfishStrategy::with_mull_mode(cutoff, MullMode::Realistic)
                .with_car(true)
                .with_play_mode(mode),
        ),
        opp_strategy: Box::new(HateBot::new(PlayerId::Opp, hate)),
        evaluate_card: dd_goldfish_evaluator(),
        objective: Box::new(GoldfishObjective { count_car: true }),
        max_turns: cutoff as u8,
        on_play: Some(true),
        fixed_us_hand: None,
        fixed_opp_hand: hate.fixed_hand(),
    };
    let state = run_game(scenario, &mut rng);
    Run {
        won: state.terminal,
        hand: state.opening_hand_us.join(", "),
        trace: condense(&state),
    }
}

/// The interesting events: our plays/casts, counters (either side), pops, and the pilot's
/// send/hold/protect decisions — interleaved by the order they appear.
fn condense(state: &SimState) -> Vec<String> {
    let mut out: Vec<String> = state
        .log
        .iter()
        .filter(|l| {
            l.contains("Cast ")
                || l.contains("countered")
                || l.contains("fizzled")
                || l.contains("Construct")
                || l.contains("resolves")
        })
        .cloned()
        .collect();
    out.push("  · pilot decisions:".to_string());
    out.extend(
        state
            .decision_log
            .iter()
            .filter(|l| {
                l.contains("hold for")
                    || l.contains("cast Doomsday")
                    || l.contains("protect the send")
                    || l.contains("Thoughtseize —")
                    || l.contains("self-counter")
                    || l.contains("car plan")
            })
            .cloned(),
    );
    out
}

fn main() {
    let cutoff = std::env::var("PU_CUTOFF").ok().and_then(|v| v.parse().ok()).unwrap_or(10u32);
    let catalog = build_catalog();
    let deck = vroomsday_deck();
    let hate = HateProfile::new(HateKit::Counter, 1.0, 1);
    let (mut protopt_wins_only_loses, mut only_wins_protopt_loses, mut both, mut neither) =
        (0u32, 0u32, 0u32, 0u32);
    let mut shown = 0u32;
    let scanned = 2000u64;

    for seed in 0..scanned {
        let a = play(PlayMode::ProtectionOptimizing, seed, cutoff, &catalog, &deck, hate);
        let b = play(PlayMode::OnlyProtected, seed, cutoff, &catalog, &deck, hate);
        match (a.won, b.won) {
            (true, true) => both += 1,
            (false, false) => neither += 1,
            (true, false) => {
                protopt_wins_only_loses += 1;
                if shown < 4 {
                    shown += 1;
                    println!("\n════════════ DIVERGENCE #{shown} (seed {seed}) — prot-opt WINS, only-prot LOSES ════════════");
                    println!("opening hand: {}", a.hand);
                    println!("\n──── prot-opt (WON) ────");
                    for l in &a.trace {
                        println!("  {l}");
                    }
                    println!("\n──── only-prot (LOST) ────");
                    for l in &b.trace {
                        println!("  {l}");
                    }
                }
            }
            (false, true) => only_wins_protopt_loses += 1,
        }
    }

    println!("\n════════════ SUMMARY over {scanned} identical deals ════════════");
    println!("  both win: {both}");
    println!("  prot-opt wins / only-prot loses: {protopt_wins_only_loses}   <- the gap");
    println!("  only-prot wins / prot-opt loses: {only_wins_protopt_loses}");
    println!("  neither wins: {neither}");
}
