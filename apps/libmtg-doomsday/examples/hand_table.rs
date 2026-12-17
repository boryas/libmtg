//! One table of opening hands for every Doomsday list. Whether a hand has a guaranteed
//! line depends on its cards' roles, not on the rest of the deck, so each multiset of up
//! to seven roles is planned once; a list only weights the multisets (multivariate
//! hypergeometric over its role counts). Assumes the library still holds Doomsday and
//! an untapped blue-black dual for the fetches to find.
//!
//!     cargo run --release --example hand_table -- CHECK_HANDS DECK.txt...

use std::collections::HashMap;

use libmtg_decklist::Decklist;
use libmtg_doomsday::goldfish::ladder::{qualifies, qualifies_at_size, KeepRule};
use libmtg_engine::{build_catalog, PlayerId, PlayerState, SimState, Zone};

const RULES: [&str; 4] = ["det1", "det2", "det1+prot", "det2+prot"];
const FLOOR: usize = 3;
const NONE: u8 = 9;

/// The card that stands for each role in the table.
const REPS: [&str; 21] = [
    "Doomsday", "Personal Tutor", "Lotus Petal", "Dark Ritual", "Cabal Ritual", "Lion's Eye Diamond",
    "Ponder", "Flow State", "Street Wraith", "Edge of Autumn",
    "Underground Sea", "Undercity Sewers", "Island", "Swamp", "Cavern of Souls", "Polluted Delta",
    "Force of Will", "Daze", "Thoughtseize", "Murktide Regent", "Orcish Bowmasters",
];

fn class_of(name: &str) -> usize {
    let rep = match name {
        "Brainstorm" | "Consider" | "Preordain" => "Ponder",
        "Scalding Tarn" | "Misty Rainforest" | "Verdant Catacombs" | "Flooded Strand" | "Marsh Flats" | "Bloodstained Mire" => "Polluted Delta",
        "Misdirection" => "Force of Will",
        "Duress" => "Thoughtseize",
        "Force of Negation" | "Thassa's Oracle" | "Jace, Wielder of Mysteries" | "Tamiyo, Inquisitive Student" => "Murktide Regent",
        "Dauthi Voidwalker" | "Fatal Push" => "Orcish Bowmasters",
        n => n,
    };
    REPS.iter().position(|r| *r == rep).unwrap_or_else(|| panic!("no role for {name}"))
}

/// A multiset of roles as its sorted members, five bits each (stored plus one).
fn key(sorted: &[usize]) -> u64 {
    sorted.iter().fold(0, |k, &c| k << 5 | (c as u64 + 1))
}

fn multisets(size: usize) -> Vec<Vec<usize>> {
    fn go(from: usize, size: usize, cur: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        if cur.len() == size {
            return out.push(cur.clone());
        }
        for c in from..REPS.len() {
            cur.push(c);
            go(c, size, cur, out);
            cur.pop();
        }
    }
    let mut out = Vec::new();
    go(0, size, &mut Vec::new(), &mut out);
    out
}

type Table = HashMap<u64, [u8; 4]>;

/// Per multiset, the fewest of its cards that satisfy each rule.
fn build() -> (Table, usize, [Vec<Vec<usize>>; 4]) {
    let rules: Vec<KeepRule> = RULES.iter().map(|r| KeepRule::parse(r).unwrap()).collect();
    let catalog = build_catalog();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut table = Table::new();
    let mut plans = 0;
    let mut cores: [Vec<Vec<usize>>; 4] = Default::default();
    for size in FLOOR..=7 {
        let sets = multisets(size);
        let parts: Vec<Vec<(u64, [u8; 4], usize)>> = std::thread::scope(|sc| {
            let (table, rules, catalog) = (&table, &rules, &catalog);
            let handles: Vec<_> = sets
                .chunks(sets.len().div_ceil(threads))
                .map(|chunk| {
                    sc.spawn(move || {
                        let mut st = SimState::new(PlayerState::new("us"), PlayerState::new("opp"));
                        for r in REPS {
                            st.catalog.insert(r.to_string(), catalog[r].clone());
                        }
                        let ids: Vec<Vec<_>> = REPS.iter().map(|r| (0..8).map(|_| st.place_card(PlayerId::Us, r, Zone::Library)).collect()).collect();
                        chunk
                            .iter()
                            .map(|set| {
                                let mut v = [NONE; 4];
                                let mut asked = 0;
                                if size > FLOOR {
                                    for i in 0..size {
                                        let mut sub = set.clone();
                                        sub.remove(i);
                                        for (a, b) in v.iter_mut().zip(table[&key(&sub)]) {
                                            *a = (*a).min(b);
                                        }
                                    }
                                }
                                if v.contains(&NONE) && set[0] <= 1 {
                                    let mut n = [0usize; 21];
                                    let hand: Vec<_> = set.iter().map(|&c| { n[c] += 1; ids[c][n[c] - 1] }).collect();
                                    for &id in &hand {
                                        st.rezone(id, Zone::Hand { known: false });
                                    }
                                    for (a, rule) in v.iter_mut().zip(rules) {
                                        if *a == NONE {
                                            asked += 1;
                                            if qualifies(&st, PlayerId::Us, *rule) {
                                                *a = size as u8;
                                            }
                                        }
                                    }
                                    for &id in &hand {
                                        st.rezone(id, Zone::Library);
                                    }
                                }
                                (key(set), v, asked)
                            })
                            .collect()
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for ((k, v, asked), set) in parts.into_iter().flatten().zip(&sets) {
            for r in 0..4 {
                if v[r] as usize == size {
                    cores[r].push(set.clone());
                }
            }
            plans += asked;
            table.insert(k, v);
        }
    }
    (table, plans, cores)
}

fn choose(n: usize, k: usize) -> f64 {
    if k > n { 0.0 } else { (0..k).map(|i| (n - i) as f64 / (i + 1) as f64).product() }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let checks: usize = args.next().expect("CHECK_HANDS").parse().unwrap();
    let t = std::time::Instant::now();
    let (table, plans, cores) = build();
    let sevens: Vec<(Vec<usize>, [u8; 4])> = multisets(7).into_iter().map(|s| { let v = table[&key(&s)]; (s, v) }).collect();
    println!("{} hands of {FLOOR}-7 roles, {} sevens, {plans} questions to the planner, {:.0}s", table.len(), sevens.len(), t.elapsed().as_secs_f64());
    println!("minimal hands per rule: {:?}", RULES.iter().zip(&cores).map(|(r, c)| format!("{r} {}", c.len())).collect::<Vec<_>>());

    let catalog = build_catalog();
    for path in args {
        let deck = Decklist::parse_text(&std::fs::read_to_string(&path).unwrap()).to_engine_deck();
        let mut counts = [0usize; 21];
        for (n, q, b) in &deck {
            if b == "main" {
                counts[class_of(n)] += *q as usize;
            }
        }
        let total: usize = counts.iter().sum();
        let t = std::time::Instant::now();
        let mut p = [[0.0f64; 8]; 4];
        for (set, v) in &sevens {
            let mut n = [0usize; 21];
            set.iter().for_each(|&c| n[c] += 1);
            let w: f64 = set.iter().enumerate().filter(|&(i, &c)| i == 0 || set[i - 1] != c).map(|(_, &c)| choose(counts[c], n[c])).product();
            for r in 0..4 {
                for s in (v[r] as usize)..=7 {
                    p[r][s] += w;
                }
            }
        }
        let all = choose(total, 7);
        println!("\n== {path}: {total} cards, summed in {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
        for r in 0..4 {
            let q: Vec<f64> = (4..=7).rev().map(|s| p[r][s] / all).collect();
            let from6 = 1.0 - q[1..].iter().map(|x| 1.0 - x).product::<f64>();
            println!("{:<10} 7: {:5.2}  6: {:5.2}  5: {:5.2}  4: {:5.2}   mulligan a seven, stop at 4: {:5.2}", RULES[r], 100.0 * q[0], 100.0 * q[1], 100.0 * q[2], 100.0 * q[3], 100.0 * from6);
        }
        let hands = libmtg_doomsday::goldfish::deal_opening_hands(&deck, checks);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let bad = std::sync::Mutex::new(Vec::new());
        std::thread::scope(|sc| {
            for _ in 0..std::thread::available_parallelism().map_or(1, |n| n.get()) {
                sc.spawn(|| loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(hand) = hands.get(i) else { break };
                    let mut st = SimState::new(PlayerState::new("us"), PlayerState::new("opp"));
                    for (n, _, _) in &deck {
                        st.catalog.insert(n.clone(), catalog[n].clone());
                    }
                    hand.iter().for_each(|n| { st.place_card(PlayerId::Us, n, Zone::Hand { known: false }); });
                    for n in libmtg_doomsday::goldfish::oracle::library_for(&deck, hand) {
                        st.place_card(PlayerId::Us, &n, Zone::Library);
                    }
                    let mut set: Vec<usize> = hand.iter().map(|n| class_of(n)).collect();
                    set.sort();
                    let v = table[&key(&set)];
                    for (r, spec) in RULES.iter().enumerate() {
                        let rule = KeepRule::parse(spec).unwrap();
                        let direct = (4..=7).rev().take_while(|&s| qualifies_at_size(&st, PlayerId::Us, rule, s)).last().map_or(NONE, |s| s as u8);
                        if direct != if v[r] == NONE { NONE } else { v[r].max(4) } {
                            bad.lock().unwrap().push(format!("{spec}: planner {direct} table {} for {}", v[r], hand.join(" | ")));
                        }
                    }
                });
            }
        });
        let bad = bad.into_inner().unwrap();
        println!("{checks} dealt sevens x 4 rules against the planner on the real list: {} differ", bad.len());
        bad.iter().take(8).for_each(|b| println!("  {b}"));
    }
}
