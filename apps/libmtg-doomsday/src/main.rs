//! `dd-goldfish` CLI: run the Doomsday goldfish simulator and render the result.
//! Goldfishes a deck loaded from a text file or a Moxfield/MTGGoldfish URL, or
//! a built-in sample deck when `--deck` is omitted.

use std::process::ExitCode;

use clap::{Parser, ValueEnum};
use libmtg_doomsday::goldfish::ladder::{conditional_cast_rate, dig_table, mull_ladder, two_piece, HandClass, KeepRule};
use libmtg_doomsday::{
    run_goldfish, run_goldfish_send_hate, sample_doomsday_deck,
    vroomsday_deck, GoldfishStats, HateKit, HateProfile, MullMode, PlayMode, DEFAULT_CUTOFF,
    DEFAULT_PROTECTION,
};
use libmtg_engine::{build_catalog, warn_unimplemented_cards};

#[derive(Clone, Copy, ValueEnum)]
enum StrategyKind {
    /// Baseline DoomsdayStrategy (mana-development oriented).
    Baseline,
    /// Aggressive cast-Doomsday-ASAP, following the recipe solver toward a cutoff.
    Asap,
    /// 2×2 probe: baseline gameplay + the aggressive p_cast_by mulligan.
    BaselineAggro,
}

/// Opening-hand mulligan discipline for the cast-ASAP pilot.
#[derive(Clone, Copy, ValueEnum)]
enum MullArg {
    /// Never mulligan — keep the opening 7.
    Keep7,
    /// "Keep a real plan" player heuristic (default).
    Realistic,
    /// High p_cast_by bar, loosening as you mulligan.
    Aggressive,
    /// Deterministic line by the cutoff or mulligan, floor at five cards.
    Breakneck,
    /// Turbo pilot: a seven needs the payoff with mana and a look; digging without it starts at six. Tamiyo is air.
    Turbo,
    /// Turbo, plus keep a deterministic T2 Tamiyo flip beside a real cantrip.
    TurboTamiyo,
    /// Learned P(cast)-GBDT policy, raw-speed objective (the fastest mulligan).
    LearnedSpeed,
    /// Learned policy scoring P(cast) x resolve(resources): same speed as Aggressive, more interaction.
    LearnedInteractive,
    /// Keep only a hand some London keep of which satisfies `--ladder-rule`, down to `--floor` cards.
    Ladder,
}

impl From<MullArg> for MullMode {
    fn from(m: MullArg) -> Self {
        match m {
            MullArg::Keep7 => MullMode::Keep7,
            MullArg::Realistic => MullMode::Realistic,
            MullArg::Aggressive => MullMode::Aggressive,
            MullArg::Breakneck => MullMode::Breakneck,
            MullArg::Turbo => MullMode::Turbo,
            MullArg::TurboTamiyo => MullMode::TurboTamiyo,
            MullArg::LearnedSpeed => MullMode::LearnedSpeed,
            MullArg::LearnedInteractive => MullMode::LearnedInteractive,
            MullArg::Ladder => MullMode::Ladder { rule: KeepRule::det(2), floor: 3 },
        }
    }
}

impl Args {
    /// The mulligan mode, with `--mull-mode ladder` taking its rule and floor from
    /// `--ladder-rule` / `--floor`.
    fn mull_mode(&self) -> MullMode {
        match self.mull_mode {
            MullArg::Ladder => {
                let spec = self.ladder_rule.as_deref().unwrap_or("det2");
                let rule = KeepRule::parse(spec).unwrap_or_else(|| {
                    eprintln!("error: bad --ladder-rule {spec:?} (want e.g. det1, det2+2p, det2+prot)");
                    std::process::exit(2)
                });
                MullMode::Ladder { rule, floor: self.floor.min(7) as u8 }
            }
            m => m.into(),
        }
    }
}

/// In-game play mode for the cast-ASAP pilot: how to trade send speed for a protected send.
#[derive(Clone, Copy, ValueEnum)]
enum PlayArg {
    /// Dumb baseline: send ASAP, never interact (no reaction, no protection).
    Unprotected,
    /// Send ASAP + opportunistically win the counter-war when a counter is already in hand
    /// (never slows down to assemble protection).
    Asap,
    /// Use the solver to aim for a protected send; weigh P(assemble protection) vs the tempo
    /// it costs, then send naked or sculpt to the protected send.
    Protect,
    /// Never send naked — always sculpt to a protected send (trade speed for safety).
    OnlyProtected,
}

impl From<PlayArg> for PlayMode {
    fn from(p: PlayArg) -> Self {
        match p {
            PlayArg::Unprotected => PlayMode::Unprotected,
            PlayArg::Asap => PlayMode::Asap,
            PlayArg::Protect => PlayMode::ProtectionOptimizing,
            PlayArg::OnlyProtected => PlayMode::OnlyProtected,
        }
    }
}

/// Scripted "hate" opponent kit for `--hate-report` (and ad-hoc hate sims).
#[derive(Clone, Copy, ValueEnum)]
enum HateKitArg {
    /// Inert opponent (the classic goldfish baseline).
    Inert,
    /// Force of Will (hard counter our payoff).
    Counter,
    /// Daze (soft counter — taxes {1}).
    Soft,
    /// Thoughtseize (proactive discard strip).
    Discard,
}

impl From<HateKitArg> for HateKit {
    fn from(k: HateKitArg) -> Self {
        match k {
            HateKitArg::Inert => HateKit::Inert,
            HateKitArg::Counter => HateKit::Counter,
            HateKitArg::Soft => HateKit::SoftCounter,
            HateKitArg::Discard => HateKit::Discard,
        }
    }
}

#[derive(Parser)]
#[command(about = "Goldfish Monte-Carlo simulator for Doomsday (race to cast DD)")]
struct Args {
    /// Deck to goldfish: a text decklist file, or a Moxfield/MTGGoldfish URL.
    /// Omit to use the built-in sample Doomsday list.
    #[arg(long)]
    deck: Option<String>,
    /// Number of games to simulate.
    #[arg(long, default_value_t = 10_000)]
    games: u32,
    /// Which pilot to simulate.
    #[arg(long, value_enum, default_value_t = StrategyKind::Asap)]
    strategy: StrategyKind,
    /// Opening-hand mulligan discipline for the cast-ASAP pilot.
    #[arg(long, value_enum, default_value_t = MullArg::Realistic)]
    mull_mode: MullArg,
    /// In-game play mode for the cast-ASAP pilot (how to trade send speed for a protected
    /// send). Used by `--hate-report` as one axis; ignored by the default run.
    #[arg(long, value_enum, default_value_t = PlayArg::Unprotected)]
    play_mode: PlayArg,
    /// Probability the scripted hate opponent actually fires its interaction, 0..1 (0 = inert,
    /// 1 = always). Used by `--hate-report`.
    #[arg(long, default_value_t = 1.0)]
    hate_use_prob: f64,
    /// How many interaction pieces the scripted hate opponent holds (e.g. 2 Forces). Used by
    /// `--hate-report`.
    #[arg(long, default_value_t = 1)]
    hate_pieces: u8,
    /// Cutoff turn for the cast-ASAP objective `P(cast by cutoff)`.
    #[arg(long, default_value_t = DEFAULT_CUTOFF)]
    cutoff: u32,
    /// Force on the draw (draw a card on turn 1). Default randomizes play/draw 50/50.
    #[arg(long)]
    draw: bool,
    /// Force on the play (no turn-1 draw). Default randomizes play/draw 50/50.
    #[arg(long)]
    play: bool,
    /// Emit a labeled keep-all-7 CSV (card-name counts + solver signals + realized win)
    /// to stdout for the mulligan-learning bake-off. Uses Keep7 + on-the-play.
    #[arg(long)]
    dump_keep_data: bool,
    /// Estimate per-hand P(cast by cutoff): read a file of opening hands (one per line,
    /// cards `|`-separated), replay each `--games` times on the play, print `rate<TAB>hand`.
    #[arg(long)]
    sim_hands: Option<String>,
    /// With --sim-hands: output E[time-to-Doomsday] (censored at --cutoff as the horizon, e.g.
    /// --cutoff 10) instead of P(cast by cutoff). Lower is better; never-cast counts as the horizon.
    #[arg(long)]
    ttd: bool,
    /// With --sim-hands: output `cards<TAB>protection<TAB>hand` = mean cards & protection in hand
    /// at the moment DD is cast (conditional on casting by --cutoff). A resources-retained proxy.
    #[arg(long)]
    resources: bool,
    /// Trace one fixed opening 7 (cards `|`-separated): print play-by-play for a few
    /// winning and losing games, to see how the hand actually plays out.
    #[arg(long)]
    trace_hand: Option<String>,
    /// With --trace-hand: how many winning / losing games to print (0 to skip a kind; a
    /// hand that never wins would otherwise be replayed until the harness gives up).
    #[arg(long, default_value_t = 2)]
    trace_wins: u32,
    #[arg(long, default_value_t = 2)]
    trace_losses: u32,
    /// A/B debug: print, for a few SEEDED games, every decision where the principled
    /// policy disagrees with the reference value-table heuristic.
    #[arg(long)]
    compare: bool,
    /// Seed for `--compare` (reproducible games).
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// Calibration: bucket the kept-hand P(cast by cutoff) prediction vs the realized
    /// success rate (is our estimate accurate?).
    #[arg(long)]
    calibrate: bool,
    /// Deterministic two-wincon "send" report: over `--games` opening hands (Keep7),
    /// the share that can GUARANTEE a send by `--cutoff` via Doomsday, via The
    /// Fantasticar, or either — with the either-wincon sends split protected/naked.
    /// Uses the built-in `vroomsday` list unless `--deck` is given. Honors `--play`
    /// (default) / `--draw`.
    #[arg(long)]
    send_report: bool,
    /// Realized two-wincon send simulation: goldfish the deck twice (Doomsday-only vs
    /// Doomsday+Fantasticar) and print P(send by `--cutoff`) for each + the speedup and
    /// the protected/naked split. Uses the built-in `vroomsday` list unless `--deck` is
    /// given, the `--mull-mode`, and `--play` (default) / `--draw`.
    #[arg(long)]
    send_sim: bool,
    /// Play-through-hate report: goldfish the three play modes (Unprotected / ProtectionOptimizing
    /// / OnlyProtected) against a matrix of hate kits (inert / counter / discard) and print,
    /// per cell, the resolved-send rate, mean send turn, and sent-but-countered rate. Uses
    /// the built-in `vroomsday` list unless `--deck` is given; honors `--games`, `--cutoff`,
    /// `--play`/`--draw`, `--mull-mode`, `--hate-use-prob`, `--hate-pieces`.
    #[arg(long)]
    hate_report: bool,
    /// Mulligan ladder: for each comma-separated keep rule (`det1`, `det2`, `det1+2p`,
    /// `det2+prot`, …) deal `--deals` sevens and print the chance a qualifying London keep
    /// exists at each size 7→`--floor`, with the implied reach and stop probabilities. No play.
    #[arg(long)]
    ladder: Option<String>,
    /// Serum Powder ladder for one keep rule: the mulligan process with powders decided
    /// by lookahead (see `ladder::powder_ladder`), `--deals` per start size.
    #[arg(long)]
    powder_ladder: Option<String>,
    /// Sampled sevens per continuation estimate for `--powder-ladder`.
    #[arg(long, default_value_t = 60)]
    lookahead: u32,
    /// With `--ladder RULE`: run the ladder over every composition of the deck in which
    /// the named cards take the listed counts, e.g. `Leyline of the Void=0-4|Dauthi
    /// Voidwalker=0,2,4|Lotus Petal=0-4` (`|` between cards; a range `a-b` or a list).
    /// Added cards displace copies of the `--fill` cards in order; removed cards are
    /// replaced by the first `--fill` card. One TSV row per composition.
    #[arg(long)]
    sweep: Option<String>,
    /// Cards that make room for a `--sweep` (`|`-separated, cut in this order).
    #[arg(long)]
    fill: Option<String>,
    /// Opening sevens to deal for `--ladder`.
    #[arg(long, default_value_t = 100_000)]
    deals: u32,
    /// Smallest hand a ladder keeps (forced keep at this size).
    #[arg(long, default_value_t = 3)]
    floor: u32,
    /// With `--mull-mode ladder`: the keep rule, e.g. `det1+2p`.
    #[arg(long)]
    ladder_rule: Option<String>,
    /// Conditional replay: deal sevens holding Doomsday + a ritual with no guaranteed line by
    /// `--cutoff`, replay each `--games` times, print the mean P(cast by cutoff). Honors
    /// `--play`/`--draw` (default: play) and `--hands`.
    #[arg(long)]
    two_piece_sim: bool,
    /// Exact turn-1 oracle: read a file of hands (one per line, `|`-separated), print
    /// `P(cast T1) exact<TAB>replay<TAB>hand` with the replay over `--games` games. Honors
    /// `--play`/`--draw`.
    #[arg(long)]
    oracle_hands: Option<String>,
    /// Keep table by `--cutoff` over `--deals` sevens: prints one line per deal (best
    /// keep's P(cast by the cutoff) at 3..7 cards, seconds, hand) and then the London
    /// induction over them. Turn 1 is the exact oracle, later turns the opening-hand-looks
    /// evaluator. Honors `--play`/`--draw` and `--seed`.
    #[arg(long, alias = "t1-ladder")]
    keep_table: bool,
    /// Tabulate the induction from a `--t1-ladder` output file instead of evaluating.
    #[arg(long)]
    t1_from: Option<String>,
    /// With `--keep-table` past turn 1: V(3),V(4),V(5),V(6) of the guaranteed-only ladder
    /// (percent), below which a smaller keep is not evaluated (see `t1_deals`).
    #[arg(long, value_delimiter = ',')]
    skip_below: Vec<f64>,
    /// Worker threads for `--keep-table` (0 = all cores).
    #[arg(long, default_value_t = 0)]
    threads: usize,
    /// Print the deterministic plan (by `--cutoff`) for each hand in FILE (one per line,
    /// `|`-separated).
    #[arg(long)]
    plan_hands: Option<String>,
    /// With `--plan-hands`: plan the cast of this card from hand instead of Doomsday.
    #[arg(long)]
    plan_goal: Option<String>,
    /// P(cast by `--cutoff`) for each hand in FILE under the opening hand's own looks
    /// (`goldfish::prob`): `p<TAB>nodes (secs)<TAB>hand`. Honors `--play`/`--draw`.
    #[arg(long)]
    prob_hands: Option<String>,
    /// Turn off the pilot's desperation plays (cycling Edge of Autumn on the cutoff turn)
    /// to measure what they are worth. Applies to the ASAP run and `--sim-hands`.
    #[arg(long)]
    no_desperation: bool,
    /// Hands to sample for `--two-piece-sim`, and per class and size for `--dig-table`.
    #[arg(long, default_value_t = 400)]
    hands: u32,
    /// Keep-or-mulligan table by hand size: deal `--deals` sevens, classify the best keep at
    /// each size 7→`--floor` (deterministic by `--cutoff` / Doomsday+two lands+look /
    /// ritual+land+two looks / other), replay `--hands` keeps per class `--games` times, and
    /// run the keep-vs-mulligan induction. Honors `--play`/`--draw` (default: play).
    #[arg(long)]
    dig_table: bool,
}

fn main() -> ExitCode {
    let args = Args::parse();

    let deck = match &args.deck {
        Some(spec) => match load_deck(spec) {
            Ok(deck) => deck,
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::FAILURE;
            }
        },
        None => sample_doomsday_deck(),
    };

    if let Some(spec) = &args.powder_ladder {
        let Some(rule) = KeepRule::parse(spec) else {
            eprintln!("error: bad ladder rule {spec:?}");
            return ExitCode::FAILURE;
        };
        let l = libmtg_doomsday::goldfish::ladder::powder_ladder(&deck, args.deals, rule, args.floor, args.seed, args.lookahead);
        println!("Serum Powder ladder ({spec}): {} deals per start size, floor {}, lookahead {} sevens\n", l.deals, l.floor, l.lookahead);
        println!("   start   P(reach a qualifying hand)");
        for s in (l.floor as usize..=7).rev() {
            println!("   {s:>5}   {:6.2}%", 100.0 * l.p_reach_from[s]);
        }
        println!("  from seven — stop at: {}", (l.floor as usize..=7).rev().zip(l.stop_at.iter()).map(|(s, p)| format!("{s}:{:.1}%", 100.0 * p)).collect::<Vec<_>>().join("  "));
        println!("  powders per deal {:.3}; declined {} ; blocked by the last Oracle {}", l.powders_per_deal, l.powder_declined, l.powder_blocked_oracle);
        return ExitCode::SUCCESS;
    }

    if let (Some(spec), Some(rule_spec)) = (&args.sweep, &args.ladder) {
        let Some(rule) = KeepRule::parse(rule_spec.trim()) else {
            eprintln!("error: bad ladder rule {rule_spec:?}");
            return ExitCode::FAILURE;
        };
        let axes = match parse_sweep(spec) {
            Ok(a) => a,
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::FAILURE;
            }
        };
        let fill: Vec<String> = args.fill.as_deref().unwrap_or("").split('|').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        let mut grid: Vec<Vec<i32>> = vec![vec![]];
        for (_, counts) in &axes {
            grid = grid.iter().flat_map(|g| counts.iter().map(move |&c| { let mut g = g.clone(); g.push(c); g })).collect();
        }
        let jobs: Vec<(Vec<i32>, Vec<(String, i32, String)>)> = grid
            .iter()
            .map(|g| {
                let set: Vec<(String, i32)> = axes.iter().zip(g).map(|((n, _), &c)| (n.clone(), c)).collect();
                compose(&deck, &set, &fill).map(|d| (g.clone(), d))
            })
            .collect::<Result<_, _>>()
            .unwrap_or_else(|e| {
                eprintln!("error: {e}");
                std::process::exit(1)
            });
        let threads = if args.threads == 0 { std::thread::available_parallelism().map_or(1, |n| n.get()) } else { args.threads };
        let next = std::sync::atomic::AtomicUsize::new(0);
        let results: std::sync::Mutex<Vec<(usize, libmtg_doomsday::goldfish::ladder::Ladder)>> = std::sync::Mutex::new(Vec::new());
        std::thread::scope(|sc| {
            for _ in 0..threads.min(jobs.len()) {
                sc.spawn(|| loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    if i >= jobs.len() {
                        break;
                    }
                    let l = mull_ladder(&jobs[i].1, args.deals, rule, args.floor, args.seed);
                    results.lock().unwrap().push((i, l));
                });
            }
        });
        let mut results = results.into_inner().unwrap();
        results.sort_by_key(|(i, _)| *i);
        let sizes: Vec<String> = (args.floor..=7).rev().map(|s| s.to_string()).collect();
        println!(
            "# ladder {} deals {} floor {} seed {}\n{}\tq{}\td{}\treach\treach_draw\tq7_det1\tq7_det2\tq7_det3\tq7_held\tq7_cast\tq7_held_only\tq7_cast_only\tq7_2p_only",
            rule.label(), args.deals, args.floor, args.seed,
            axes.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>().join("\t"),
            sizes.join("\tq"),
            sizes.join("\td"),
        );
        for (i, l) in &results {
            let g = &jobs[*i].0;
            let dfloor = l.draw_at.last().copied().unwrap_or(0.0);
            let q7 = l.p_at[0] * l.deals as f64;
            let share = |n: u32| if q7 > 0.0 { n as f64 / q7 } else { 0.0 };
            println!(
                "{}\t{}\t{}\t{:.5}\t{:.5}\t{:.4}\t{:.4}\t{:.4}\t{:.4}\t{:.4}\t{:.4}\t{:.4}\t{:.4}",
                g.iter().map(|c| c.to_string()).collect::<Vec<_>>().join("\t"),
                l.p_at.iter().map(|p| format!("{p:.5}")).collect::<Vec<_>>().join("\t"),
                l.draw_at.iter().map(|p| format!("{p:.5}")).collect::<Vec<_>>().join("\t"),
                l.p_reach,
                l.p_reach + (1.0 - l.p_reach) * dfloor,
                share(l.seven_det_turn[1]), share(l.seven_det_turn[2]), share(l.seven_det_turn[3]),
                share(l.seven_held), share(l.seven_cast), share(l.seven_held_only), share(l.seven_cast_only), share(l.seven_two_piece_only),
            );
        }
        return ExitCode::SUCCESS;
    }

    if let Some(specs) = &args.ladder {
        let total: i32 = deck.iter().filter(|(_, _, b)| b == "main").map(|(_, q, _)| *q).sum();
        println!("Mulligan ladder: {total}-card deck, {} sevens per rule, floor {} cards\n", args.deals, args.floor);
        for spec in specs.split(',') {
            let Some(rule) = KeepRule::parse(spec.trim()) else {
                eprintln!("error: bad ladder rule {spec:?}");
                return ExitCode::FAILURE;
            };
            let l = mull_ladder(&deck, args.deals, rule, args.floor, args.seed);
            println!("── {} ──", rule.label());
            println!("  {:>5} {:>12} {:>12}", "size", "P(qualify)", "P(stop here)");
            for (i, (p, st)) in l.p_at.iter().zip(&l.stop_at).enumerate() {
                println!("  {:>5} {:>11.2}% {:>11.2}%", l.size_at(i), 100.0 * p, 100.0 * st);
            }
            println!("  reach a qualifying hand before the forced {}-card keep: {:.2}%", l.floor, 100.0 * l.p_reach);
            if let Some(d) = l.draw_at.last() {
                println!("  on the draw, the forced keep's draw step adds: {:.2}% (× {:.1}% forced) → {:.2}%", 100.0 * d, 100.0 * (1.0 - l.p_reach), 100.0 * (l.p_reach + (1.0 - l.p_reach) * d));
            }
            let q7 = l.p_at[0] * l.deals as f64;
            if q7 > 0.0 {
                if rule.held.is_some() || rule.cast.is_some() {
                    println!(
                        "  qualifying sevens: {} {:.1}% (alone {:.1}%)  cast {} {:.1}% (alone {:.1}%)",
                        rule.held.unwrap_or("-"), 100.0 * l.seven_held as f64 / q7, 100.0 * l.seven_held_only as f64 / q7,
                        rule.cast.unwrap_or("-"), 100.0 * l.seven_cast as f64 / q7, 100.0 * l.seven_cast_only as f64 / q7,
                    );
                }
                println!(
                    "  qualifying sevens: T1 {:.1}%  T2 {:.1}%  T3 {:.1}%{}",
                    100.0 * l.seven_det_turn[1] as f64 / q7,
                    100.0 * l.seven_det_turn[2] as f64 / q7,
                    100.0 * l.seven_det_turn[3] as f64 / q7,
                    if rule.two_piece { format!("  two-piece only {:.1}%", 100.0 * l.seven_two_piece_only as f64 / q7) } else { String::new() },
                );
                if rule.protected {
                    println!(
                        "  protection held (overlapping): Daze {:.1}%  Force {:.1}%  strip {:.1}%",
                        100.0 * l.seven_protection[0] as f64 / q7,
                        100.0 * l.seven_protection[1] as f64 / q7,
                        100.0 * l.seven_protection[2] as f64 / q7,
                    );
                }
            }
            println!();
        }
        return ExitCode::SUCCESS;
    }

    if args.two_piece_sim {
        let on_play = !args.draw;
        let cutoff = args.cutoff;
        eprintln!(
            "Two-piece replay: {} hands × {} games, on the {}, cutoff T{cutoff}…",
            args.hands, args.games, if on_play { "play" } else { "draw" }
        );
        let (n, p) = conditional_cast_rate(
            &deck,
            |st| two_piece(st, libmtg_engine::PlayerId::Us)
                && libmtg_doomsday::goldfish::recipe::deterministic_cast_turn(st, libmtg_engine::PlayerId::Us, cutoff).is_none(),
            args.hands, args.games, cutoff, on_play, args.seed,
        );
        println!("Doomsday + ritual, no guaranteed line by T{cutoff}: {n} hands, P(cast by T{cutoff}) = {:.1}% (on the {})",
            100.0 * p, if on_play { "play" } else { "draw" });
        return ExitCode::SUCCESS;
    }

    if args.dig_table {
        let on_play = !args.draw;
        let cutoff = args.cutoff;
        eprintln!(
            "Dig table: {} sevens, up to {} keeps × {} games per class and size, on the {}, cutoff T{cutoff}…",
            args.deals, args.hands, args.games, if on_play { "play" } else { "draw" }
        );
        let t = dig_table(&deck, args.deals, args.hands, args.games, cutoff, args.floor, on_play, args.seed);
        let v = t.values();
        println!("P(cast by T{cutoff}) on the {}: share of fresh sevens whose best keep at that size is the class / that class's replayed rate",
            if on_play { "play" } else { "draw" });
        print!("{:>5} {:>8}", "size", "mull→");
        for c in HandClass::ALL { print!("  {:>22}", c.label()); }
        println!();
        for i in 0..t.share.len() {
            let cont = v.get(i + 1).copied();
            print!("{:>5} {:>8}", 7 - i, cont.map_or("—".to_string(), |c| format!("{:.3}", c)));
            for (k, c) in HandClass::ALL.iter().enumerate() {
                let (n, r) = t.rate[i][k];
                let rate = if *c == HandClass::Det { "1.000".to_string() } else { format!("{:.3}", r) };
                let verdict = match cont {
                    None => "keep",
                    Some(cv) if *c == HandClass::Det || r >= cv => "keep",
                    Some(_) => "mull",
                };
                let _ = n;
                print!("  {:>6.1}% {} {:>4}", 100.0 * t.share[i][k], rate, verdict);
            }
            println!();
        }
        println!("value of a fresh seven at each size (keep best class or mulligan): {}",
            v.iter().enumerate().map(|(i, x)| format!("{}:{:.3}", 7 - i, x)).collect::<Vec<_>>().join("  "));
        return ExitCode::SUCCESS;
    }

    if args.send_report {
        // Default to the built-in vroomsday (Doomsday + Fantasticar) list when no
        // --deck was given; otherwise report on the loaded deck.
        let deck = if args.deck.is_none() { libmtg_doomsday::vroomsday_deck() } else { deck };
        let on_draw = args.draw;
        let cutoff = args.cutoff.min(u8::MAX as u32) as u8;
        let on = if on_draw { "draw" } else { "play" };
        let total: i32 = deck.iter().filter(|(_, _, b)| b == "main").map(|(_, q, _)| *q).sum();
        eprintln!(
            "Deterministic two-wincon send report: {} hands, on the {on}, cutoff T{cutoff}…",
            args.games
        );
        let r = libmtg_doomsday::deterministic_send_report(
            &deck, args.games, DEFAULT_PROTECTION, cutoff, on_draw,
        );
        let share = |n: u32| if r.send_by > 0 { 100.0 * n as f64 / r.send_by as f64 } else { 0.0 };
        println!("Deck: {total} mainboard | {} opening hands (Keep7, on the {on}) | cutoff T{cutoff}", r.games);
        println!();
        println!("  P(send by T{cutoff})             = {:6.2}%   ({} / {})", r.pct(r.send_by), r.send_by, r.games);
        println!("    via Doomsday   (cast by T{cutoff}) = {:6.2}%", r.pct(r.dd_by));
        println!("    via Fantasticar (pop by T{cutoff}) = {:6.2}%", r.pct(r.car_by));
        println!("    two-wincon speedup vs DD-only  = +{:.2} pts", r.pct(r.send_by) - r.pct(r.dd_by));
        println!();
        println!("  of those T{cutoff} sends:");
        println!("    protected (≥1 disruption held) = {:6.2}%   ({} / {})", share(r.send_protected), r.send_protected, r.send_by);
        println!("    naked     (0 disruption held)  = {:6.2}%   ({} / {})", share(r.send_naked), r.send_naked, r.send_by);
        return ExitCode::SUCCESS;
    }

    if args.send_sim {
        let deck = if args.deck.is_none() { libmtg_doomsday::vroomsday_deck() } else { deck };
        let on_play = if args.draw { Some(false) } else { Some(true) };
        let on = if args.draw { "draw" } else { "play" };
        let cutoff = args.cutoff;
        let mode: MullMode = args.mull_mode();
        eprintln!(
            "Realized two-wincon send sim: {} games x2 (DD-only vs +car), on the {on}, cutoff T{cutoff}, mull={:?}…",
            args.games, mode
        );
        let dd = libmtg_doomsday::run_goldfish_send(&deck, args.games, DEFAULT_PROTECTION, cutoff, mode, on_play, false);
        let both = libmtg_doomsday::run_goldfish_send(&deck, args.games, DEFAULT_PROTECTION, cutoff, mode, on_play, true);
        let c = cutoff.min(u8::MAX as u32) as u8;
        let dd_pct = 100.0 * dd.cast_by(c);
        let both_pct = 100.0 * both.cast_by(c);
        // Protected/naked split of the +car sends (protection held in hand at the send).
        let protected: u32 = both.protection.iter().filter(|(&p, _)| p >= 1).map(|(_, &n)| n).sum();
        let naked: u32 = both.protection.get(&0).copied().unwrap_or(0);
        let sends = protected + naked;
        let share = |n: u32| if sends > 0 { 100.0 * n as f64 / sends as f64 } else { 0.0 };
        println!("Realized P(send by T{c}) on the {on}  ({} games, mull={:?}):", args.games, mode);
        println!();
        println!("  Doomsday only          = {dd_pct:6.2}%");
        println!("  Doomsday + Fantasticar = {both_pct:6.2}%");
        println!("  two-wincon speedup     = +{:.2} pts  (x{:.2})", both_pct - dd_pct,
            if dd_pct > 0.0 { both_pct / dd_pct } else { 0.0 });
        println!();
        println!("  of the +car sends (≈{} games): protected {:.1}%, naked {:.1}%",
            sends, share(protected), share(naked));
        return ExitCode::SUCCESS;
    }

    if args.hate_report {
        let deck = if args.deck.is_none() { vroomsday_deck() } else { deck };
        let on_play = if args.draw { Some(false) } else { Some(true) };
        let on = if args.draw { "draw" } else { "play" };
        let cutoff = args.cutoff;
        let c = cutoff.min(u8::MAX as u32) as u8;
        let mode: MullMode = args.mull_mode();
        let kits = [
            ("inert", HateKit::Inert),
            ("counter", HateKit::Counter),
            ("discard", HateKit::Discard),
        ];
        let plays = [
            ("unprot", PlayMode::Unprotected),
            ("asap", PlayMode::Asap),
            ("prot-opt", PlayMode::ProtectionOptimizing),
            ("only-prot", PlayMode::OnlyProtected),
        ];
        eprintln!(
            "Play-through-hate report: {} games/cell, cutoff T{c}, mull={:?}, on the {on}, use_prob={:.2}, pieces={}…",
            args.games, mode, args.hate_use_prob, args.hate_pieces
        );
        println!(
            "Play-through-hate — resolved-send% · mean send turn · sent-but-countered%   ({} games/cell, cutoff T{c}, mull={:?}, on the {on})",
            args.games, mode
        );
        println!("  use_prob={:.2}, pieces={}\n", args.hate_use_prob, args.hate_pieces);
        print!("{:<12}", "hate\\play");
        for (pl, _) in &plays {
            print!("{:>26}", pl);
        }
        println!();
        for (kn, kit) in kits {
            let hate = match kit {
                HateKit::Inert => None,
                k => Some(HateProfile::new(k, args.hate_use_prob, args.hate_pieces)),
            };
            print!("{:<12}", kn);
            for (_, play) in plays {
                let s = run_goldfish_send_hate(
                    &deck, args.games, DEFAULT_PROTECTION, cutoff, mode, on_play, true, hate, play,
                );
                let resolve = 100.0 * s.successes() as f64 / s.games.max(1) as f64;
                let countered = 100.0 * s.sent_but_countered as f64 / s.games.max(1) as f64;
                let cell = format!("{:>5.1}% T{:>4.2} ctr{:>4.1}%", resolve, s.mean_cast_turn(), countered);
                print!("{:>26}", cell);
            }
            println!();
        }
        println!("\n(resolved-send% = games the send RESOLVED through hate; ctr% = games a Doomsday was countered)");
        return ExitCode::SUCCESS;
    }

    // Surface cards the engine can't simulate (dropped / inert) before running.
    // Skip for machine-readable stdout modes (--dump-keep-data, --sim-hands).
    if !args.dump_keep_data && args.sim_hands.is_none() && args.trace_hand.is_none() {
        warn_unimplemented_cards(&deck, "deck", &build_catalog());
    }

    if let Some(spec) = &args.trace_hand {
        let hand: Vec<String> = spec.split('|').map(|s| s.trim().to_string()).collect();
        eprintln!("Tracing hand ({} cards), cutoff T{}…", hand.len(), args.cutoff);
        for line in libmtg_doomsday::run_goldfish_fixed_hand_trace(&deck, &hand, args.cutoff, args.trace_wins, args.trace_losses, !args.draw) {
            println!("{line}");
        }
        return ExitCode::SUCCESS;
    }

    if std::env::var("AUDIT_DET").is_ok() {
        eprintln!("Auditing deterministic-but-failed games (seed {}, cutoff T{})…", args.seed, args.cutoff);
        for line in libmtg_doomsday::run_goldfish_audit_det(&deck, args.cutoff, args.seed, args.games, 3, args.mull_mode()) {
            println!("{line}");
        }
        return ExitCode::SUCCESS;
    }

    if args.dump_keep_data {
        eprintln!("Dumping {} keep-all-7 rows (Keep7, on the play, cutoff T{})…", args.games, args.cutoff);
        print!("{}", libmtg_doomsday::run_goldfish_dump(&deck, args.games, args.cutoff));
        return ExitCode::SUCCESS;
    }

    if args.keep_table || args.t1_from.is_some() {
        use libmtg_doomsday::goldfish::t1ladder::{t1_deals, t1_ladder, T1Deal};
        let deals = match &args.t1_from {
            Some(path) => std::fs::read_to_string(path).expect("read --t1-from file").lines().filter_map(T1Deal::parse).collect(),
            None => {
                let on_play = !args.draw;
                eprintln!("Keep table by T{}: {} deals on the {} (seed {})…", args.cutoff, args.deals, if on_play { "play" } else { "draw" }, args.seed);
                use std::io::Write;
                let mut skip = [0.0f64; 8];
                for (i, v) in args.skip_below.iter().enumerate().take(4) {
                    skip[3 + i] = v / 100.0;
                }
                t1_deals(&deck, args.deals as usize, on_play, args.seed, args.cutoff, skip, args.threads, |d| {
                    println!("{}", d.line());
                    std::io::stdout().flush().ok();
                })
            }
        };
        print!("{}", t1_ladder(&deals).render());
        return ExitCode::SUCCESS;
    }

    if let Some(path) = &args.prob_hands {
        let text = std::fs::read_to_string(path).expect("read --prob-hands file");
        let on_play = !args.draw;
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let hand: Vec<String> = line.split('|').map(|s| s.trim().to_string()).collect();
            let t = std::time::Instant::now();
            let (p, nodes, checks) = libmtg_doomsday::goldfish::prob::p_cast_by(&deck, &hand, args.cutoff, on_play);
            println!("{p:.6}\t{nodes} nodes, {checks} plans ({:.2}s)\t{line}", t.elapsed().as_secs_f64());
        }
        return ExitCode::SUCCESS;
    }

    if let Some(path) = &args.plan_hands {
        let text = std::fs::read_to_string(path).expect("read --plan-hands file");
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let hand: Vec<String> = line.split('|').map(|s| s.trim().to_string()).collect();
            let goal = args.plan_goal.as_deref().map_or(libmtg_doomsday::goldfish::plan::Goal::Doomsday, libmtg_doomsday::goldfish::plan::Goal::InHand);
            println!("== {line}\n{}", libmtg_doomsday::goldfish::plan::plan_for_hand(&deck, &hand, args.cutoff, goal));
        }
        return ExitCode::SUCCESS;
    }

    if let Some(path) = &args.oracle_hands {
        let text = std::fs::read_to_string(path).expect("read --oracle-hands file");
        let on_play = !args.draw;
        println!("exact\tsimulation\tdet-checks\thand");
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let hand: Vec<String> = line.split('|').map(|s| s.trim().to_string()).collect();
            let t = std::time::Instant::now();
            let (exact, checks) = libmtg_doomsday::goldfish::oracle::p_turn_one_counted(&deck, &hand, on_play);
            let secs = t.elapsed().as_secs_f64();
            let sim = if args.games > 0 {
                libmtg_doomsday::run_goldfish_fixed_hand_opts(&deck, &hand, 1, args.games, on_play, !args.no_desperation)
            } else {
                f64::NAN
            };
            println!("{exact:.6}\t{sim:.4}\t{checks} ({secs:.2}s)\t{line}");
        }
        return ExitCode::SUCCESS;
    }

    if let Some(path) = &args.sim_hands {
        let text = std::fs::read_to_string(path).expect("read --sim-hands file");
        let hands: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let on_play = !args.draw;
        let metric = if args.ttd { "E[TTD]" } else { "P(cast)" };
        eprintln!("Per-hand {}: {} hands x {} games (on the {}, horizon/cutoff T{})…",
            metric, hands.len(), args.games, if on_play { "play" } else { "draw" }, args.cutoff);
        for line in hands {
            let hand: Vec<String> = line.split('|').map(|s| s.trim().to_string()).collect();
            if args.resources {
                let (cards, prot) = libmtg_doomsday::run_goldfish_fixed_hand_resources(&deck, &hand, args.cutoff, args.games, on_play);
                println!("{cards:.4}\t{prot:.4}\t{line}");
            } else {
                if args.ttd {
                    let v = libmtg_doomsday::run_goldfish_fixed_hand_ttd(&deck, &hand, args.cutoff, args.games, on_play);
                    println!("{v:.4}\t{line}");
                } else {
                    let (v, fails) = libmtg_doomsday::run_goldfish_fixed_hand_fails(&deck, &hand, args.cutoff, args.games, on_play, !args.no_desperation);
                    println!("{v:.4}\tfails={fails}\t{line}");
                }
            }
        }
        return ExitCode::SUCCESS;
    }

    if args.calibrate {
        eprintln!("Calibration: {} games, cutoff T{} — predicted P(cast by cutoff) vs observed…",
            args.games, args.cutoff);
        println!("  bucket        n     predicted   observed");
        for (b, (pred, obs, n)) in libmtg_doomsday::run_goldfish_calibration(&deck, args.cutoff, args.games)
            .into_iter().enumerate()
        {
            if n == 0 { continue; }
            println!("  [{:.1},{:.1})  {:>6}    {:>6.3}     {:>6.3}",
                b as f64 / 10.0, (b + 1) as f64 / 10.0, n, pred, obs);
        }
        return ExitCode::SUCCESS;
    }

    if args.compare {
        let n = args.games.min(500);
        eprintln!("A/B decision comparison: {n} seeded game(s), seed {}, cutoff T{}…", args.seed, args.cutoff);
        for line in libmtg_doomsday::run_goldfish_compare(&deck, args.cutoff, args.seed, n) {
            println!("{line}");
        }
        return ExitCode::SUCCESS;
    }

    let label = match args.strategy {
        StrategyKind::Baseline => "baseline",
        StrategyKind::Asap => "cast-ASAP",
        StrategyKind::BaselineAggro => "baseline+aggro-mull",
    };
    eprintln!(
        "Goldfishing {} games ({label}, cutoff T{})…",
        args.games, args.cutoff
    );
    let stats = match args.strategy {
        StrategyKind::Baseline => run_goldfish(&deck, args.games, DEFAULT_PROTECTION, args.cutoff),
        StrategyKind::Asap => libmtg_doomsday::goldfish::run_goldfish_case(&deck, args.games, &libmtg_doomsday::goldfish::CaseConfig {
            cutoff: args.cutoff,
            mull: args.mull_mode(),
            mull_cutoff: None,
            on_play: if args.play { Some(true) } else if args.draw { Some(false) } else { None },
            car: false,
            hate: None,
            play: Default::default(),
            interact: false,
            desperation: !args.no_desperation,
            fixed_hand: None,
        }),
        StrategyKind::BaselineAggro => libmtg_doomsday::run_goldfish_baseline_aggro(
            &deck, args.games, DEFAULT_PROTECTION, args.cutoff,
        ),
    };
    print_report(&stats, args.cutoff);
    ExitCode::SUCCESS
}

/// Resolve a `--deck` argument (URL or file path) to the engine deck format.
fn load_deck(spec: &str) -> Result<Vec<(String, i32, String)>, String> {
    let deck = if spec.starts_with("http://") || spec.starts_with("https://") {
        libmtg_decklist::from_url(spec).map_err(|e| e.to_string())?
    } else {
        let content = std::fs::read_to_string(spec)
            .map_err(|e| format!("reading deck file {spec}: {e}"))?;
        libmtg_decklist::Decklist::parse_text(&content)
    };
    if deck.main.is_empty() {
        return Err(format!("no mainboard cards parsed from {spec}"));
    }
    Ok(deck.to_engine_deck())
}

fn bar(c: u32, max: u32, width: usize) -> String {
    let n = if max == 0 {
        0
    } else {
        (c as usize * width) / max as usize
    };
    "█".repeat(n)
}

fn print_report(s: &GoldfishStats, cutoff: u32) {
    println!("\n══ Doomsday goldfish — {} games ══", s.games);
    let cutoff_t = cutoff.min(u8::MAX as u32) as u8;
    println!(
        "  P(cast by T{}): {:.1}%   ← cut-off objective",
        cutoff_t,
        100.0 * s.cast_by(cutoff_t)
    );
    println!(
        "  cast DD:         {} ({:.1}%)",
        s.successes(),
        100.0 * (1.0 - s.fail_rate())
    );
    println!("  failed:          {} ({:.1}%)", s.fails, 100.0 * s.fail_rate());
    println!("  mean cast turn:  {:.2}", s.mean_cast_turn());
    println!("  mean protection: {:.2}", s.mean_protection());
    if s.plan_fails > 0 {
        println!("  plan steps refused by the engine: {} games ({:.1}%)", s.plan_fails, 100.0 * s.plan_fails as f64 / s.games.max(1) as f64);
    }
    if s.tamiyo_cast > 0 {
        println!("  Tamiyo cast with spare mana: {} ({:.1}% of games), flipped: {}",
            s.tamiyo_cast, 100.0 * s.tamiyo_cast as f64 / s.games.max(1) as f64, s.tamiyo_flipped);
    }

    if !s.mull_count.is_empty() {
        let kept: u32 = s.mull_count.values().sum();
        println!("\n  mulligans (kept at each hand size) + predicted vs realized P(cast by T{cutoff_t}):");
        for k in 0u8..=3 {
            let n = s.mull_count.get(&k).copied().unwrap_or(0);
            if n == 0 { continue; }
            let avg = s.mull_pred_sum.get(&k).copied().unwrap_or(0.0) / n as f64;
            let realized = s.mull_cast.get(&k).copied().unwrap_or(0) as f64 / n as f64;
            println!("    {} cards: {:>6} ({:>4.1}% of keeps)   pred {:.3}  realized {:.3}",
                7 - k, n, 100.0 * n as f64 / kept.max(1) as f64, avg, realized);
        }
        if s.kept7_count > 0 && s.mull7_count > 0 {
            println!("    air in opening 7 — kept-at-7: {:.2}   mulliganed: {:.2}",
                s.kept7_air_sum as f64 / s.kept7_count as f64,
                s.mull7_air_sum as f64 / s.mull7_count as f64);
        }
        let det = s.deterministic_cast;
        let sto = s.stochastic_cast;
        let g = s.games.max(1) as f64;
        println!("\n  how we got there (by T{cutoff_t}):");
        println!("    deterministic line in opening hand: {:>6} ({:.1}%)", det, 100.0 * det as f64 / g);
        println!("    drew / cantripped into it:          {:>6} ({:.1}%)", sto, 100.0 * sto as f64 / g);
        println!("    not by cutoff:                      {:>6} ({:.1}%)",
            s.games - det - sto, 100.0 * (s.games - det - sto) as f64 / g);
        let (mm, mp, mb, mn) = (s.miss_mana, s.miss_payoff, s.miss_both, s.miss_neither);
        if mm + mp + mb + mn > 0 {
            println!("      \u{21b3} missing mana (no BBB):  {:>6} ({:.1}%)", mm, 100.0 * mm as f64 / g);
            println!("      \u{21b3} missing payoff (no DD): {:>6} ({:.1}%)", mp, 100.0 * mp as f64 / g);
            println!("      \u{21b3} missing both:           {:>6} ({:.1}%)", mb, 100.0 * mb as f64 / g);
            if mn > 0 {
                println!("      \u{21b3} had both (timing gap):  {:>6} ({:.1}%)", mn, 100.0 * mn as f64 / g);
            }
        }
    }

    if !s.samples.is_empty() {
        println!("\n  sample games (mulligans + kept opening hand → outcome):");
        for g in &s.samples {
            for m in &g.mulligans {
                println!("    [ mull ] {}", m.join(", "));
            }
            let outcome = g.cast_turn.map_or("no cast".to_string(), |t| format!("cast T{t}"));
            println!("    [keep {}] {}  →  {}", 7 - g.mulls, g.hand.join(", "), outcome);
        }
    }

    println!("\n  cast-turn distribution:");
    let max_c = s.cast_turn.values().copied().max().unwrap_or(1);
    for t in 1..=cutoff_t {
        let c = s.cast_turn.get(&t).copied().unwrap_or(0);
        println!(
            "    T{:<2} {:>7} {:>5.1}% │{}",
            t,
            c,
            100.0 * c as f64 / s.games.max(1) as f64,
            bar(c, max_c, 40)
        );
    }

    println!("\n  protection in hand at cast (of {} casts):", s.successes());
    let max_p = s.protection.values().copied().max().unwrap_or(1);
    let maxk = s.protection.keys().copied().max().unwrap_or(0);
    for k in 0..=maxk {
        let c = s.protection.get(&k).copied().unwrap_or(0);
        println!(
            "    {} {:>7} {:>5.1}% │{}",
            k,
            c,
            100.0 * c as f64 / s.successes().max(1) as f64,
            bar(c, max_p, 40)
        );
    }

    // Cumulative "cast by turn N" curve.
    use textplots::{Chart, Plot, Shape};
    let pts: Vec<(f32, f32)> = (1..=cutoff_t)
        .map(|t| (t as f32, (100.0 * s.cast_by(t)) as f32))
        .collect();
    println!("\n  P(cast by turn) %:");
    Chart::new(100, 50, 1.0, cutoff_t as f32)
        .lineplot(&Shape::Lines(&pts))
        .display();
}

/// `Name=a-b|Name=x,y,z` → per card, the counts to try.
fn parse_sweep(spec: &str) -> Result<Vec<(String, Vec<i32>)>, String> {
    let mut axes = Vec::new();
    for part in spec.split('|') {
        let (name, counts) = part.split_once('=').ok_or_else(|| format!("bad sweep item {part:?} (want Name=a-b or Name=x,y)"))?;
        let counts: Vec<i32> = if let Some((a, b)) = counts.split_once('-') {
            let a: i32 = a.trim().parse().map_err(|_| format!("bad range {counts:?}"))?;
            let b: i32 = b.trim().parse().map_err(|_| format!("bad range {counts:?}"))?;
            (a..=b).collect()
        } else {
            counts.split(',').map(|c| c.trim().parse().map_err(|_| format!("bad count {c:?}"))).collect::<Result<_, _>>()?
        };
        axes.push((name.trim().to_string(), counts));
    }
    Ok(axes)
}

/// `base` with each card in `set` at its count, the deck size restored from `fill`:
/// extra cards displace `fill` copies in order, missing cards become copies of `fill[0]`.
fn compose(base: &[(String, i32, String)], set: &[(String, i32)], fill: &[String]) -> Result<Vec<(String, i32, String)>, String> {
    let mut main: Vec<(String, i32)> = base.iter().filter(|(_, _, b)| b == "main").map(|(n, q, _)| (n.clone(), *q)).collect();
    let mut delta = 0;
    for (name, count) in set {
        match main.iter_mut().find(|(n, _)| n == name) {
            Some(e) => {
                delta += count - e.1;
                e.1 = *count;
            }
            None => {
                delta += count;
                main.push((name.clone(), *count));
            }
        }
    }
    if delta > 0 {
        for f in fill {
            if delta == 0 {
                break;
            }
            if let Some(e) = main.iter_mut().find(|(n, _)| n == f) {
                let cut = e.1.min(delta);
                e.1 -= cut;
                delta -= cut;
            }
        }
        if delta > 0 {
            return Err(format!("sweep {set:?}: {delta} cards over with nothing left to cut (--fill)"));
        }
    } else if delta < 0 {
        let f = fill.first().ok_or("sweep removes cards: --fill needed")?;
        match main.iter_mut().find(|(n, _)| n == f) {
            Some(e) => e.1 -= delta,
            None => main.push((f.clone(), -delta)),
        }
    }
    Ok(main.into_iter().filter(|(_, q)| *q > 0).map(|(n, q)| (n, q, "main".to_string())).collect())
}
