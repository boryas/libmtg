//! Keep table by cutoff turn: for sampled seven-card deals, the best n-card keep's
//! P(cast by the cutoff) for every n, and the London-mulligan induction over it. Turn 1
//! is the exact oracle; later cutoffs the opening-hand-looks evaluator (`prob`).

use rand::rngs::SmallRng;
use rand::seq::SliceRandom;
use rand::SeedableRng;

use super::oracle::Oracle;
use super::prob::Prob;

/// One sampled seven with `best[n]` = the best `n`-card keep's P(cast turn 1), n = 3..=7.
pub struct T1Deal {
    pub hand: Vec<String>,
    pub best: [f64; 8],
    pub secs: f64,
}

impl T1Deal {
    pub fn line(&self) -> String {
        let b: Vec<String> = (3..=7).map(|n| format!("{:.6}", self.best[n])).collect();
        format!("{}\t{:.2}\t{}", b.join("\t"), self.secs, self.hand.join(" | "))
    }

    pub fn parse(line: &str) -> Option<T1Deal> {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 7 {
            return None;
        }
        let mut best = [0.0; 8];
        for n in 3..=7 {
            best[n] = f[n - 3].parse().ok()?;
        }
        Some(T1Deal { hand: f[6].split(" | ").map(str::to_string).collect(), best, secs: f[5].parse().ok()? })
    }
}

/// Sample `deals` sevens from `deck` and evaluate every keep size, over all cores.
/// `skip_below[n]`: a keep at `n` cards is not evaluated when the seven's own value
/// is at most this — it cannot beat mulliganing. Exact when the thresholds are at or
/// below the induction's V(n−1) (the guaranteed-only ladder's V is such a bound).
pub fn t1_deals(deck: &[(String, i32, String)], deals: usize, on_play: bool, seed: u64, cutoff: u32, skip_below: [f64; 8], threads: usize, mut report: impl FnMut(&T1Deal)) -> Vec<T1Deal> {
    let mut pool: Vec<String> = Vec::new();
    for (name, qty, board) in deck {
        if board == "main" {
            for _ in 0..*qty {
                pool.push(name.clone());
            }
        }
    }
    let mut rng = SmallRng::seed_from_u64(seed);
    let hands: Vec<(Vec<String>, Vec<String>)> = (0..deals)
        .map(|_| {
            pool.shuffle(&mut rng);
            let (h, l) = pool.split_at(7);
            (h.to_vec(), l.to_vec())
        })
        .collect();
    let catalog = libmtg_engine::build_catalog();
    let threads = if threads == 0 { std::thread::available_parallelism().map_or(1, |n| n.get()) } else { threads };
    let next = std::sync::atomic::AtomicUsize::new(0);
    let (tx, rx) = std::sync::mpsc::channel::<(usize, T1Deal)>();
    let mut out: Vec<Option<T1Deal>> = (0..deals).map(|_| None).collect();
    std::thread::scope(|sc| {
        for _ in 0..threads.min(deals.max(1)) {
            let tx = tx.clone();
            let next = &next;
            let hands = &hands;
            let catalog = &catalog;
            sc.spawn(move || loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= hands.len() {
                    break;
                }
                let t = std::time::Instant::now();
                let mut best = [0.0; 8];
                // Larger keeps first: a keep's value bounds every keep inside it, so a
                // zero at n ends the enumeration.
                // `KEEP_TABLE_PROB=1`: the opening-hand-looks evaluator at turn 1 too (the
                // oracle also casts drawn cantrips; see `prob`).
                if cutoff <= 1 && std::env::var_os("KEEP_TABLE_PROB").is_none() {
                    let mut o = Oracle::new(catalog, &hands[i].0, &hands[i].1);
                    for n in (3..=7).rev() {
                        if n < 7 && best[n + 1] == 0.0 {
                            break;
                        }
                        best[n] = o.best_keep(n, on_play);
                    }
                } else {
                    let mut p = Prob::new(catalog, &hands[i].0, &hands[i].1, cutoff);
                    best[7] = p.best_keep(7, on_play);
                    // The forced keep always counts; a smaller keep only when the seven's
                    // value (a bound on it) could beat mulliganing.
                    if best[7] > 0.0 {
                        best[3] = p.best_keep(3, on_play);
                        for n in 4..=6 {
                            if best[7] > skip_below[n - 1] {
                                best[n] = p.best_keep(n, on_play);
                            }
                        }
                    }
                }
                let d = T1Deal { hand: hands[i].0.clone(), best, secs: t.elapsed().as_secs_f64() };
                tx.send((i, d)).expect("collector alive");
            });
        }
        drop(tx);
        for (i, d) in rx {
            report(&d);
            out[i] = Some(d);
        }
    });
    out.into_iter().map(|d| d.expect("every deal evaluated")).collect()
}

/// The London induction over `deals`: `value[n]` is P(cast turn 1) entering a mulligan
/// to `n` cards under the optimal keep rule (keep when the best keep beats `value[n-1]`),
/// `keep[n]` the share of sevens kept at `n`, `det_value[n]` the same under the rule
/// "keep only a guaranteed cast" (the 3-card hand is kept regardless).
pub struct T1Ladder {
    pub value: [f64; 8],
    pub keep: [f64; 8],
    pub det_value: [f64; 8],
    pub det_keep: [f64; 8],
    /// Share of deals kept at `n` whose best keep is not a guaranteed cast.
    pub keep_uncertain: [f64; 8],
    pub deals: usize,
}

pub fn t1_ladder(deals: &[T1Deal]) -> T1Ladder {
    let n_deals = deals.len() as f64;
    let mut l = T1Ladder { value: [0.0; 8], keep: [0.0; 8], det_value: [0.0; 8], det_keep: [0.0; 8], keep_uncertain: [0.0; 8], deals: deals.len() };
    let det = |p: f64| p >= 1.0 - 1e-9;
    l.value[3] = deals.iter().map(|d| d.best[3]).sum::<f64>() / n_deals;
    l.det_value[3] = l.value[3];
    l.keep[3] = 1.0;
    l.det_keep[3] = 1.0;
    l.keep_uncertain[3] = deals.iter().filter(|d| !det(d.best[3])).count() as f64 / n_deals;
    for n in 4..=7 {
        let below = l.value[n - 1];
        let mut v = 0.0;
        let mut kept = 0usize;
        let mut uncertain = 0usize;
        for d in deals {
            if d.best[n] > below {
                v += d.best[n];
                kept += 1;
                if !det(d.best[n]) {
                    uncertain += 1;
                }
            } else {
                v += below;
            }
        }
        l.value[n] = v / n_deals;
        l.keep[n] = kept as f64 / n_deals;
        l.keep_uncertain[n] = uncertain as f64 / n_deals;
        let dbelow = l.det_value[n - 1];
        let dk = deals.iter().filter(|d| det(d.best[n])).count();
        l.det_value[n] = (dk as f64 + (deals.len() - dk) as f64 * dbelow) / n_deals;
        l.det_keep[n] = dk as f64 / n_deals;
    }
    l
}

impl T1Ladder {
    pub fn render(&self) -> String {
        let mut s = format!("deals {}\n", self.deals);
        s.push_str("size  V(n)    keep%  uncertain-keep%  | det-only V(n)  keep%\n");
        for n in (3..=7).rev() {
            s.push_str(&format!(
                "{n}     {:6.2}  {:5.1}  {:5.1}            | {:6.2}         {:5.1}\n",
                100.0 * self.value[n], 100.0 * self.keep[n], 100.0 * self.keep_uncertain[n], 100.0 * self.det_value[n], 100.0 * self.det_keep[n]
            ));
        }
        s
    }
}
