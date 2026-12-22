//! Score every line `Question::lines` offers for each hand (`|`-separated, one per line):
//!
//!     cargo run --release --example dig_lines -- DECK.txt HANDS.txt CUTOFF play|draw [prot]

use libmtg_decklist::Decklist;
use libmtg_doomsday::goldfish::hand_table::{reach, roles, HandTable, ROLES, RULES};
use libmtg_doomsday::goldfish::prob::dig::{outs_needed, Hit, Question, Step};

fn show(line: &[Step]) -> String {
    line.iter()
        .map(|s| match s {
            Step::Land(c) => format!("play {c}"),
            Step::Crack(c) => format!("crack {c}"),
            Step::Cast(c) => c.clone(),
            Step::Surveil(c) => format!("end of turn: {c} for a surveil land"),
            Step::Pass => "/ T2".to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let deck = Decklist::parse_text(&std::fs::read_to_string(&a[0]).unwrap()).to_engine_deck();
    let catalog = libmtg_engine::build_catalog();
    let cutoff: u32 = a[2].parse().unwrap();
    let hit = if a.iter().any(|x| x == "prot") { Hit::Protected } else { Hit::Cast };
    let table = HandTable::new();
    let by_name = roles(&catalog, &deck);
    let mut counts = [0usize; ROLES.len()];
    deck.iter().filter(|(_, _, b)| b == "main").for_each(|(n, q, _)| counts[by_name[n]] += *q as usize);
    let odds = table.odds(&counts);
    for (r, row) in RULES.iter().zip(&odds) {
        println!("{r:<10} 7/6/5/4: {:.2} {:.2} {:.2} {:.2}  mulligan a seven to 4: {:.2}", 100.0 * row[7], 100.0 * row[6], 100.0 * row[5], 100.0 * row[4], 100.0 * reach(row, 7, 4));
    }
    let rule = (cutoff as usize - 1) + if hit == Hit::Protected { 2 } else { 0 };
    let mull = reach(&odds[rule], 7, 4);
    for text in std::fs::read_to_string(&a[1]).unwrap().lines() {
        let (text, under) = text.split_once(';').unwrap_or((text, ""));
        let hand: Vec<String> = text.split('|').map(str::to_string).collect();
        let bottom: Vec<String> = under.split('|').filter(|c| !c.is_empty()).map(str::to_string).collect();
        let q = Question { catalog: &catalog, deck: &deck, hand: &hand, bottom: &bottom, cutoff, on_play: a[3] != "draw", hit: hit.clone(), land_looks: std::env::var("DIG_NO_LAND_LOOKS").is_err() };
        println!("\n{text}\n  outs {:?}  guaranteed {}", q.outs(), q.guaranteed().is_some());
        let t = std::time::Instant::now();
        let lines = q.lines();
        let mut scorer = q.scorer(&[]);
        let mut scored: Vec<_> = lines.iter().map(|l| { let t = std::time::Instant::now(); let v = scorer.score(l, 0); (v.p, t.elapsed().as_secs_f64(), l) }).collect();
        println!("  {} lines, {:.2}s", lines.len(), t.elapsed().as_secs_f64());
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (p, s, l) in scored.iter().take(6) {
            println!("  {p:.6} ({s:.2}s) {}", show(l));
        }
        if let Some((_, _, l)) = scored.first() {
            let t = std::time::Instant::now();
            let singles: Vec<String> = q.outs().into_iter().map(|(n, _)| n).collect();
            let e = q.scorer(&[]).explain(l, &singles, std::env::var("DIG_BUDGET").ok().and_then(|n| n.parse().ok()).unwrap_or(0));
            println!("  explained in {:.2}s (coarse: {}): {e:?}", t.elapsed().as_secs_f64(), e.coarse);
            let t = std::time::Instant::now();
            println!("  outs needed to match {mull:.3}: {:?} ({:.2}s)", outs_needed(&q, l, [mull], 24)[0], t.elapsed().as_secs_f64());
        }
    }
}
