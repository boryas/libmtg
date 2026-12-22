//! Guaranteed hands for every Doomsday list at once. Whether a hand has a guaranteed line
//! depends on its cards' roles, not on the rest of the deck, so a list's mulligan ladder
//! is the sum over seven-card multisets of roles of their multivariate hypergeometric
//! weight. The rules are monotone in the hand, so `hand_cores.txt`, the hands that satisfy
//! a rule but do not after losing any card, decides every multiset. It is written by
//! `examples/hand_cores.rs` and has to be rewritten when the planner changes.
//!
//! Assumes the library still holds Doomsday and the lands the fetches look for.

use std::collections::HashMap;

use libmtg_engine::{CardDef, Color, PlayerId, PlayerState, SimState, Zone};

use super::ladder::{qualifies, KeepRule};
use super::plan::{self, Role};
use super::recipe;

/// The card that stands for each role.
pub const ROLES: [&str; 21] = [
    "Doomsday", "Personal Tutor", "Lotus Petal", "Dark Ritual", "Cabal Ritual", "Lion's Eye Diamond",
    "Ponder", "Flow State", "Street Wraith", "Edge of Autumn",
    "Underground Sea", "Undercity Sewers", "Island", "Swamp", "Cavern of Souls", "Polluted Delta",
    "Force of Will", "Daze", "Thoughtseize", "Murktide Regent", "Orcish Bowmasters",
];
const N: usize = ROLES.len();
const BLANK: usize = N - 1;

/// The rules the table answers, in the order of [`Need`].
pub const RULES: [&str; 4] = ["det1", "det2", "det1+prot", "det2+prot"];
/// Fewest cards of a hand that satisfy each rule; [`NEVER`] if the hand does not.
pub type Need = [u8; 4];
pub const NEVER: u8 = 9;
/// No hand of two cards casts Doomsday.
const SMALLEST: usize = 3;

const CORES: &str = include_str!("hand_cores.txt");

fn role(state: &SimState, name: &str, def: &CardDef, id: libmtg_engine::ObjId) -> usize {
    let rep = match plan::role_of(state, PlayerId::Us, id) {
        Role::Doomsday => "Doomsday",
        Role::Tutor { pip: Color::Blue } => "Personal Tutor",
        Role::Petal => "Lotus Petal",
        Role::Ritual { generic: 0 } => "Dark Ritual",
        Role::Ritual { generic: 1 } => "Cabal Ritual",
        Role::Led => "Lion's Eye Diamond",
        Role::Cantrip { generic: 0 } => "Ponder",
        Role::Cantrip { generic: 1 } => "Flow State",
        Role::Cycler { sacrifices: false } => "Street Wraith",
        Role::Cycler { sacrifices: true } => "Edge of Autumn",
        Role::Land(l) => match (l.black, l.blue, l.fetch, l.enters_tapped) {
            (true, true, true, _) => "Polluted Delta",
            (true, _, false, true) => "Undercity Sewers",
            (true, true, false, false) => "Underground Sea",
            (true, false, _, _) => "Swamp",
            (false, true, _, false) => "Island",
            _ if l.any && !l.enters_tapped => "Cavern of Souls",
            _ => "Orcish Bowmasters",
        },
        _ => match recipe::defence_class(name, def) {
            Some("pitch") => "Force of Will",
            Some("daze") => "Daze",
            Some("strip") => "Thoughtseize",
            Some(_) => "Murktide Regent",
            None => "Orcish Bowmasters",
        },
    };
    ROLES.iter().position(|r| *r == rep).expect("a role")
}

/// Each main-deck card's role. Cards outside `catalog` are blanks.
pub fn roles(catalog: &HashMap<String, CardDef>, deck: &[(String, i32, String)]) -> HashMap<String, usize> {
    let mut st = SimState::new(PlayerState::new("us"), PlayerState::new("opp"));
    let mut ids = Vec::new();
    for (n, q, b) in deck {
        if b == "main" && *q > 0 {
            if let Some(d) = catalog.get(n) {
                st.catalog.insert(n.clone(), d.clone());
                ids.push((n, Some(st.place_card(PlayerId::Us, n, Zone::Library))));
            } else {
                ids.push((n, None));
            }
        }
    }
    ids.into_iter().map(|(n, id)| (n.clone(), id.map_or(BLANK, |id| role(&st, n, &catalog[n], id)))).collect()
}

pub struct HandTable {
    /// By hand size, then by [`HandTable::rank`].
    need: Vec<Vec<Need>>,
    binom: [[u32; 8]; N + 8],
}

impl HandTable {
    /// The table the minimal hands imply.
    pub fn new() -> HandTable {
        let mut t = HandTable { need: vec![Vec::new(); 8], binom: [[0; 8]; N + 8] };
        for n in 0..t.binom.len() {
            t.binom[n][0] = 1;
            for k in 1..8 {
                t.binom[n][k] = if n == 0 { 0 } else { t.binom[n - 1][k - 1] + t.binom[n - 1][k] };
            }
        }
        let mut cores: HashMap<Vec<usize>, Need> = HashMap::new();
        for line in CORES.lines() {
            let (rule, hand) = line.split_once(' ').expect("rule and hand");
            let hand: Vec<usize> = hand.bytes().map(|b| (b - b'a') as usize).collect();
            let size = hand.len() as u8;
            cores.entry(hand).or_insert([NEVER; 4])[rule.parse::<usize>().expect("rule index")] = size;
        }
        for size in SMALLEST..=7 {
            let mut level = vec![[NEVER; 4]; t.binom[N + size - 1][size] as usize];
            each_hand(size, &mut |hand| {
                let mut v = cores.get(hand).copied().unwrap_or([NEVER; 4]);
                if size > SMALLEST {
                    t.without_one(hand, |smaller| {
                        for (a, b) in v.iter_mut().zip(smaller) {
                            *a = (*a).min(b);
                        }
                    });
                }
                level[t.rank(hand)] = v;
            });
            t.need[size] = level;
        }
        t
    }

    /// The needs of `hand` (sorted) less each of its cards.
    fn without_one(&self, hand: &[usize], mut f: impl FnMut(Need)) {
        let mut sub = [0usize; 7];
        for i in 0..hand.len() {
            if i > 0 && hand[i] == hand[i - 1] {
                continue;
            }
            sub[..i].copy_from_slice(&hand[..i]);
            sub[i..hand.len() - 1].copy_from_slice(&hand[i + 1..]);
            f(self.get(&sub[..hand.len() - 1]));
        }
    }

    /// Position of a sorted multiset among those of its size (the combinatorial number
    /// system over `card + index`, which is strictly increasing).
    fn rank(&self, hand: &[usize]) -> usize {
        hand.iter().enumerate().map(|(i, &c)| self.binom[c + i][i + 1] as usize).sum()
    }

    /// `hand`: 3 to 7 roles, sorted.
    pub fn get(&self, hand: &[usize]) -> Need {
        self.need[hand.len()][self.rank(hand)]
    }

    /// Per rule, P(a fresh seven holds a guaranteed hand of at most `s` cards) at index `s`.
    pub fn odds(&self, counts: &[usize; N]) -> [[f64; 8]; 4] {
        let total: usize = counts.iter().sum();
        let mut p = [[0.0f64; 8]; 4];
        let choose: Vec<[f64; 8]> = counts.iter().map(|&n| std::array::from_fn(|k| binomial(n, k))).collect();
        let live: Vec<usize> = (0..N).filter(|&c| counts[c] > 0).collect();
        self.sum(&live, &choose, &mut Vec::with_capacity(7), 1.0, &mut p);
        let all = binomial(total, 7);
        for row in &mut p {
            for s in 1..8 {
                row[s] += row[s - 1];
            }
            row.iter_mut().for_each(|x| *x /= all);
        }
        p
    }

    fn sum(&self, live: &[usize], choose: &[[f64; 8]], hand: &mut Vec<usize>, w: f64, p: &mut [[f64; 8]; 4]) {
        if hand.len() == 7 {
            for (row, need) in p.iter_mut().zip(self.get(hand)) {
                if need != NEVER {
                    row[need as usize] += w;
                }
            }
            return;
        }
        let Some((&c, rest)) = live.split_first() else { return };
        let from = hand.len();
        for k in 0..=7 - from {
            let ways = choose[c][k];
            if ways == 0.0 {
                break;
            }
            self.sum(rest, choose, hand, w * ways, p);
            hand.push(c);
        }
        hand.truncate(from);
    }
}

impl Default for HandTable {
    fn default() -> Self {
        HandTable::new()
    }
}

/// P(reaching a guaranteed hand) by mulliganing a `from`-card hand, stopping at `floor`
/// cards: `odds` is one rule's row of [`HandTable::odds`].
pub fn reach(odds: &[f64; 8], from: usize, floor: usize) -> f64 {
    1.0 - (floor..from).map(|s| 1.0 - odds[s]).product::<f64>()
}

/// One card of a [`Package`]: any of these roles fills it.
pub type Slot = Vec<usize>;
/// Minimal hands that differ only in which role fills each slot: every choice of one
/// role per slot is a minimal hand.
pub type Package = Vec<Slot>;

/// The minimal hands of rule `rule` that a list with `counts` can hold, as packages, each
/// with P(a fresh seven contains one of its hands), likeliest first. Every minimal hand
/// is in exactly one package; sevens can hold several, so the odds do not add up.
pub fn packages(counts: &[usize; N], rule: usize) -> Vec<(Package, f64)> {
    let mut packs: Vec<Package> = CORES
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(r, _)| r.parse() == Ok(rule))
        .map(|(_, hand)| hand.bytes().map(|b| vec![(b - b'a') as usize]).collect::<Package>())
        .filter(|pack| (0..N).all(|c| pack.iter().filter(|s| s[0] == c).count() <= counts[c]))
        .collect();
    // Two packages alike but for one slot are one package with that slot's roles pooled.
    loop {
        let mut alike: HashMap<Package, Vec<usize>> = HashMap::new();
        for (i, pack) in packs.iter().enumerate() {
            for at in 0..pack.len() {
                if at > 0 && pack[at] == pack[at - 1] {
                    continue;
                }
                let mut rest = pack.clone();
                rest.remove(at);
                alike.entry(rest).or_default().push(i);
            }
        }
        let Some((rest, members)) = alike.into_iter().filter(|(_, m)| m.len() > 1).max_by(|a, b| a.1.len().cmp(&b.1.len()).then_with(|| b.0.cmp(&a.0))) else { break };
        let mut pooled: Slot = Vec::new();
        for &i in &members {
            let mut own = packs[i].clone();
            for slot in &rest {
                let at = own.iter().position(|s| s == slot).expect("the shared slots");
                own.remove(at);
            }
            pooled.extend(own.pop().expect("the slot that differs"));
        }
        pooled.sort();
        pooled.dedup();
        let mut merged = rest;
        merged.push(pooled);
        merged.sort();
        let mut keep = members.iter();
        let mut next = keep.next();
        let mut at = 0;
        packs.retain(|_| {
            let gone = next == Some(&at);
            if gone {
                next = keep.next();
            }
            at += 1;
            !gone
        });
        packs.push(merged);
    }
    let total: usize = counts.iter().sum();
    let mut out: Vec<(Package, f64)> = packs.into_iter().map(|pack| {
        let mut roles: Vec<usize> = pack.iter().flatten().copied().collect();
        roles.sort();
        roles.dedup();
        let rest = total - roles.iter().map(|&c| counts[c]).sum::<usize>();
        let p = holding(&pack, &roles, counts, &mut [0; N], rest, 7, 1.0) / binomial(total, 7);
        (pack, p)
    }).collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// Ways to draw `left` more cards, `rest` of them of no role in `pack`, that fill it.
fn holding(pack: &[Slot], roles: &[usize], counts: &[usize; N], have: &mut [usize; N], rest: usize, left: usize, ways: f64) -> f64 {
    let Some((&c, more)) = roles.split_first() else {
        return if fills(pack, have) { ways * binomial(rest, left) } else { 0.0 };
    };
    let mut sum = 0.0;
    for j in 0..=left.min(counts[c]) {
        have[c] = j;
        sum += holding(pack, more, counts, have, rest, left - j, ways * binomial(counts[c], j));
    }
    have[c] = 0;
    sum
}

/// Can each slot take a different card of `have`?
fn fills(pack: &[Slot], have: &mut [usize; N]) -> bool {
    let Some((slot, more)) = pack.split_first() else { return true };
    for &c in slot {
        if have[c] > 0 {
            have[c] -= 1;
            let ok = fills(more, have);
            have[c] += 1;
            if ok {
                return true;
            }
        }
    }
    false
}

fn binomial(n: usize, k: usize) -> f64 {
    if k > n { 0.0 } else { (0..k).map(|i| (n - i) as f64 / (i + 1) as f64).product() }
}

fn each_hand(size: usize, f: &mut dyn FnMut(&[usize])) {
    fn go(from: usize, size: usize, cur: &mut Vec<usize>, f: &mut dyn FnMut(&[usize])) {
        if cur.len() == size {
            return f(cur);
        }
        for c in from..N {
            cur.push(c);
            go(c, size, cur, f);
            cur.pop();
        }
    }
    go(0, size, &mut Vec::new(), f);
}

/// Ask the planner about every hand not already decided by a smaller one; the minimal
/// hands per rule, as `hand_cores.txt` holds them.
pub fn find_cores() -> String {
    let rules: Vec<KeepRule> = RULES.iter().map(|r| KeepRule::parse(r).expect("rule")).collect();
    let catalog = libmtg_engine::build_catalog();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut t = HandTable::new();
    let mut out = String::new();
    for size in SMALLEST..=7 {
        let mut hands = Vec::new();
        each_hand(size, &mut |h| hands.push(h.to_vec()));
        let needs: Vec<Vec<Need>> = std::thread::scope(|sc| {
            let (t, rules, catalog) = (&t, &rules, &catalog);
            let workers: Vec<_> = hands
                .chunks(hands.len().div_ceil(threads))
                .map(|chunk| sc.spawn(move || {
                    let mut st = SimState::new(PlayerState::new("us"), PlayerState::new("opp"));
                    for r in ROLES {
                        st.catalog.insert(r.to_string(), catalog[r].clone());
                    }
                    let ids: Vec<Vec<_>> = ROLES.iter().map(|r| (0..8).map(|_| st.place_card(PlayerId::Us, r, Zone::Library)).collect()).collect();
                    chunk.iter().map(|hand| {
                        let mut v = [NEVER; 4];
                        if size > SMALLEST {
                            t.without_one(hand, |s| v.iter_mut().zip(s).for_each(|(a, b)| *a = (*a).min(b)));
                        }
                        let held: Vec<_> = hand.iter().enumerate().map(|(i, &c)| ids[c][hand[..i].iter().filter(|&&x| x == c).count()]).collect();
                        held.iter().for_each(|&id| st.rezone(id, Zone::Hand { known: false }));
                        for (a, rule) in v.iter_mut().zip(rules) {
                            if *a == NEVER && qualifies(&st, PlayerId::Us, *rule) {
                                *a = size as u8;
                            }
                        }
                        held.iter().for_each(|&id| st.rezone(id, Zone::Library));
                        v
                    }).collect()
                }))
                .collect();
            workers.into_iter().map(|w| w.join().expect("worker")).collect()
        });
        let mut level = vec![[NEVER; 4]; hands.len()];
        for (hand, v) in hands.iter().zip(needs.into_iter().flatten()) {
            level[t.rank(hand)] = v;
            for (r, need) in v.iter().enumerate() {
                if *need as usize == size {
                    out.push_str(&format!("{r} {}\n", hand.iter().map(|&c| (b'a' + c as u8) as char).collect::<String>()));
                }
            }
        }
        t.need[size] = level;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::goldfish::ladder::qualifies_at_size;

    fn deck(list: &[(&str, i32)]) -> Vec<(String, i32, String)> {
        list.iter().map(|(n, q)| (n.to_string(), *q, "main".to_string())).collect()
    }

    /// Two lists far apart: every fast-mana and tutor copy, and none.
    fn lists() -> [Vec<(String, i32, String)>; 2] {
        [
            deck(&[
                ("Underground Sea", 4), ("Polluted Delta", 4), ("Scalding Tarn", 4), ("Undercity Sewers", 1), ("Island", 1), ("Swamp", 1),
                ("Cavern of Souls", 1), ("Lotus Petal", 4), ("Lion's Eye Diamond", 1), ("Dark Ritual", 4), ("Cabal Ritual", 2), ("Brainstorm", 4),
                ("Ponder", 4), ("Personal Tutor", 4), ("Doomsday", 4), ("Thassa's Oracle", 1), ("Thoughtseize", 3), ("Duress", 2),
                ("Force of Will", 4), ("Misdirection", 2), ("Daze", 2), ("Street Wraith", 2), ("Edge of Autumn", 1),
            ]),
            deck(&[
                ("Underground Sea", 4), ("Polluted Delta", 4), ("Verdant Catacombs", 4), ("Undercity Sewers", 2), ("Island", 1), ("Swamp", 1),
                ("Wasteland", 1), ("Dark Ritual", 4), ("Brainstorm", 4), ("Ponder", 4), ("Flow State", 4), ("Doomsday", 4), ("Thoughtseize", 4),
                ("Force of Will", 4), ("Force of Negation", 2), ("Daze", 4), ("Murktide Regent", 4), ("Orcish Bowmasters", 4), ("Tamiyo, Inquisitive Student", 1),
            ]),
        ]
    }

    #[test]
    fn the_table_agrees_with_the_planner_on_dealt_sevens() {
        let catalog = libmtg_engine::build_catalog();
        let table = HandTable::new();
        for deck in lists() {
            let roles = roles(&catalog, &deck);
            for hand in crate::goldfish::deal_opening_hands(&deck, 400) {
                let mut st = SimState::new(PlayerState::new("us"), PlayerState::new("opp"));
                for (n, _, _) in &deck {
                    st.catalog.insert(n.clone(), catalog[n].clone());
                }
                hand.iter().for_each(|n| { st.place_card(PlayerId::Us, n, Zone::Hand { known: false }); });
                for n in crate::goldfish::oracle::library_for(&deck, &hand) {
                    st.place_card(PlayerId::Us, &n, Zone::Library);
                }
                let mut key: Vec<usize> = hand.iter().map(|n| roles[n]).collect();
                key.sort_unstable();
                for (spec, need) in RULES.iter().zip(table.get(&key)) {
                    let rule = KeepRule::parse(spec).unwrap();
                    let planner = (SMALLEST..=7).find(|&s| qualifies_at_size(&st, PlayerId::Us, rule, s));
                    assert_eq!(planner, (need != NEVER).then_some(need as usize), "{spec}: {}", hand.join(" | "));
                }
            }
        }
    }

    #[test]
    fn odds_are_a_distribution_over_sevens() {
        let catalog = libmtg_engine::build_catalog();
        let table = HandTable::new();
        for deck in lists() {
            let roles = roles(&catalog, &deck);
            let mut counts = [0; N];
            deck.iter().for_each(|(n, q, _)| counts[roles[n]] += *q as usize);
            assert_eq!(counts.iter().sum::<usize>(), 60);
            let odds = table.odds(&counts);
            for rule in 0..4 {
                let packs = packages(&counts, rule);
                assert!(packs.iter().all(|(_, p)| *p <= odds[rule][7] + 1e-12));
                assert!(packs.iter().map(|(_, p)| p).sum::<f64>() >= odds[rule][7] - 1e-12);
                // Every hand of a package is a minimal hand, and each minimal hand is in one package.
                let mut hands = 0;
                for (pack, _) in &packs {
                    let mut choice = vec![0; pack.len()];
                    loop {
                        let mut hand: Vec<usize> = pack.iter().zip(&choice).map(|(s, &i)| s[i]).collect();
                        hand.sort();
                        if (0..N).all(|c| hand.iter().filter(|&&h| h == c).count() <= counts[c]) {
                            assert_eq!(table.get(&hand)[rule] as usize, hand.len(), "{hand:?}");
                            hands += 1;
                        }
                        let Some(at) = (0..pack.len()).find(|&i| choice[i] + 1 < pack[i].len()) else { break };
                        choice[at] += 1;
                        choice[..at].fill(0);
                    }
                }
                assert!(hands >= CORES.lines().filter(|l| l.starts_with(&format!("{rule} "))).filter(|l| { let h: Vec<usize> = l[2..].bytes().map(|b| (b - b'a') as usize).collect(); (0..N).all(|c| h.iter().filter(|&&x| x == c).count() <= counts[c]) }).count());
            }
            for (soon, late) in [(0, 1), (2, 3), (2, 0), (3, 1)] {
                assert!((0..8).all(|s| odds[soon][s] <= odds[late][s] + 1e-12));
            }
            assert!(odds.iter().flatten().all(|p| (0.0..1.0).contains(p)));
        }
    }
}
