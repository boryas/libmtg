//! Confirm what protection each play mode actually FIRES against interaction: run the
//! protected pilot vs a 2-Force `HateBot` and tally the cards the pilot casts to protect
//! the send (read from the decision log's "protect the send — counter X with Y" lines),
//! plus a sample counter-war. This is how we verify the modes use Force/Daze (and whether
//! they ever use Thoughtseize).
//!
//!   cargo run --release -p libmtg-doomsday --example hate_trace

use std::collections::BTreeMap;

use libmtg_doomsday::goldfish::GoldfishObjective;
use libmtg_doomsday::{
    dd_goldfish_evaluator, vroomsday_deck, DDGoldfishStrategy, HateBot, HateKit, HateProfile,
    MullMode, PlayMode,
};
use libmtg_engine::{build_catalog, run_game, PlayerId, Scenario};
use rand::rngs::SmallRng;
use rand::SeedableRng;

fn main() {
    let catalog = build_catalog();
    let deck = vroomsday_deck();
    let cutoff = 10u32;
    let games = 400u32;
    let hate = HateProfile::new(HateKit::Counter, 1.0, 1); // a SINGLE Force, always fires

    for mode in [
        PlayMode::Unprotected,
        PlayMode::Asap,
        PlayMode::ProtectionOptimizing,
        PlayMode::OnlyProtected,
    ] {
        let mut rng = SmallRng::seed_from_u64(0xD00D_5DA7_0000_0001);
        let mut by_card: BTreeMap<String, u32> = BTreeMap::new();
        let mut games_that_protected = 0u32;
        let mut sample: Option<Vec<String>> = None;
        // Diagnostics for "why does unprot beat only-prot vs a single Force":
        let mut resolved = 0u32;          // send resolved (terminal)
        let mut dd_cast_total = 0u32;     // total Doomsday casts (redundancy signal)
        let mut never_cast_dd = 0u32;     // games we NEVER cast a Doomsday (never presented it)
        let mut cast_but_failed = 0u32;   // cast >=1 Doomsday but never resolved
        let mut fail_logs: Vec<Vec<String>> = Vec::new();
        // Failure classification (of the games that did NOT resolve):
        let mut fail_total = 0u32;
        let mut fail_car_pursuit = 0u32;  // was pursuing the car
        let mut fail_self_counter = 0u32; // spent a counter as the car's 4th-spell fuel
        let mut fail_dd_countered = 0u32; // a Doomsday of ours got countered
        let mut fail_car_countered = 0u32;// The Fantasticar got countered
        let mut fail_any_countered = 0u32;// LOST THE WAR: any of our spells countered + we failed
        let mut fail_did_nothing = 0u32;  // never cast a payoff AND never tried a car pop
        // Full logs of LOST-WAR failures (any spell countered but game failed) — trace them.
        let mut war_logs: Vec<Vec<String>> = Vec::new();

        for _ in 0..games {
            let scenario = Scenario {
                us_label: "doomsday".into(),
                opp_label: "hate".into(),
                catalog: catalog.clone(),
                us_deck: deck.clone(),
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

            let mut protected_here = false;
            for line in &state.decision_log {
                if line.contains("protect the send") {
                    if let Some(card) = line.split(" with ").nth(1) {
                        *by_card.entry(format!("(reactive) {}", card.trim())).or_insert(0) += 1;
                        protected_here = true;
                    }
                }
                if line.contains("Thoughtseize — strip") {
                    *by_card.entry("(proactive) Thoughtseize strip".to_string()).or_insert(0) += 1;
                    protected_here = true;
                }
            }
            if protected_here {
                games_that_protected += 1;
                if sample.is_none() {
                    sample = Some(state.decision_log.clone());
                }
            }

            let dd_casts = state.decision_log.iter().filter(|l| l.contains("cast Doomsday")).count() as u32;
            dd_cast_total += dd_casts;
            if state.terminal {
                resolved += 1;
            } else {
                fail_total += 1;
                let pursued_car = state.decision_log.iter().any(|l| l.contains("car plan"));
                let self_counter = state.decision_log.iter().any(|l| l.contains("self-counter"));
                let dd_countered = state.spell_countered_this_game(PlayerId::Us, "Doomsday");
                let car_countered = state.spell_countered_this_game(PlayerId::Us, "The Fantasticar");
                let total_countered = state.spells_countered_this_game(PlayerId::Us);
                if pursued_car { fail_car_pursuit += 1; }
                if self_counter { fail_self_counter += 1; }
                if dd_countered { fail_dd_countered += 1; }
                if car_countered { fail_car_countered += 1; }
                if total_countered > 0 { fail_any_countered += 1; }
                if dd_casts == 0 && total_countered == 0 { fail_did_nothing += 1; }
                if dd_casts == 0 {
                    never_cast_dd += 1;
                } else {
                    cast_but_failed += 1;
                }
                // LOST-WAR trace: any of our spells was countered but we still failed. Capture
                // the full game log + our protection decisions to see the exact sequence.
                if total_countered > 0 && war_logs.len() < 4 {
                    let mut trace: Vec<String> = state.log.clone();
                    trace.push("  -- our protection decisions --".to_string());
                    trace.extend(state.decision_log.iter()
                        .filter(|l| l.contains("protect the send") || l.contains("Thoughtseize")
                            || l.contains("self-counter") || l.contains("hold for")
                            || l.contains("car plan") || l.contains("cast Doomsday"))
                        .cloned());
                    war_logs.push(trace);
                }
                let _ = &mut fail_logs;
            }
        }

        println!("\n═══ {} — vs a SINGLE Force (always fires), {games} games, cutoff T{cutoff} ═══", mode.label());
        println!("  resolved (send got through): {resolved}/{games} = {:.1}%", 100.0 * resolved as f64 / games as f64);
        println!("  Doomsday casts / game (redundancy): {:.2}   |  never presented a Doomsday: {never_cast_dd}  |  cast-but-failed: {cast_but_failed}",
            dd_cast_total as f64 / games as f64);
        println!("  FAILURES ({fail_total}): LOST-THE-WAR {fail_any_countered} (dd {fail_dd_countered} · car {fail_car_countered}) · pursuing-car {fail_car_pursuit} · spent-counter-as-fuel {fail_self_counter} · did-nothing {fail_did_nothing}");
        println!("  games where we fired protection: {games_that_protected}");
        if by_card.is_empty() {
            println!("  protection cards cast: (none)");
        } else {
            println!("  protection cards cast (card → count):");
            for (card, n) in &by_card {
                println!("      {card:<18} {n}");
            }
        }
        if let Some(log) = sample {
            println!("  — a sample counter-war:");
            for l in log.iter().filter(|l| {
                l.contains("protect the send") || l.contains("cast Doomsday") || l.contains("car plan")
            }) {
                println!("      {l}");
            }
        }
        let _ = &fail_logs;
        if mode == PlayMode::OnlyProtected && !war_logs.is_empty() {
            println!("  — LOST-WAR traces (only-protected committed a send and got countered):");
            for (i, log) in war_logs.iter().enumerate() {
                println!("    ═══ lost-war game {} ═══", i + 1);
                for l in log {
                    println!("        {l}");
                }
            }
        }
    }
}
