//! One-off: goldfish the "Name UB" (Vroomsday-style) list — The Fantasticar +
//! Stormchaser's Talent + Boomerang Basics — and report how often it pops the car,
//! plus a few sample game logs.
//!
//! This is the same *local* Monte-Carlo the `dd-goldfish --send-sim` flag runs
//! (`run_goldfish_send` with the car-pursuing pilot); nothing leaves the machine.
//!
//!   cargo run --release -p libmtg-doomsday --example name_ub_sim

use libmtg_doomsday::goldfish::GoldfishObjective;
use libmtg_doomsday::{
    dd_goldfish_evaluator, run_goldfish_send, DDGoldfishStrategy, MullMode, DEFAULT_PROTECTION,
};
use libmtg_engine::{build_catalog, run_game, AlwaysPass, PlayerId, Scenario};
use rand::rngs::SmallRng;
use rand::SeedableRng;

fn maindeck() -> Vec<(String, i32, String)> {
    [
        ("Bloodstained Mire", 1), ("Boomerang Basics", 3), ("Dark Ritual", 4),
        ("Daze", 2), ("Force of Will", 4), ("Flooded Strand", 1), ("Flow State", 4),
        ("Mishra's Bauble", 4), ("Swamp", 1), ("Lotus Petal", 4), ("Polluted Delta", 4),
        ("Ponder", 4), ("Thoughtseize", 4), ("Scalding Tarn", 1), ("Stormchaser's Talent", 4),
        ("Island", 1), ("The Fantasticar", 4), ("Undercity Sewers", 1), ("Underground Sea", 4),
        ("Verdant Catacombs", 1), ("Brainstorm", 4),
    ]
    .iter()
    .map(|(n, q)| (n.to_string(), *q, "main".to_string()))
    .collect()
}

fn main() {
    let deck = maindeck();
    let games = 300u32; // smoke-test size — just checking the behavior, not a precise estimate

    println!("Name UB — {} maindeck cards, {games} games/cutoff (SMOKE TEST), on the play, mull=Realistic\n",
        deck.iter().map(|(_, q, _)| q).sum::<i32>());

    // ── P(pop The Fantasticar by turn T) ──────────────────────────────────────
    println!("  Cutoff │ P(car pop) │ P(Doomsday)   (deck has no Doomsday → baseline 0)");
    println!("  ───────┼────────────┼─────────────");
    for cutoff in [3u32, 4, 5] {
        let car = run_goldfish_send(&deck, games, DEFAULT_PROTECTION, cutoff, MullMode::Realistic, Some(true), true);
        let dd = run_goldfish_send(&deck, games, DEFAULT_PROTECTION, cutoff, MullMode::Realistic, Some(true), false);
        let c = cutoff.min(u8::MAX as u32) as u8;
        println!("   T{cutoff:<4} │  {:6.1}%   │  {:6.1}%", 100.0 * car.cast_by(c), 100.0 * dd.cast_by(c));
    }

    // ── Sample game logs (car-pursuing pilot, cutoff T10) ─────────────────────
    println!("\n════════ sample games (cutoff T10) ════════");
    let cutoff = 10u32;
    let cutoff_u8 = cutoff as u8;
    let catalog = build_catalog();
    let mut rng = SmallRng::seed_from_u64(0x9E3779B97F4A7C15);
    let (mut wins, mut losses) = (0u32, 0u32);
    let (want_w, want_l) = (2u32, 1u32);
    let mut seen = 0u32;
    while (wins < want_w || losses < want_l) && seen < 3_000 {
        seen += 1;
        let scenario = Scenario {
            us_label: "name_ub".to_string(),
            opp_label: "goldfish".to_string(),
            catalog: catalog.clone(),
            us_deck: deck.clone(),
            opp_deck: vec![("Island".to_string(), 60, "main".to_string())],
            us_strategy: Box::new(DDGoldfishStrategy::with_mull_mode(cutoff, MullMode::Realistic).with_car(true)),
            opp_strategy: Box::new(AlwaysPass::new(PlayerId::Opp)),
            evaluate_card: dd_goldfish_evaluator(),
            objective: Box::new(GoldfishObjective { count_car: true }),
            max_turns: cutoff_u8,
            on_play: Some(true),
            fixed_us_hand: None, fixed_opp_hand: None,
        };
        let state = run_game(scenario, &mut rng);
        let popped = state.terminal && state.current_turn <= cutoff_u8;
        if popped && wins >= want_w { continue; }
        if !popped && losses >= want_l { continue; }
        if popped { wins += 1; } else { losses += 1; }

        let hand = state.opening_hand_us.join(", ");
        if popped {
            println!("\n──── WIN — The Fantasticar popped on T{} ────", state.current_turn);
        } else {
            println!("\n──── NO POP within T{cutoff} ────");
        }
        println!("  opening 7: {hand}");
        for l in &state.log {
            println!("    {l}");
        }
    }
    println!("\n(collected {wins} car-pop wins / {losses} no-pops from {seen} games)");
}
