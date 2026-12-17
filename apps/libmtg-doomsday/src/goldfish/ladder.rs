//! Opening-hand mulligan ladders: for a keep rule a London mulligan can test on the
//! seven cards it sees, the chance of reaching a qualifying hand at each size 7→floor,
//! and the kept-size distribution. Deterministic rules need no play, so the ladder is a
//! deal-and-check Monte Carlo over opening sevens; the stochastic follow-up (what a kept
//! hand then does with its draws) is [`conditional_cast_rate`] over the real goldfish.
//!
//! A London mulligan to `s` cards keeps any `s`-subset of the seven, so "a qualifying
//! hand exists at size `s`" means some `s`-subset qualifies; the rules are monotone in
//! the hand (adding a card never breaks a line), so a size that fails means every
//! smaller size fails too.

use std::collections::HashMap;

use libmtg_engine::{CardDef, ObjId, PlayerId, PlayerState, SimState, Zone};
use rand::rngs::SmallRng;
use rand::seq::SliceRandom;
use rand::SeedableRng;

use super::plan::{self, Goal};
use super::recipe::{self, CardRole, HeldProtection};

/// What a kept hand must show. `det_by` is the latest turn (1-based) of the guaranteed
/// no-draw Doomsday; `two_piece` also keeps Doomsday + a ritual with no black source
/// (gambling on drawing one); `protected` demands the line hold a usable protection piece
/// (see [`recipe::deterministic_protected_cast`]); `held` is a card that qualifies by
/// being in the opening hand (Leyline of the Void begins the game in play); `cast` is a
/// card in hand that qualifies when a plan casts it by `det_by` (Dauthi Voidwalker);
/// `doomsday` false drops the Doomsday line itself (`nodd`), leaving the other hits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeepRule {
    pub det_by: u32,
    pub two_piece: bool,
    pub protected: bool,
    pub held: Option<&'static str>,
    pub cast: Option<&'static str>,
    pub doomsday: bool,
}

impl KeepRule {
    pub const fn det(det_by: u32) -> KeepRule {
        KeepRule { det_by, two_piece: false, protected: false, held: None, cast: None, doomsday: true }
    }

    /// `det1`, `det2`, `det1+2p`, `det2+prot`, `det2+2p+prot`, `det1+leyline+voidwalker`,
    /// `det1+voidwalker+nodd`.
    pub fn parse(spec: &str) -> Option<KeepRule> {
        let mut parts = spec.split('+');
        let det = parts.next()?.strip_prefix("det")?.parse().ok()?;
        let mut rule = KeepRule::det(det);
        for p in parts {
            match p {
                "2p" => rule.two_piece = true,
                "prot" => rule.protected = true,
                "leyline" => rule.held = Some("Leyline of the Void"),
                "voidwalker" => rule.cast = Some("Dauthi Voidwalker"),
                "nodd" => rule.doomsday = false,
                _ => return None,
            }
        }
        Some(rule)
    }

    pub fn label(&self) -> String {
        let mut s = format!("det{}", self.det_by);
        if self.two_piece { s.push_str("+2p"); }
        if self.protected { s.push_str("+prot"); }
        if self.held.is_some() { s.push_str("+leyline"); }
        if self.cast.is_some() { s.push_str("+voidwalker"); }
        if !self.doomsday { s.push_str("+nodd"); }
        s
    }

    /// The guaranteed Doomsday turn the rule asks about, if it asks.
    fn det_turn(&self, state: &SimState, who: PlayerId) -> Option<u32> {
        if !self.doomsday {
            return None;
        }
        if self.protected {
            recipe::deterministic_protected_cast(state, who, self.det_by).map(|(t, _)| t)
        } else {
            recipe::deterministic_cast_turn(state, who, self.det_by)
        }
    }
}

/// Which parts of a rule a hand meets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hits {
    /// Turn of the guaranteed Doomsday (protected if the rule demands it).
    pub det: Option<u32>,
    pub two_piece: bool,
    pub held: bool,
    /// Turn of the guaranteed cast of the rule's `cast` card.
    pub cast: Option<u32>,
}

impl Hits {
    pub fn any(&self) -> bool {
        self.det.is_some() || self.two_piece || self.held || self.cast.is_some()
    }
}

/// How the hand as it stands satisfies `rule`.
pub fn hits(state: &SimState, who: PlayerId, rule: KeepRule) -> Hits {
    let held = rule.held.is_some_and(|n| state.hand_of(who).any(|c| c.catalog_key == n));
    let det = rule.det_turn(state, who);
    let two_piece = rule.two_piece && two_piece(state, who);
    let cast = rule.cast.and_then(|n| plan::plan_goal(state, who, recipe::Spent::default(), rule.det_by, Goal::InHand(n)).map(|p| p.turn));
    Hits { det, two_piece, held, cast }
}

/// Doomsday and a ritual in hand, whatever else is there.
pub fn two_piece(state: &SimState, who: PlayerId) -> bool {
    let (mut dd, mut ritual) = (false, false);
    for c in state.hand_of(who) {
        match recipe::card_role(state, who, c.id) {
            CardRole::Payoff => dd = true,
            CardRole::Ritual => ritual = true,
            _ => {}
        }
    }
    dd && ritual
}

/// Does the hand as it stands satisfy `rule`?
pub fn qualifies(state: &SimState, who: PlayerId, rule: KeepRule) -> bool {
    if rule.held.is_some_and(|n| state.hand_of(who).any(|c| c.catalog_key == n)) {
        return true;
    }
    rule.det_turn(state, who).is_some()
        || (rule.two_piece && two_piece(state, who))
        || rule.cast.is_some_and(|n| plan::plan_goal(state, who, recipe::Spent::default(), rule.det_by, Goal::InHand(n)).is_some())
}

/// A scratch copy of `who`'s hand + library in which subsets of the hand can be tried:
/// cards not in the subset go to the library bottom and come back afterwards. Only the
/// deck's own card defs are copied.
struct Scratch {
    state: SimState,
    hand: Vec<ObjId>,
}

impl Scratch {
    fn from_names(catalog: &HashMap<String, CardDef>, hand: &[String], library: &[String]) -> Scratch {
        let mut state = SimState::new(PlayerState::new("us"), PlayerState::new("opp"));
        for n in hand.iter().chain(library.iter()) {
            if let Some(d) = catalog.get(n) {
                state.catalog.entry(n.clone()).or_insert_with(|| d.clone());
            }
        }
        let hand_ids: Vec<ObjId> =
            hand.iter().map(|n| state.place_card(PlayerId::Us, n, Zone::Hand { known: false })).collect();
        for n in library {
            state.place_card(PlayerId::Us, n, Zone::Library);
        }
        Scratch { state, hand: hand_ids }
    }

    fn from_state(state: &SimState, who: PlayerId) -> Scratch {
        let hand: Vec<String> = state.hand_of(who).map(|c| c.catalog_key.clone()).collect();
        let library: Vec<String> = state.library_of(who).map(|c| c.catalog_key.clone()).collect();
        Scratch::from_names(&state.catalog, &hand, &library)
    }

    /// Run `f` with exactly the hand cards at `keep` (indices into the seven) in hand.
    fn with_subset<R>(&mut self, keep: &[usize], f: impl FnOnce(&SimState) -> R) -> R {
        let out: Vec<ObjId> = (0..self.hand.len()).filter(|i| !keep.contains(i)).map(|i| self.hand[i]).collect();
        for &id in &out {
            self.state.rezone(id, Zone::Library);
        }
        let r = f(&self.state);
        for &id in &out {
            self.state.rezone(id, Zone::Hand { known: false });
        }
        r
    }
}

/// All `k`-subsets of `0..n` as index lists.
fn subsets(n: usize, k: usize) -> Vec<Vec<usize>> {
    fn go(start: usize, n: usize, k: usize, cur: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        if cur.len() == k {
            out.push(cur.clone());
            return;
        }
        for i in start..n {
            cur.push(i);
            go(i + 1, n, k, cur, out);
            cur.pop();
        }
    }
    let mut out = Vec::new();
    go(0, n, k, &mut Vec::new(), &mut out);
    out
}

/// Among the `size`-subsets of the hand that satisfy `rule`, the one to keep: a
/// guaranteed line over a two-piece gamble (earliest first), then the most looks
/// (cantrips and free cyclers — what a speculative keep digs with), then the most
/// protection. `None` if no subset qualifies.
fn best_subset(scratch: &mut Scratch, rule: KeepRule, size: usize) -> Option<Vec<usize>> {
    let n = scratch.hand.len();
    if size >= n {
        let all: Vec<usize> = (0..n).collect();
        return qualifies(&scratch.state, PlayerId::Us, rule).then_some(all);
    }
    let mut best: Option<((u32, u32, u32), Vec<usize>)> = None;
    for keep in subsets(n, size) {
        let score = scratch.with_subset(&keep, |st| {
            if !qualifies(st, PlayerId::Us, rule) {
                return None;
            }
            let det = recipe::deterministic_cast_turn(st, PlayerId::Us, rule.det_by)
                .map_or(0, |t| rule.det_by + 1 - t);
            let prot = st.hand_of(PlayerId::Us)
                .filter(|c| super::DEFAULT_PROTECTION.contains(&c.catalog_key.as_str()) || c.catalog_key == "Duress")
                .count() as u32;
            let looks = st.hand_of(PlayerId::Us)
                .filter(|c| {
                    matches!(recipe::card_role(st, PlayerId::Us, c.id), CardRole::Cantrip)
                        || st.catalog.get(&c.catalog_key).map_or(false, |d| d.has_cycling_draw())
                })
                .count() as u32;
            Some((det, looks, prot))
        });
        if let Some(sc) = score {
            if best.as_ref().map_or(true, |(b, _)| sc > *b) {
                best = Some((sc, keep));
            }
        }
    }
    best.map(|(_, k)| k)
}

/// Does some `size`-card keep of the seven in `who`'s hand satisfy `rule`?
pub fn qualifies_at_size(state: &SimState, who: PlayerId, rule: KeepRule, size: usize) -> bool {
    let mut scratch = Scratch::from_state(state, who);
    best_subset(&mut scratch, rule, size).is_some()
}

/// The cards to bottom when keeping `size` of the seven under `rule`: the complement of
/// the best qualifying subset, or (no subset qualifies) [`forced_bottom`].
pub fn bottom_for(state: &SimState, who: PlayerId, rule: KeepRule, size: usize) -> Vec<ObjId> {
    let ids: Vec<ObjId> = state.hand_of(who).map(|c| c.id).collect();
    let mut scratch = Scratch::from_state(state, who);
    if let Some(keep) = best_subset(&mut scratch, rule, size) {
        return ids.iter().enumerate().filter(|(i, _)| !keep.contains(i)).map(|(_, &id)| id).collect();
    }
    forced_bottom(state, who, rule, size)
}

/// The forced keep at `size` when nothing qualifies: bottom the cards the line needs
/// least, by role — Other first (the rule's `cast` card ranks with the engine cards),
/// then blue sources, cantrips, then anything.
pub fn forced_bottom(state: &SimState, who: PlayerId, rule: KeepRule, size: usize) -> Vec<ObjId> {
    let ids: Vec<ObjId> = state.hand_of(who).map(|c| c.id).collect();
    let rank = |id: ObjId| match recipe::card_role(state, who, id) {
        CardRole::Other if rule.cast.is_some_and(|n| state.objects.get(&id).is_some_and(|o| o.catalog_key == n)) => 4,
        CardRole::Other => 0,
        CardRole::BlueSource => 1,
        CardRole::Cantrip => 2,
        CardRole::BlackLandTapped => 3,
        _ => 4,
    };
    let mut order = ids.clone();
    order.sort_by_key(|&id| rank(id));
    order.truncate(ids.len().saturating_sub(size));
    order
}

/// Result of [`mull_ladder`]: per-size qualification rates and what the ladder implies.
#[derive(Debug, Clone)]
pub struct Ladder {
    pub rule: KeepRule,
    pub deals: u32,
    pub floor: u32,
    /// `P(some s-card keep of a fresh seven qualifies)` for s = 7, 6, …, floor.
    pub p_at: Vec<f64>,
    /// `P(stop at s)` under "mulligan until a qualifying hand, floor at `floor`", same order.
    pub stop_at: Vec<f64>,
    /// `P(reach a qualifying hand before being forced to keep the floor)`.
    pub p_reach: f64,
    /// Of the qualifying sevens: how many were guaranteed turn 1 / turn 2 / turn 3 lines,
    /// and how many kept only as a two-piece gamble.
    pub seven_det_turn: [u32; 4],
    pub seven_two_piece_only: u32,
    /// Of the protected qualifying sevens: pieces held (daze / force / strip), overlapping.
    pub seven_protection: [u32; 3],
    /// Of the qualifying sevens: how many held the rule's `held` card / cast its `cast`
    /// card (overlapping with each other and with `seven_det_turn`), and how many
    /// qualified by that alone.
    pub seven_held: u32,
    pub seven_cast: u32,
    pub seven_held_only: u32,
    pub seven_cast_only: u32,
    /// Per size (same order as `p_at`): among sevens with no qualifying keep at that
    /// size, the chance the forced keep ([`bottom_for`]) qualifies once its turn-1 draw
    /// is in hand — the extra a floor keep gets on the draw.
    pub draw_at: Vec<f64>,
}

impl Ladder {
    pub fn size_at(&self, i: usize) -> u32 {
        7 - i as u32
    }
}

/// Deal `deals` fresh sevens from `deck` and test `rule` at every London size from 7 down
/// to `floor`. The ladder probabilities assume each mulligan is a fresh shuffle (it is).
pub fn mull_ladder(
    deck: &[(String, i32, String)],
    deals: u32,
    rule: KeepRule,
    floor: u32,
    seed: u64,
) -> Ladder {
    let catalog = libmtg_engine::build_catalog();
    let mut pool: Vec<String> = Vec::new();
    for (name, qty, board) in deck {
        if board == "main" {
            for _ in 0..*qty {
                pool.push(name.clone());
            }
        }
    }
    let mut rng = SmallRng::seed_from_u64(seed);
    let sizes: Vec<usize> = (floor as usize..=7).rev().collect();
    let mut hits = vec![0u32; sizes.len()];
    let mut seven_det_turn = [0u32; 4];
    let mut seven_two_piece_only = 0u32;
    let mut seven_protection = [0u32; 3];
    let (mut seven_held, mut seven_cast, mut seven_held_only, mut seven_cast_only) = (0u32, 0u32, 0u32, 0u32);
    let mut fails = vec![0u32; sizes.len()];
    let mut draw_hits = vec![0.0f64; sizes.len()];
    let on_draw = std::env::var_os("LADDER_NODRAW").is_none();
    // `LADDER_SHOW=n` prints the first n qualifying sevens (and the first n rejected) with
    // the solver's read, for eyeballing a rule.
    let mut show: u32 = std::env::var("LADDER_SHOW").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut show_rejected = show;

    for _ in 0..deals {
        pool.shuffle(&mut rng);
        let (hand, library) = pool.split_at(7);
        let mut scratch = Scratch::from_names(&catalog, hand, library);
        let who = PlayerId::Us;
        let h = self::hits(&scratch.state, who, rule);
        // The first size with no qualifying keep; every smaller size fails too (monotone).
        let mut first_fail = sizes.len();
        if !h.any() {
            if show_rejected > 0 {
                show_rejected -= 1;
                eprintln!("  MULL  {}", describe(&scratch.state, who, rule));
            }
            first_fail = 0;
        } else {
            if show > 0 {
                show -= 1;
                eprintln!("  KEEP  {}", describe(&scratch.state, who, rule));
            }
            hits[0] += 1;
            match h.det {
                Some(t) => seven_det_turn[(t as usize).min(3)] += 1,
                None if h.held || h.cast.is_some() => {}
                None => seven_two_piece_only += 1,
            }
            seven_held += h.held as u32;
            seven_cast += h.cast.is_some() as u32;
            seven_held_only += (h.held && h.det.is_none() && h.cast.is_none() && !h.two_piece) as u32;
            seven_cast_only += (h.cast.is_some() && h.det.is_none() && !h.held && !h.two_piece) as u32;
            if rule.protected {
                if let Some((_, HeldProtection { daze, force, strip })) =
                    recipe::deterministic_protected_cast(&scratch.state, who, rule.det_by)
                {
                    seven_protection[0] += daze as u32;
                    seven_protection[1] += force as u32;
                    seven_protection[2] += strip as u32;
                }
            }
            for (i, &size) in sizes.iter().enumerate().skip(1) {
                if best_subset(&mut scratch, rule, size).is_some() {
                    hits[i] += 1;
                } else {
                    first_fail = i;
                    break;
                }
            }
        }
        if on_draw {
            for i in first_fail..sizes.len() {
                fails[i] += 1;
                draw_hits[i] += forced_keep_draw(&catalog, &scratch.state, who, rule, sizes[i], hand, library);
            }
        }
    }

    let p_at: Vec<f64> = hits.iter().map(|&h| h as f64 / deals as f64).collect();
    let mut stop_at = Vec::with_capacity(p_at.len());
    let mut alive = 1.0;
    for &p in &p_at {
        stop_at.push(alive * p);
        alive *= 1.0 - p;
    }
    Ladder {
        rule,
        deals,
        floor,
        p_at,
        stop_at,
        p_reach: 1.0 - alive,
        seven_det_turn,
        seven_two_piece_only,
        seven_protection,
        seven_held,
        seven_cast,
        seven_held_only,
        seven_cast_only,
        draw_at: fails.iter().zip(&draw_hits).map(|(&f, &d)| if f > 0 { d / f as f64 } else { 0.0 }).collect(),
    }
}

/// With no `size`-card keep of `hand` qualifying: the chance the forced keep qualifies
/// after its turn-1 draw, over the cards left in the library (the bottomed cards are
/// not drawn).
fn forced_keep_draw(
    catalog: &HashMap<String, CardDef>,
    state: &SimState,
    who: PlayerId,
    rule: KeepRule,
    size: usize,
    hand: &[String],
    library: &[String],
) -> f64 {
    let bottom = forced_bottom(state, who, rule, size);
    let ids: Vec<ObjId> = state.hand_of(who).map(|c| c.id).collect();
    let keep: Vec<String> = ids.iter().zip(hand).filter(|(id, _)| !bottom.contains(id)).map(|(_, n)| n.clone()).collect();
    let mut scratch = Scratch::from_names(catalog, &keep, library);
    let mut seen: Vec<(ObjId, usize)> = Vec::new();
    for c in scratch.state.library_of(who) {
        match seen.iter_mut().find(|(id, _)| scratch.state.objects[id].catalog_key == c.catalog_key) {
            Some(e) => e.1 += 1,
            None => seen.push((c.id, 1)),
        }
    }
    let mut p = 0.0;
    for (id, k) in seen {
        scratch.state.rezone(id, Zone::Hand { known: false });
        if qualifies(&scratch.state, who, rule) {
            p += k as f64 / library.len() as f64;
        }
        scratch.state.rezone(id, Zone::Library);
    }
    p
}

/// Over dealt sevens that pass `select` (a hand-shape filter), replay each `games_per_hand`
/// times with the cast-ASAP pilot and return `(hands, mean P(cast by cutoff))`. The
/// stochastic half of a speculative keep: e.g. Doomsday + ritual with no source, "spike a
/// land or Petal by turn 2".
pub fn conditional_cast_rate(
    deck: &[(String, i32, String)],
    select: impl Fn(&SimState) -> bool,
    hands: u32,
    games_per_hand: u32,
    cutoff: u32,
    on_play: bool,
    seed: u64,
) -> (u32, f64) {
    let catalog = libmtg_engine::build_catalog();
    let mut pool: Vec<String> = Vec::new();
    for (name, qty, board) in deck {
        if board == "main" {
            for _ in 0..*qty {
                pool.push(name.clone());
            }
        }
    }
    let mut rng = SmallRng::seed_from_u64(seed);
    let mut found = 0u32;
    let mut sum = 0.0;
    let mut dealt = 0u32;
    while found < hands && dealt < hands * 2000 {
        dealt += 1;
        pool.shuffle(&mut rng);
        let (hand, library) = pool.split_at(7);
        let scratch = Scratch::from_names(&catalog, hand, library);
        if !select(&scratch.state) {
            continue;
        }
        found += 1;
        let p = super::run_goldfish_fixed_hand(deck, hand, cutoff, games_per_hand, on_play);
        if std::env::var_os("LADDER_SHOW").is_some() {
            let hand: Vec<String> = hand.iter().map(|n| short(n)).collect();
            eprintln!("  {:5.1}%  {}", 100.0 * p, hand.join(" | "));
        }
        sum += p;
    }
    (found, if found > 0 { sum / found as f64 } else { 0.0 })
}

/// Keep shapes a London mulligan can see, best first. `DdDig` is Doomsday with two black
/// lands and a look; `RitDig` is a ritual with a black land and two looks but no
/// Doomsday. Both are monotone in the hand, like the deterministic rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum HandClass {
    Other,
    RitDig,
    DdDig,
    Det,
}

impl HandClass {
    pub const ALL: [HandClass; 4] = [HandClass::Det, HandClass::DdDig, HandClass::RitDig, HandClass::Other];

    pub fn label(self) -> &'static str {
        match self {
            HandClass::Det => "det",
            HandClass::DdDig => "DD+2 lands+look",
            HandClass::RitDig => "Ritual+land+2 looks",
            HandClass::Other => "other",
        }
    }
}

fn is_look(state: &SimState, who: PlayerId, id: ObjId, key: &str) -> bool {
    matches!(recipe::card_role(state, who, id), CardRole::Cantrip)
        || state.catalog.get(key).map_or(false, |d| d.has_cycling_draw())
}

pub fn classify(state: &SimState, who: PlayerId, det_by: u32) -> HandClass {
    if recipe::deterministic_cast_turn(state, who, det_by).is_some() {
        return HandClass::Det;
    }
    let (mut dd, mut ritual, mut black_lands, mut looks) = (false, false, 0, 0);
    for c in state.hand_of(who) {
        match recipe::card_role(state, who, c.id) {
            CardRole::Payoff => dd = true,
            CardRole::Ritual => ritual = true,
            CardRole::Fetch | CardRole::BlackLandUntapped | CardRole::BlackLandTapped => black_lands += 1,
            _ if is_look(state, who, c.id, &c.catalog_key) => looks += 1,
            _ => {}
        }
    }
    if dd && black_lands >= 2 && looks >= 1 {
        HandClass::DdDig
    } else if ritual && black_lands >= 1 && looks >= 2 {
        HandClass::RitDig
    } else {
        HandClass::Other
    }
}

/// The best `size`-subset by (class, cards with a role or a look, looks) and its class.
fn best_class_subset(scratch: &mut Scratch, det_by: u32, size: usize) -> (HandClass, Vec<usize>) {
    let n = scratch.hand.len();
    let mut best: Option<((HandClass, u32, u32), Vec<usize>)> = None;
    for keep in subsets(n, size.min(n)) {
        let score = scratch.with_subset(&keep, |st| {
            let class = classify(st, PlayerId::Us, det_by);
            let (mut useful, mut looks) = (0u32, 0u32);
            for c in st.hand_of(PlayerId::Us) {
                let look = is_look(st, PlayerId::Us, c.id, &c.catalog_key);
                looks += look as u32;
                useful += (look || recipe::card_role(st, PlayerId::Us, c.id) != CardRole::Other) as u32;
            }
            (class, useful, looks)
        });
        if best.as_ref().map_or(true, |(b, _)| score > *b) {
            best = Some((score, keep));
        }
    }
    let ((class, _, _), keep) = best.expect("a seven has at least one subset");
    (class, keep)
}

/// Per hand size: how often a fresh seven offers each keep class at that size, and how
/// often each class's chosen keep casts Doomsday by `det_by` when replayed.
#[derive(Debug, Clone)]
pub struct DigTable {
    pub det_by: u32,
    pub floor: u32,
    /// `[size index 7→floor][class]` share of fresh sevens whose best keep is that class.
    pub share: Vec<[f64; 4]>,
    /// `[size index][class]` `(hands replayed, mean P(cast by det_by))`; `Det` is not replayed.
    pub rate: Vec<[(u32, f64); 4]>,
}

impl DigTable {
    fn class_index(c: HandClass) -> usize {
        HandClass::ALL.iter().position(|&x| x == c).unwrap()
    }

    /// Backward induction over "keep the best class offered or mulligan": `V[i]` is the
    /// value of seeing a fresh seven at size `7-i`; a deterministic keep is worth 1, the
    /// floor keeps whatever it is offered.
    pub fn values(&self) -> Vec<f64> {
        let n = self.share.len();
        let mut v = vec![0.0; n];
        for i in (0..n).rev() {
            let cont = if i + 1 < n { v[i + 1] } else { 0.0 };
            let at_floor = i + 1 == n;
            v[i] = HandClass::ALL.iter().enumerate().map(|(k, &c)| {
                let keep = if c == HandClass::Det { 1.0 } else { self.rate[i][k].1 };
                self.share[i][k] * if at_floor { keep } else { keep.max(cont) }
            }).sum();
        }
        v
    }
}

/// Deal `deals` sevens; at each size 7→floor record the best keep class and replay up to
/// `hands_per_cell` chosen keeps per class `games_per_hand` times.
pub fn dig_table(
    deck: &[(String, i32, String)],
    deals: u32,
    hands_per_cell: u32,
    games_per_hand: u32,
    det_by: u32,
    floor: u32,
    on_play: bool,
    seed: u64,
) -> DigTable {
    let catalog = libmtg_engine::build_catalog();
    let mut pool: Vec<String> = Vec::new();
    for (name, qty, board) in deck {
        if board == "main" {
            for _ in 0..*qty {
                pool.push(name.clone());
            }
        }
    }
    let mut rng = SmallRng::seed_from_u64(seed);
    let sizes: Vec<usize> = (floor as usize..=7).rev().collect();
    let mut counts = vec![[0u32; 4]; sizes.len()];
    let mut queued = vec![[0u32; 4]; sizes.len()];
    let mut jobs: Vec<(usize, usize, Vec<String>)> = Vec::new();
    for _ in 0..deals {
        pool.shuffle(&mut rng);
        let (hand, library) = pool.split_at(7);
        let mut scratch = Scratch::from_names(&catalog, hand, library);
        for (i, &size) in sizes.iter().enumerate() {
            let (class, keep) = best_class_subset(&mut scratch, det_by, size);
            let k = DigTable::class_index(class);
            counts[i][k] += 1;
            if class != HandClass::Det && queued[i][k] < hands_per_cell {
                queued[i][k] += 1;
                jobs.push((i, k, keep.iter().map(|&j| hand[j].clone()).collect()));
            }
        }
    }
    let show = std::env::var_os("LADDER_SHOW").is_some();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let chunk = jobs.len().div_ceil(threads).max(1);
    let results: Vec<(usize, usize, f64)> = std::thread::scope(|sc| {
        let handles: Vec<_> = jobs
            .chunks(chunk)
            .map(|js| {
                sc.spawn(move || {
                    js.iter()
                        .map(|(i, k, kept)| {
                            let p = super::run_goldfish_fixed_hand(deck, kept, det_by, games_per_hand, on_play);
                            if show {
                                let names: Vec<String> = kept.iter().map(|n| short(n)).collect();
                                eprintln!("  {} {:<20} {:5.1}%  {}", 7 - i, HandClass::ALL[*k].label(), 100.0 * p, names.join(" | "));
                            }
                            (*i, *k, p)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().expect("replay thread")).collect()
    });
    let mut replayed = vec![[(0u32, 0.0f64); 4]; sizes.len()];
    for (i, k, p) in results {
        replayed[i][k].0 += 1;
        replayed[i][k].1 += p;
    }
    let share = counts.iter().map(|c| c.map(|n| n as f64 / deals as f64)).collect();
    let rate = replayed.iter().map(|r| r.map(|(n, s)| (n, if n > 0 { s / n as f64 } else { 0.0 }))).collect();
    DigTable { det_by, floor, share, rate }
}

/// One line: the hand, the deterministic turn, and the protection read.
fn describe(state: &SimState, who: PlayerId, rule: KeepRule) -> String {
    let hand: Vec<String> = state.hand_of(who).map(|c| short(&c.catalog_key)).collect();
    let det = recipe::deterministic_cast_turn(state, who, 3);
    let prot = recipe::deterministic_protected_cast(state, who, rule.det_by.max(3));
    let mut tags = Vec::new();
    if let Some(t) = det { tags.push(format!("det T{t}")); }
    if rule.two_piece && two_piece(state, who) { tags.push("2p".into()); }
    if let Some((t, p)) = prot {
        let mut kinds = Vec::new();
        if p.daze { kinds.push("daze"); }
        if p.force { kinds.push("force"); }
        if p.strip { kinds.push("strip"); }
        tags.push(format!("prot T{t} [{}]", kinds.join(",")));
    }
    format!("{:<70} {}", hand.join(" | "), tags.join("  "))
}

fn short(name: &str) -> String {
    match name {
        "Underground Sea" => "Sea".into(),
        "Polluted Delta" => "Delta".into(),
        "Flooded Strand" => "Strand".into(),
        "Marsh Flats" => "Flats".into(),
        "Undercity Sewers" => "Sewers".into(),
        "Dark Ritual" => "Ritual".into(),
        "Lotus Petal" => "Petal".into(),
        "Force of Will" => "FoW".into(),
        "Force of Negation" => "FoN".into(),
        "Misdirection" => "Misd".into(),
        "Thoughtseize" => "TS".into(),
        "Tamiyo, Inquisitive Student" => "Tamiyo".into(),
        "Thassa's Oracle" => "Oracle".into(),
        "Street Wraith" => "Wraith".into(),
        "Edge of Autumn" => "Edge".into(),
        "Cavern of Souls" => "Cavern".into(),
        "Lion's Eye Diamond" => "LED".into(),
        "Personal Tutor" => "PT".into(),
        "Murktide Regent" => "Murktide".into(),
        "Flow State" => "Flow".into(),
        "Cabal Ritual" => "Cabal".into(),
        _ => name.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turbo_deck() -> Vec<(String, i32, String)> {
        let list = [
            ("Brainstorm", 4), ("Cabal Ritual", 1), ("Cavern of Souls", 1), ("Consider", 1),
            ("Dark Ritual", 4), ("Daze", 2), ("Doomsday", 4), ("Edge of Autumn", 2),
            ("Flooded Strand", 3), ("Flow State", 2), ("Force of Will", 4), ("Island", 1),
            ("Jace, Wielder of Mysteries", 1), ("Lion's Eye Diamond", 1), ("Lotus Petal", 2),
            ("Marsh Flats", 1), ("Personal Tutor", 3), ("Polluted Delta", 4), ("Ponder", 4),
            ("Street Wraith", 3), ("Swamp", 1), ("Thassa's Oracle", 1), ("Theorist's Proxy", 2),
            ("Thoughtseize", 3), ("Undercity Sewers", 1), ("Underground Sea", 4),
        ];
        list.iter().map(|(n, q)| (n.to_string(), *q, "main".to_string())).collect()
    }

    fn state_with_hand(deck: &[(String, i32, String)], hand: &[&str]) -> SimState {
        let catalog = libmtg_engine::build_catalog();
        let mut pool: Vec<String> = Vec::new();
        for (n, q, _) in deck { for _ in 0..*q { pool.push(n.clone()); } }
        for h in hand {
            let i = pool.iter().position(|c| c == h).expect("card in deck");
            pool.remove(i);
        }
        let hand: Vec<String> = hand.iter().map(|s| s.to_string()).collect();
        Scratch::from_names(&catalog, &hand, &pool).state
    }

    #[test]
    fn ladder_keep_agrees_with_solver_on_full_seven() {
        let deck = turbo_deck();
        let hand = ["Cabal Ritual", "Undercity Sewers", "Dark Ritual", "Personal Tutor", "Daze", "Theorist's Proxy", "Consider"];
        let st = state_with_hand(&deck, &hand);
        let rule = KeepRule::det(2);
        let det = recipe::deterministic_cast_turn(&st, PlayerId::Us, 2);
        assert_eq!(qualifies_at_size(&st, PlayerId::Us, rule, 7), det.is_some());
        assert_eq!(det, None, "Sewers enters tapped: tutor turn 2, Doomsday drawn turn 3");
    }

    #[test]
    fn keep_classes_match_the_named_shapes() {
        let deck = turbo_deck();
        let class = |hand: &[&str]| classify(&state_with_hand(&deck, hand), PlayerId::Us, 2);
        assert_eq!(class(&["Underground Sea", "Dark Ritual", "Doomsday"]), HandClass::Det);
        assert_eq!(class(&["Underground Sea", "Polluted Delta", "Doomsday", "Ponder"]), HandClass::DdDig);
        assert_eq!(class(&["Underground Sea", "Polluted Delta", "Doomsday", "Street Wraith"]), HandClass::DdDig);
        // Island is not a black land; Petal is not a land.
        assert_eq!(class(&["Underground Sea", "Island", "Doomsday", "Ponder"]), HandClass::Other);
        assert_eq!(class(&["Underground Sea", "Lotus Petal", "Doomsday", "Ponder"]), HandClass::Other);
        assert_eq!(class(&["Underground Sea", "Polluted Delta", "Dark Ritual", "Ponder", "Brainstorm"]), HandClass::RitDig);
        assert_eq!(class(&["Underground Sea", "Polluted Delta", "Dark Ritual", "Ponder"]), HandClass::Other);
        // The class is monotone: it holds down to the four cards it names, not below.
        let st = state_with_hand(&deck, &["Underground Sea", "Polluted Delta", "Doomsday", "Ponder", "Daze", "Force of Will", "Thassa's Oracle"]);
        let mut scratch = Scratch::from_state(&st, PlayerId::Us);
        assert_eq!(best_class_subset(&mut scratch, 2, 7).0, HandClass::DdDig);
        assert_eq!(best_class_subset(&mut scratch, 2, 4).0, HandClass::DdDig);
        assert_eq!(best_class_subset(&mut scratch, 2, 3).0, HandClass::Other);
    }

    #[test]
    fn turn_one_lines_the_user_named() {
        let deck = turbo_deck();
        let us = PlayerId::Us;
        // land → Ritual → Thoughtseize → Ritual → Doomsday: five black on turn 1.
        let st = state_with_hand(&deck, &["Underground Sea", "Dark Ritual", "Thoughtseize", "Dark Ritual", "Doomsday", "Ponder", "Jace, Wielder of Mysteries"]);
        let (t, p) = recipe::deterministic_protected_cast(&st, us, 2).expect("protected");
        assert_eq!((t, p.strip), (1, true));
        // Petal → Ritual → Thoughtseize → Ritual → Doomsday.
        let st = state_with_hand(&deck, &["Lotus Petal", "Dark Ritual", "Thoughtseize", "Dark Ritual", "Doomsday", "Ponder", "Jace, Wielder of Mysteries"]);
        assert_eq!(recipe::deterministic_protected_cast(&st, us, 2).map(|(t, _)| t), Some(1));
        // land + Petal → Cabal Ritual → Doomsday.
        let st = state_with_hand(&deck, &["Swamp", "Lotus Petal", "Cabal Ritual", "Doomsday", "Ponder", "Jace, Wielder of Mysteries", "Brainstorm"]);
        assert_eq!(recipe::deterministic_cast_turn(&st, us, 2), Some(1));
        // land → Personal Tutor → cycle Street Wraith (draws it) → Petal → Ritual → Doomsday.
        let st = state_with_hand(&deck, &["Underground Sea", "Personal Tutor", "Street Wraith", "Lotus Petal", "Dark Ritual", "Jace, Wielder of Mysteries", "Thoughtseize"]);
        assert_eq!(recipe::deterministic_cast_turn(&st, us, 2), Some(1));
        // Edge of Autumn is the same free look once the Sea is in play: tapped for the
        // Tutor, then sacrificed to cycle.
        let st = state_with_hand(&deck, &["Underground Sea", "Personal Tutor", "Edge of Autumn", "Lotus Petal", "Dark Ritual", "Jace, Wielder of Mysteries", "Thoughtseize"]);
        assert_eq!(recipe::deterministic_cast_turn(&st, us, 2), Some(1));
        // Without a cycler the same hand is the ordinary turn-2 tutor line.
        let st = state_with_hand(&deck, &["Underground Sea", "Personal Tutor", "Thassa's Oracle", "Lotus Petal", "Dark Ritual", "Jace, Wielder of Mysteries", "Thoughtseize"]);
        assert_eq!(recipe::deterministic_cast_turn(&st, us, 2), Some(2));
        // With no Petal the cast waits for turn 2, so Edge must not cycle on turn 1: the
        // Sea it would eat is the turn-2 mana. The line is the plain tutor line.
        let st = state_with_hand(&deck, &["Underground Sea", "Personal Tutor", "Edge of Autumn", "Dark Ritual", "Jace, Wielder of Mysteries", "Thoughtseize", "Force of Will"]);
        assert_eq!(recipe::deterministic_cast_turn(&st, us, 2), Some(2));
        let p = super::super::plan::plan(&st, us, 2).expect("plan");
        assert!(!p.steps.iter().any(|(_, s)| matches!(s, super::super::plan::Step::Cycle { .. })), "{}", p.render(&st));
        // Sea → Tutor, Petal → Ponder (keeps Doomsday on top, draws it), Petal → Ritual → Doomsday.
        let st = state_with_hand(&deck, &["Underground Sea", "Personal Tutor", "Ponder", "Lotus Petal", "Lotus Petal", "Dark Ritual", "Jace, Wielder of Mysteries"]);
        assert_eq!(recipe::deterministic_cast_turn(&st, us, 2), Some(1));
        // One Petal only: the Ponder's mana is the Ritual's seed — turn 2.
        let st = state_with_hand(&deck, &["Underground Sea", "Personal Tutor", "Ponder", "Lotus Petal", "Thoughtseize", "Dark Ritual", "Jace, Wielder of Mysteries"]);
        assert_eq!(recipe::deterministic_cast_turn(&st, us, 2), Some(2));
    }

    /// The tutor's pip source and the tapland cannot share the turn-1 land drop.
    #[test]
    fn tutor_pip_drop_is_not_the_taplands_early_slot() {
        let deck = turbo_deck();
        let hand = ["Undercity Sewers", "Polluted Delta", "Thassa's Oracle", "Daze", "Brainstorm", "Lotus Petal", "Personal Tutor"];
        let st = state_with_hand(&deck, &hand);
        assert_eq!(recipe::deterministic_cast_turn(&st, PlayerId::Us, 2), None);
        // With a second untapped land the Sewers has its own early slot: T1 Sewers + Petal→PT,
        // T2 Delta→Sea + Sewers + … no — Petal is spent; T1 Delta→Sea→PT, T2 Sea + Swamp + Petal.
        let hand = ["Swamp", "Polluted Delta", "Thassa's Oracle", "Daze", "Brainstorm", "Lotus Petal", "Personal Tutor"];
        let st = state_with_hand(&deck, &hand);
        assert_eq!(recipe::deterministic_cast_turn(&st, PlayerId::Us, 2), Some(2));
    }
}

// ── Serum Powder ─────────────────────────────────────────────────────────────

const SERUM_POWDER: &str = "Serum Powder";
const THASSAS_ORACLE: &str = "Thassa's Oracle";

/// The mulligan process with Serum Powder. After k mulligans the seven is drawn and k
/// cards go to the bottom first; a held Powder may then exile the remaining 7 − k and
/// draw that many from the unseen library (the exiled cards stay out; the bottomed ones
/// return on a later mulligan). The bottomed cards are the ones most worth keeping in
/// the deck (an Oracle, Doomsday, a ritual, …), and powdering the last Oracle is never
/// done. At a seven that does not qualify, powdering and mulliganing are compared by
/// their continuation values, each estimated on `lookahead` sampled hands of its
/// library with no further powders assumed.
pub struct PowderLadder {
    pub rule: KeepRule,
    pub deals: u32,
    pub floor: u32,
    pub lookahead: u32,
    /// P(reach a qualifying hand) starting fresh at 7 − k cards, index = size.
    pub p_reach_from: [f64; 8],
    /// Starting at seven: P(stop at s) for s = 7, 6, …, floor.
    pub stop_at: Vec<f64>,
    pub powders_per_deal: f64,
    /// Powder held in a non-qualifying seven but not used: the mulligan read better,
    /// or it would have exiled the last Oracle.
    pub powder_declined: u32,
    pub powder_blocked_oracle: u32,
}

/// How much a card is worth keeping in the library when choosing what to bottom
/// before a powder (higher first).
fn keep_in_deck_priority(name: &str) -> u8 {
    match name {
        THASSAS_ORACLE => 9,
        "Doomsday" => 8,
        "Dark Ritual" | "Cabal Ritual" => 7,
        "Lotus Petal" => 6,
        "Personal Tutor" => 5,
        "Underground Sea" => 4,
        "Polluted Delta" | "Flooded Strand" | "Marsh Flats" | "Misty Rainforest" | "Scalding Tarn" | "Verdant Catacombs" | "Bloodstained Mire" => 3,
        "Lion's Eye Diamond" | "Swamp" => 2,
        _ => 0,
    }
}

/// P(reach a qualifying hand) with `first_direct` cards in hand right now (a powdered
/// hand: no subset choice) over `library`, then mulligans from `first_direct − 1` down
/// to `floor`; rates estimated on `samples` hands.
fn ladder_estimate(catalog: &HashMap<String, CardDef>, library: &mut Vec<String>, first_direct: Option<usize>, start: usize, floor: usize, rule: KeepRule, samples: u32, rng: &mut SmallRng) -> f64 {
    let mut alive = 1.0;
    if let Some(n) = first_direct {
        let mut hits = 0u32;
        for _ in 0..samples {
            library.shuffle(rng);
            let (hand, rest) = library.split_at(n);
            let scratch = Scratch::from_names(catalog, hand, rest);
            if qualifies(&scratch.state, PlayerId::Us, rule) {
                hits += 1;
            }
        }
        alive *= 1.0 - hits as f64 / samples as f64;
    }
    let sizes: Vec<usize> = (floor..=start).rev().collect();
    let mut hits = vec![0u32; sizes.len()];
    for _ in 0..samples {
        library.shuffle(rng);
        let (hand, rest) = library.split_at(7);
        let mut scratch = Scratch::from_names(catalog, hand, rest);
        for (i, &size) in sizes.iter().enumerate() {
            if best_subset(&mut scratch, rule, size).is_some() {
                hits[i] += 1;
            } else {
                break;
            }
        }
    }
    for h in hits {
        alive *= 1.0 - h as f64 / samples as f64;
    }
    1.0 - alive
}

pub fn powder_ladder(deck: &[(String, i32, String)], deals: u32, rule: KeepRule, floor: u32, seed: u64, lookahead: u32) -> PowderLadder {
    let catalog = libmtg_engine::build_catalog();
    let mut pool: Vec<String> = Vec::new();
    for (name, qty, board) in deck {
        if board == "main" {
            for _ in 0..*qty {
                pool.push(name.clone());
            }
        }
    }
    let floor_u = floor as usize;
    let starts: Vec<usize> = (floor_u..=7).rev().collect();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let per_thread = (deals as usize).div_ceil(threads);
    // Per start size: (successes, stop-at counts by size, powders, declined, blocked).
    let results: Vec<(usize, u32, Vec<u32>, u32, u32, u32)> = std::thread::scope(|sc| {
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                let pool = pool.clone();
                let catalog = &catalog;
                let starts = &starts;
                sc.spawn(move || {
                    let mut rng = SmallRng::seed_from_u64(seed ^ (t as u64 * 0x9E37_79B9_7F4A_7C15));
                    let mut out = Vec::new();
                    // `POWDER_SHOW=n`: trace the first n sequences from seven (thread 0);
                    // `POWDER_OFF=1`: never powder (the same process without the card).
                    let mut show: u32 = if t == 0 { std::env::var("POWDER_SHOW").ok().and_then(|v| v.parse().ok()).unwrap_or(0) } else { 0 };
                    let powder_off = std::env::var_os("POWDER_OFF").is_some();
                    let short = |h: &[String]| h.iter().map(|c| short(c)).collect::<Vec<_>>().join(" ");
                    for &start in starts.iter() {
                        let mut successes = 0u32;
                        let mut stop = vec![0u32; 8];
                        let (mut powders, mut declined, mut blocked) = (0u32, 0u32, 0u32);
                        for _ in 0..per_thread {
                            let tracing = show > 0 && start == 7;
                            if tracing {
                                show -= 1;
                                eprintln!("── sequence ──");
                            }
                            let mut library = pool.clone();
                            let mut size = start;
                            // A powdered hand is in hand as drawn (out of `library` until it is
                            // mulliganed back); a mulligan deals a fresh seven from `library`.
                            let mut direct: Option<Vec<String>> = None;
                            loop {
                                let from_powder = direct.is_some();
                                let (hand, rest): (Vec<String>, Vec<String>) = match direct.take() {
                                    Some(h) => (h, library.clone()),
                                    None => {
                                        library.shuffle(&mut rng);
                                        (library[..7].to_vec(), library[7..].to_vec())
                                    }
                                };
                                let mut scratch = Scratch::from_names(catalog, &hand, &rest);
                                let keep = if hand.len() == 7 { best_subset(&mut scratch, rule, size) } else { qualifies(&scratch.state, PlayerId::Us, rule).then(|| (0..hand.len()).collect()) };
                                if tracing {
                                    let kept: Vec<String> = keep.as_ref().map_or(Vec::new(), |k| k.iter().map(|&i| hand[i].clone()).collect());
                                    eprintln!("  {}{} [{}]{}", if from_powder { "powdered " } else { "" }, size, short(&hand),
                                        if keep.is_some() { format!(" → KEEP {} [{}]", size, short(&kept)) } else if size == floor_u { " → forced keep, no line".to_string() } else { String::new() });
                                }
                                if keep.is_some() {
                                    successes += 1;
                                    stop[size] += 1;
                                    break;
                                }
                                if size == floor_u {
                                    break;
                                }
                                if !powder_off && hand.iter().any(|c| c == SERUM_POWDER) {
                                    // Bottom the 7 − size cards most worth keeping (never the Powder).
                                    let mut keep_order: Vec<&String> = hand.iter().filter(|c| c.as_str() != SERUM_POWDER).collect();
                                    keep_order.sort_by_key(|c| std::cmp::Reverse(keep_in_deck_priority(c)));
                                    let to_bottom = hand.len() - size;
                                    let bottomed: Vec<String> = keep_order.iter().take(to_bottom).map(|c| (*c).clone()).collect();
                                    let mut powdered: Vec<String> = hand.clone();
                                    for b in &bottomed {
                                        let i = powdered.iter().position(|c| c == b).unwrap();
                                        powdered.remove(i);
                                    }
                                    let oracles_left = rest.iter().filter(|c| c.as_str() == THASSAS_ORACLE).count() + bottomed.iter().filter(|c| c.as_str() == THASSAS_ORACLE).count();
                                    if oracles_left >= 1 {
                                        // Powder: `size` cards from the unseen library now; later mulligans from
                                        // the library minus the powdered cards (bottomed ones return).
                                        let mut after = rest.clone();
                                        let p_powder = ladder_estimate(catalog, &mut after, Some(size), size - 1, floor_u, rule, lookahead, &mut rng);
                                        let mut whole = library.clone();
                                        let p_mull = ladder_estimate(catalog, &mut whole, None, size - 1, floor_u, rule, lookahead, &mut rng);
                                        if tracing {
                                            eprintln!("    powder? bottom [{}] exile [{}]: P(powder) {:.1}% vs P(mull) {:.1}% → {}", short(&bottomed), short(&powdered), 100.0 * p_powder, 100.0 * p_mull, if p_powder > p_mull { "POWDER" } else { "mulligan" });
                                        }
                                        if p_powder > p_mull {
                                            powders += 1;
                                            let mut unseen = rest.clone();
                                            unseen.shuffle(&mut rng);
                                            let new_hand: Vec<String> = unseen[..size].to_vec();
                                            // The powdered cards are gone; the bottomed ones are back in the
                                            // library; the new hand is in hand.
                                            library = unseen[size..].to_vec();
                                            library.extend(bottomed.iter().cloned());
                                            direct = Some(new_hand);
                                            continue;
                                        }
                                        declined += 1;
                                    } else {
                                        if tracing {
                                            eprintln!("    powder? no — it would exile the last Oracle");
                                        }
                                        blocked += 1;
                                    }
                                }
                                if tracing {
                                    eprintln!("    mulligan → {}", size - 1);
                                }
                                if from_powder {
                                    library.extend(hand.iter().cloned());
                                }
                                size -= 1;
                            }
                        }
                        out.push((start, successes, stop, powders, declined, blocked));
                    }
                    out
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().expect("powder thread")).collect()
    });
    let total = (per_thread * threads) as f64;
    let mut p_reach_from = [0.0f64; 8];
    let mut stop_from_seven = vec![0u32; 8];
    let (mut powders, mut declined, mut blocked) = (0u32, 0u32, 0u32);
    for (start, successes, stop, p, d, b) in results {
        p_reach_from[start] += successes as f64 / total;
        if start == 7 {
            for s in 0..8 {
                stop_from_seven[s] += stop[s];
            }
            powders += p;
            declined += d;
            blocked += b;
        }
    }
    PowderLadder {
        rule,
        deals: (per_thread * threads) as u32,
        floor,
        lookahead,
        p_reach_from,
        stop_at: starts.iter().map(|&s| stop_from_seven[s] as f64 / total).collect(),
        powders_per_deal: powders as f64 / total,
        powder_declined: declined,
        powder_blocked_oracle: blocked,
    }
}
