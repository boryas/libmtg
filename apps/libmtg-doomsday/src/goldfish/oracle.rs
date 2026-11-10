//! Exact P(cast Doomsday on turn 1) for an opening hand: every look the hand can take
//! (draw step, free cyclers, cantrips, a payoff tutor) is expanded over the multiset of
//! cards it can see, weighted by the multivariate hypergeometric over the library, and
//! the deterministic solver decides each leaf. Mana spent to dig is charged by taking the
//! source out of the solver's view: a land tapped for a cantrip is gone for the turn, a
//! Petal sacrificed is gone, mana left floating is carried in [`recipe::Spent`].
//!
//! The value is a max over the hand's choices (which look first, what to put back, which
//! source pays), so it is the principled player's probability, not the pilot's.

use std::collections::HashMap;

use libmtg_engine::{CardDef, Color, DigShape, ObjId, PlayerId, PlayerState, SimState, Zone};

use super::plan;
use super::recipe::{self, CardRole, Spent};

/// Enumeration class of a card (index into [`Oracle::names`]); see [`Oracle::classify`].
type Class = u8;
const BLANK: Class = 0;
/// A look's merged group of classes that cannot matter from the position (see
/// [`Oracle::relevant_here`]). Never a real class.
const LOCAL: Class = u8::MAX;
/// Key separator; class ids stay below it.
const SEP: u8 = 0xFE;
const DOOMSDAY: &str = "Doomsday";

/// What the recursion asks of a card, read once per class from its definition.
#[derive(Default, Clone)]
struct Facts {
    is_land: bool,
    has_mana: bool,
    cycling_draw: bool,
    free_cycle: bool,
    sac_cycle: bool,
    dig: Option<DigShape>,
    cantrip: bool,
    /// Stages a card on top of the library (a land or a spell).
    top_tutor: bool,
    tutor: bool,
    zero_cost: bool,
    is_fetch: bool,
    black_ritual: bool,
    makes_blue: bool,
    makes_black: bool,
    mana_cost: String,
}

impl Facts {
    fn of(def: &CardDef) -> Facts {
        let is_land = def.is_land();
        Facts {
            is_land,
            has_mana: !def.mana_abilities().is_empty(),
            cycling_draw: def.has_cycling_draw(),
            free_cycle: def.has_free_cycling_draw(),
            sac_cycle: def.cycling_sacrifice_filter().is_some(),
            dig: def.dig_shape(),
            cantrip: def.dig_shape().is_some() && (def.is_instant() || def.is_sorcery()),
            top_tutor: def.library_top_tutor().is_some(),
            tutor: !is_land && def.library_top_tutor().is_some(),
            zero_cost: !is_land && def.mana_cost().trim() == "0",
            is_fetch: recipe::is_fetch(def),
            black_ritual: recipe::is_black_ritual(def),
            makes_blue: recipe::produces_color(def, Color::Blue),
            makes_black: recipe::produces_color(def, Color::Black),
            mana_cost: def.mana_cost().to_string(),
        }
    }

    /// Leaves cards of its choosing on top of the library.
    fn arranges_top(&self) -> bool {
        self.tutor || matches!(self.dig, Some(DigShape::LookMayShuffleDraw { .. }) | Some(DigShape::ScryDraw { n: 2.. }) | Some(DigShape::SurveilDraw { n: 2.. }))
    }

    /// Takes a card from the library this turn.
    fn look(&self) -> bool {
        self.cycling_draw || self.dig.is_some() || self.tutor
    }
}

/// Turn-1 oracle state over one hand. `top` is the known library top (nearest first);
/// `tapped_lands` are lands played and tapped this turn (sacrificable to a cycler).
pub struct Oracle {
    state: SimState,
    who: PlayerId,
    /// Class names by id; `names[BLANK]` is empty.
    names: Vec<String>,
    facts: Vec<Facts>,
    class_of: HashMap<ObjId, Class>,
    /// Mirror of the hand zone in `state`, kept by the zone moves below.
    hand: Vec<ObjId>,
    /// Unknown library objects by class — the card's name when a line can consume it or
    /// it is a look, else `BLANK` — excluding `top`. A blank can never change a leaf.
    lib: Vec<Vec<ObjId>>,
    top: Vec<ObjId>,
    tapped_lands: Vec<ObjId>,
    tutor_in_deck: bool,
    /// The opening hand's looks; under `ORACLE_NODRAWN` the only ones ever cast.
    original_looks: Vec<ObjId>,
    nodrawn: bool,
    /// Position cache: hand classes, spent, top classes, tapped lands, library counts → value.
    memo: HashMap<Vec<u8>, f64>,
    /// Solver cache: hand classes + spent → casts this turn. The solver reads the library
    /// only to ground fetches, which the opening library does throughout turn 1.
    det_memo: HashMap<Vec<u8>, bool>,
    /// Relevance cache: position key + (acquire, puts_back) → relevant classes.
    rel_memo: HashMap<Vec<u8>, Vec<Class>>,
    pub det_checks: u64,
    /// Profile counters (printed under `ORACLE_SHOW`).
    prof: Prof,
}

#[derive(Default, Debug)]
struct Prof {
    value_calls: u64,
    memo_hits: u64,
    windows_calls: u64,
    windows_entries: u64,
    draws: u64,
    key_ns: u128,
    det_ns: u128,
    windows_ns: u128,
    rezone_ns: u128,
}

impl Oracle {
    /// `hand` and `library` as card names; the catalog is trimmed to the deck.
    pub fn new(catalog: &HashMap<String, CardDef>, hand: &[String], library: &[String]) -> Oracle {
        let mut state = SimState::new(PlayerState::new("us"), PlayerState::new("opp"));
        for n in hand.iter().chain(library.iter()) {
            if let Some(d) = catalog.get(n) {
                state.catalog.entry(n.clone()).or_insert_with(|| d.clone());
            }
        }
        let who = PlayerId::Us;
        let mut hand_ids = Vec::new();
        for n in hand {
            hand_ids.push(state.place_card(who, n, Zone::Hand { known: false }));
        }
        let mut ids = Vec::new();
        for n in library {
            ids.push(state.place_card(who, n, Zone::Library));
        }
        let mut o = Oracle {
            state,
            who,
            names: vec![String::new()],
            facts: vec![Facts::default()],
            class_of: HashMap::new(),
            hand: hand_ids.clone(),
            lib: vec![Vec::new()],
            top: Vec::new(),
            tapped_lands: Vec::new(),
            tutor_in_deck: false,
            original_looks: Vec::new(),
            nodrawn: std::env::var_os("ORACLE_NODRAWN").is_some(),
            memo: HashMap::new(),
            det_memo: HashMap::new(),
            rel_memo: HashMap::new(),
            det_checks: 0,
            prof: Prof::default(),
        };
        for &id in hand_ids.iter().chain(ids.iter()) {
            let c = o.classify(id);
            o.class_of.insert(id, c);
        }
        for id in ids {
            let class = o.class(id);
            o.lib[class as usize].push(id);
        }
        o.tutor_in_deck = o.facts.iter().any(|f| f.tutor);
        o.original_looks = hand_ids.iter().copied().filter(|&id| o.facts(id).look()).collect();
        if std::env::var_os("ORACLE_SHOW").is_some() {
            let mut blanks: Vec<&str> = o.lib[BLANK as usize].iter().map(|&id| o.name(id)).collect();
            blanks.sort_unstable();
            blanks.dedup();
            let mut classes: Vec<&str> = o.names[1..].iter().map(String::as_str).collect();
            classes.sort_unstable();
            eprintln!("blank: {}\nclasses: {}", blanks.join(", "), classes.join(", "));
        }
        o
    }

    /// The enumeration class of a card: its name if a turn-1 line can consume it or it
    /// is itself a look; otherwise [`BLANK`]. A fetch's class depends on the library
    /// holding a target, which the opening library does throughout turn 1.
    fn classify(&mut self, id: ObjId) -> Class {
        let Some(def) = self.def(id) else { return BLANK };
        let facts = Facts::of(def);
        // Any mana ability counts: the solver spends off-colour mana on generic pips.
        let relevant = recipe::card_role(&self.state, self.who, id) != CardRole::Other || facts.has_mana || facts.cycling_draw || facts.dig.is_some() || facts.top_tutor;
        if !relevant {
            return BLANK;
        }
        let name = self.name(id).to_string();
        if let Some(i) = self.names.iter().position(|n| *n == name) {
            return i as Class;
        }
        assert!(self.names.len() < SEP as usize, "too many classes");
        self.names.push(name);
        self.facts.push(facts);
        self.lib.push(Vec::new());
        (self.names.len() - 1) as Class
    }

    fn class(&self, id: ObjId) -> Class {
        self.class_of.get(&id).copied().unwrap_or(BLANK)
    }

    fn facts(&self, id: ObjId) -> &Facts {
        &self.facts[self.class(id) as usize]
    }

    fn class_facts(&self, c: Class) -> &Facts {
        &self.facts[c as usize]
    }

    /// P(cast Doomsday on turn 1), on the play (no draw) or on the draw (one draw first).
    pub fn p_turn_one(&mut self, on_play: bool) -> f64 {
        if on_play {
            self.value(Spent::default())
        } else {
            self.expect_draw(Spent::default())
        }
    }

    /// [`Oracle::p_turn_one`] after bottoming the hand cards not in `keep` (a London
    /// mulligan): they stay in the library for the solver's fetches but are never drawn.
    pub fn p_turn_one_keeping(&mut self, keep: &[String], on_play: bool) -> f64 {
        let mut keep: Vec<String> = keep.to_vec();
        let mut bottom = Vec::new();
        for id in self.hand.clone() {
            match keep.iter().position(|k| k == self.name(id)) {
                Some(i) => {
                    keep.remove(i);
                }
                None => bottom.push(id),
            }
        }
        assert!(keep.is_empty(), "keep is not a sub-multiset of the hand");
        for &id in &bottom {
            self.hand.retain(|&h| h != id);
            self.state.rezone(id, Zone::Library);
        }
        let v = self.p_turn_one(on_play);
        for &id in bottom.iter().rev() {
            self.to_hand(id);
        }
        v
    }

    /// The best `n`-card keep from the hand: the max of [`Oracle::p_turn_one_keeping`]
    /// over keeps holding as many non-blank cards as fit, blanks filling the rest, one
    /// keep per class multiset. A blank over a non-blank is only ever worth keeping as
    /// Brainstorm put-back fodder, which this does not try.
    pub fn best_keep(&mut self, n: usize, on_play: bool) -> f64 {
        // A guaranteed seven is guaranteed at every size that holds the plan's cards.
        if let Some(p) = plan::plan(&self.state, self.who, 1) {
            if p.hand_cards(&self.state, self.who).len() <= n {
                return 1.0;
            }
        }
        let relevant: Vec<ObjId> = self.hand.iter().copied().filter(|&id| self.class(id) != BLANK).collect();
        let blanks: Vec<ObjId> = self.hand.iter().copied().filter(|&id| self.class(id) == BLANK).collect();
        let k = n.min(relevant.len());
        let fill = (n - k).min(blanks.len());
        let mut tried: Vec<Vec<Class>> = Vec::new();
        let mut best = 0.0f64;
        for pick in subsets(relevant.len(), k) {
            let mut classes: Vec<Class> = pick.iter().map(|&i| self.class(relevant[i])).collect();
            classes.sort_unstable();
            if tried.contains(&classes) {
                continue;
            }
            tried.push(classes);
            let mut keep: Vec<String> = pick.iter().map(|&i| self.name(relevant[i]).to_string()).collect();
            keep.extend(blanks[..fill].iter().map(|&id| self.name(id).to_string()));
            best = best.max(self.p_turn_one_keeping(&keep, on_play));
            if best >= 1.0 {
                break;
            }
        }
        best
    }

    fn lib_size(&self) -> usize {
        self.lib.iter().map(Vec::len).sum()
    }

    fn def(&self, id: ObjId) -> Option<&CardDef> {
        self.state.objects.get(&id).and_then(|o| self.state.catalog.get(&o.catalog_key))
    }

    fn name(&self, id: ObjId) -> &str {
        self.state.objects.get(&id).map_or("", |o| o.catalog_key.as_str())
    }

    fn hand_key(&self, spent: Spent) -> Vec<u8> {
        let mut k: Vec<u8> = Vec::with_capacity(48);
        k.extend(self.hand.iter().map(|&id| self.class(id)));
        k.sort_unstable();
        k.extend([SEP, spent.floating_black as u8, spent.floating_other as u8, spent.land_drop_used as u8]);
        k
    }

    fn key(&self, spent: Spent) -> Vec<u8> {
        let mut k = self.hand_key(spent);
        k.push(SEP);
        k.extend(self.top.iter().map(|&id| self.class(id)));
        k.push(SEP);
        k.push(self.tapped_lands.len() as u8);
        k.extend(self.lib.iter().map(|v| v.len() as u8));
        k
    }

    fn casts_now(&mut self, spent: Spent) -> bool {
        let k = self.hand_key(spent);
        if let Some(&v) = self.det_memo.get(&k) {
            return v;
        }
        self.det_checks += 1;
        let t = std::time::Instant::now();
        let v = recipe::deterministic_cast_turn_spent(&self.state, self.who, spent, 1) == Some(1);
        self.prof.det_ns += t.elapsed().as_nanos();
        self.det_memo.insert(k, v);
        v
    }

    // ── Zone moves (all reversible) ─────────────────────────────────────────────

    fn to_hand(&mut self, id: ObjId) {
        let t = std::time::Instant::now();
        self.state.rezone(id, Zone::Hand { known: false });
        self.hand.push(id);
        self.prof.rezone_ns += t.elapsed().as_nanos();
    }

    fn leave_hand(&mut self, id: ObjId, zone: Zone) {
        let t = std::time::Instant::now();
        self.state.rezone(id, zone);
        if let Some(i) = self.hand.iter().rposition(|&h| h == id) {
            self.hand.swap_remove(i);
        }
        self.prof.rezone_ns += t.elapsed().as_nanos();
    }

    fn to_graveyard(&mut self, id: ObjId) {
        self.leave_hand(id, Zone::Graveyard);
    }

    /// Back to the library zone without entering `lib` or `top` (the caller tracks it).
    fn to_library(&mut self, id: ObjId) {
        self.leave_hand(id, Zone::Library);
    }

    fn pop_class(&mut self, c: Class) -> ObjId {
        self.lib[c as usize].pop().expect("library has the card")
    }

    fn push_class(&mut self, id: ObjId) {
        let c = self.class(id);
        self.lib[c as usize].push(id);
    }

    /// Take one unknown library card of class `c` into hand.
    fn draw_class(&mut self, c: Class) -> ObjId {
        let id = self.pop_class(c);
        self.to_hand(id);
        id
    }

    fn undraw(&mut self, id: ObjId) {
        self.to_library(id);
        self.push_class(id);
    }

    // ── The recursion ───────────────────────────────────────────────────────────

    /// Value of the current position with the hand's choices still open.
    fn value(&mut self, spent: Spent) -> f64 {
        self.prof.value_calls += 1;
        let t = std::time::Instant::now();
        let key = self.key(spent);
        self.prof.key_ns += t.elapsed().as_nanos();
        if let Some(&v) = self.memo.get(&key) {
            self.prof.memo_hits += 1;
            return v;
        }
        if self.casts_now(spent) {
            self.memo.insert(key, 1.0);
            return 1.0;
        }
        // A costless, choiceless draw from an unknown top is never worse taken first
        // unless a look in hand could arrange that top for it (Ponder leaves chosen cards
        // there, a tutor stages the payoff; a tutor drawn later does the same, hence the
        // whole-deck check). Brainstorm's put-back is replicable by the free draw's extra
        // card, so it does not count.
        if self.top.is_empty() && !self.tutor_in_deck && !self.hand.iter().any(|&id| self.facts(id).arranges_top()) {
            if let Some(id) = self.hand.iter().copied().find(|&id| self.facts(id).free_cycle && !self.facts(id).sac_cycle && (!self.nodrawn || self.original_looks.contains(&id))) {
                self.to_graveyard(id);
                let v = self.expect_draw(spent);
                self.to_hand(id);
                self.memo.insert(key, v);
                return v;
            }
        }
        let mut best = 0.0f64;
        let mut seen: Vec<Class> = Vec::new();
        for id in self.hand.clone() {
            let c = self.class(id);
            if c == BLANK || seen.contains(&c) || (self.nodrawn && !self.original_looks.contains(&id)) {
                continue;
            }
            seen.push(c);
            let f = self.class_facts(c).clone();
            if f.free_cycle {
                if f.sac_cycle {
                    best = best.max(self.edge_value(id, spent));
                } else {
                    self.to_graveyard(id);
                    best = best.max(self.expect_draw(spent));
                    self.to_hand(id);
                }
            } else if f.tutor {
                best = best.max(self.tutor_value(id, &f, spent));
            } else if let Some(shape) = f.dig {
                if f.cantrip {
                    best = best.max(self.cantrip_value(id, &f, shape, spent));
                }
            }
            if best >= 1.0 {
                break;
            }
        }
        self.memo.insert(key, best);
        best
    }

    /// Non-empty unknown-library classes other than `BLANK`.
    fn lib_classes(&self) -> Vec<Class> {
        (1..self.lib.len()).filter(|&i| !self.lib[i].is_empty()).map(|i| i as Class).collect()
    }

    /// The classes that can change the outcome from this position, for a look that
    /// acquires `acquire` cards and leaves `puts_back` of them on top: members of a
    /// completion (one or two cards the solver needs), looks that would still see an
    /// unknown card afterwards, and the mana a look would need. Every other class is
    /// interchangeable here and enumerated as one group.
    fn relevant_here(&mut self, spent: Spent, acquire: usize, puts_back: bool) -> Vec<Class> {
        let classes = self.lib_classes();
        // Cards still acquirable this turn: this look plus the looks left in hand (each
        // taken as one card; a cantrip's extra sight is bounded the same way).
        let looks_in_hand = self.hand.iter().filter(|&&id| self.facts(id).look()).count();
        let acquire = acquire + looks_in_hand;
        let mut rel: Vec<Class> = Vec::new();
        // Completions of one card.
        for &c in &classes {
            let id = self.draw_class(c);
            let hit = self.casts_now(spent);
            self.undraw(id);
            if hit {
                rel.push(c);
            }
        }
        // Completions of two cards: the second may come from this look or a later one,
        // so pairs are always tested. Three-card completions (Petal, Petal, Doomsday)
        // only when this look acquires three, over the mana and payoff classes.
        let rest: Vec<Class> = classes.iter().copied().filter(|c| !rel.contains(c)).collect();
        let mut hits: Vec<Class> = Vec::new();
        for (i, &a) in rest.iter().enumerate() {
            for &b in &rest[i..] {
                if a == b && self.lib[a as usize].len() < 2 {
                    continue;
                }
                let x = self.draw_class(a);
                let y = self.draw_class(b);
                let hit = self.casts_now(spent);
                self.undraw(y);
                self.undraw(x);
                if hit {
                    hits.push(a);
                    hits.push(b);
                }
            }
        }
        if acquire >= 3 {
            let mana: Vec<Class> = rest.iter().copied().filter(|&c| {
                let f = self.class_facts(c);
                f.has_mana || f.black_ritual || f.top_tutor || self.names[c as usize] == DOOMSDAY
            }).collect();
            for (i, &a) in mana.iter().enumerate() {
                for (j, &b) in mana[i..].iter().enumerate() {
                    for &c in &mana[i + j..] {
                        let need = |k: Class| [a, b, c].iter().filter(|&&x| x == k).count();
                        if [a, b, c].iter().any(|&k| self.lib[k as usize].len() < need(k)) {
                            continue;
                        }
                        let x = self.draw_class(a);
                        let y = self.draw_class(b);
                        let z = self.draw_class(c);
                        let hit = self.casts_now(spent);
                        self.undraw(z);
                        self.undraw(y);
                        self.undraw(x);
                        if hit {
                            hits.extend([a, b, c]);
                        }
                    }
                }
            }
        }
        for c in hits {
            if !rel.contains(&c) {
                rel.push(c);
            }
        }
        // Looks and what they need.
        let shuffle_possible = !spent.land_drop_used
            && (self.hand.iter().any(|&id| self.facts(id).is_fetch) || classes.iter().any(|&c| self.class_facts(c).is_fetch));
        let top_clear_after = !puts_back && self.top.len() <= acquire;
        let one_card_look_useful = shuffle_possible || top_clear_after;
        let free_mana_in_lib = classes.iter().any(|&k| {
            let f = self.class_facts(k);
            f.zero_cost && f.has_mana
        });
        let land_in_hand = self.hand.iter().any(|&h| self.facts(h).is_land);
        let land_in_lib = classes.iter().any(|&k| self.class_facts(k).is_land);
        let mut cantrip_present = false;
        for &c in &classes {
            if rel.contains(&c) {
                continue;
            }
            let f = self.class_facts(c).clone();
            if f.cantrip || f.tutor {
                // Payable now, or payable by a land/Petal that could arrive with it.
                let payable = !self.payments(&f.mana_cost, spent).is_empty() || !spent.land_drop_used || free_mana_in_lib;
                if payable && (f.cantrip || one_card_look_useful) {
                    rel.push(c);
                    cantrip_present = true;
                }
            } else if f.free_cycle && one_card_look_useful {
                let sac_ok = !f.sac_cycle || !self.tapped_lands.is_empty() || (!spent.land_drop_used && (land_in_hand || land_in_lib));
                if sac_ok {
                    rel.push(c);
                }
            }
        }
        // Mana a drawn or held look would need: lands (with the drop) and free mana artifacts.
        let look_in_hand = self.hand.iter().any(|&id| {
            let f = self.facts(id);
            f.dig.is_some() || f.tutor
        });
        if cantrip_present || look_in_hand {
            for &c in &classes {
                if rel.contains(&c) {
                    continue;
                }
                let f = self.class_facts(c);
                let land_ok = f.is_land && !spent.land_drop_used && f.has_mana;
                let petal = f.zero_cost && f.has_mana;
                if land_ok || petal {
                    rel.push(c);
                }
            }
        }
        rel.sort_unstable();
        rel
    }

    /// Enumeration groups for a look: each relevant class by itself, every other
    /// non-empty class merged under [`LOCAL`].
    fn groups(&mut self, spent: Spent, acquire: usize, puts_back: bool) -> Vec<(Class, usize)> {
        // `ORACLE_NOPRUNE` enumerates every class: the ground truth the pruning is checked against.
        let noprune = std::env::var("ORACLE_NOPRUNE").map(|v| v == "1" || (v == "draw" && acquire == 1) || (v == "win" && acquire > 1)).unwrap_or(false);
        let rel = if noprune {
            (0..self.lib.len()).map(|i| i as Class).collect()
        } else {
            let mut k = self.key(spent);
            k.extend([SEP, acquire as u8, puts_back as u8]);
            match self.rel_memo.get(&k) {
                Some(r) => r.clone(),
                None => {
                    let r = self.relevant_here(spent, acquire, puts_back);
                    self.rel_memo.insert(k, r.clone());
                    r
                }
            }
        };
        let mut out: Vec<(Class, usize)> = Vec::new();
        let mut local = 0usize;
        for (i, v) in self.lib.iter().enumerate() {
            if v.is_empty() {
                continue;
            }
            if rel.contains(&(i as Class)) {
                out.push((i as Class, v.len()));
            } else {
                local += v.len();
            }
        }
        if local > 0 {
            out.push((LOCAL, local));
        }
        out
    }

    /// Pop one unknown library card of group `g` ([`LOCAL`]: any class not in `rel`).
    fn pop_group(&mut self, g: Class, rel: &[(Class, usize)]) -> ObjId {
        if g != LOCAL {
            return self.pop_class(g);
        }
        let class = (0..self.lib.len())
            .filter(|&i| !self.lib[i].is_empty() && !rel.iter().any(|&(r, _)| r as usize == i))
            .max_by_key(|&i| self.lib[i].len())
            .expect("a merged class remains");
        self.lib[class].pop().unwrap()
    }

    /// Draw one card: the known top first, else each library class by its share.
    fn expect_draw(&mut self, spent: Spent) -> f64 {
        if let Some(id) = self.top.first().copied() {
            self.top.remove(0);
            self.to_hand(id);
            let v = self.value(spent);
            self.to_library(id);
            self.top.insert(0, id);
            return v;
        }
        let total = self.lib_size() as f64;
        if total == 0.0 {
            return 0.0;
        }
        let groups = self.groups(spent, 1, false);
        if std::env::var_os("ORACLE_CHECK").is_some() {
            // Debug: an excluded class whose draw has value is a pruning error.
            let excluded: Vec<Class> = (0..self.lib.len()).map(|i| i as Class).filter(|&c| !self.lib[c as usize].is_empty() && !groups.iter().any(|&(g, _)| g == c)).collect();
            for c in excluded {
                let id = self.draw_class(c);
                let v = self.value(spent);
                self.undraw(id);
                if v > 0.0 {
                    let hand: Vec<String> = self.hand.iter().map(|&i| self.name(i).to_string()).collect();
                    let top: Vec<String> = self.top.iter().map(|&i| self.name(i).to_string()).collect();
                    eprintln!("PRUNE-ERR class {:?} v={v:.4} hand=[{}] top=[{}] spent={spent:?} tapped={}", self.names[c as usize], hand.join(","), top.join(","), self.tapped_lands.len());
                }
            }
        }
        let mut acc = 0.0;
        self.prof.draws += 1;
        for &(g, count) in &groups {
            let id = self.pop_group(g, &groups);
            self.to_hand(id);
            let v = self.value(spent);
            self.undraw(id);
            acc += count as f64 / total * v;
        }
        acc
    }

    /// Every multiset of `k` cards from the unknown library with its probability.
    fn windows(&mut self, k: usize, groups: &[(Class, usize)]) -> Vec<(Vec<Class>, f64)> {
        let t = std::time::Instant::now();
        let w = self.windows_inner(k, groups);
        self.prof.windows_calls += 1;
        self.prof.windows_entries += w.len() as u64;
        self.prof.windows_ns += t.elapsed().as_nanos();
        w
    }

    fn windows_inner(&self, k: usize, names: &[(Class, usize)]) -> Vec<(Vec<Class>, f64)> {
        let total = self.lib_size();
        if total < k {
            return Vec::new();
        }
        let denom = binom(total, k);
        let mut out = Vec::new();
        let mut cur: Vec<(usize, usize)> = Vec::new(); // (group index, count)
        fn go(names: &[(Class, usize)], start: usize, left: usize, cur: &mut Vec<(usize, usize)>, denom: f64, out: &mut Vec<(Vec<Class>, f64)>) {
            if left == 0 {
                let mut w = Vec::new();
                let mut ways = 1.0;
                for &(i, c) in cur.iter() {
                    ways *= binom(names[i].1, c);
                    for _ in 0..c {
                        w.push(names[i].0);
                    }
                }
                out.push((w, ways / denom));
                return;
            }
            for i in start..names.len() {
                let max = names[i].1.min(left);
                for c in 1..=max {
                    cur.push((i, c));
                    go(names, i + 1, left - c, cur, denom, out);
                    cur.pop();
                }
            }
        }
        go(names, 0, k, &mut cur, denom, &mut out);
        out
    }

    /// Cycle a land-sacrificing cycler: sacrifice a land already tapped this turn, or
    /// play a land from hand, tap it (its mana floats) and sacrifice it.
    fn edge_value(&mut self, edge: ObjId, spent: Spent) -> f64 {
        let mut best = 0.0f64;
        if let Some(&land) = self.tapped_lands.last() {
            self.tapped_lands.pop();
            self.to_graveyard(edge);
            best = best.max(self.expect_draw(spent));
            self.to_hand(edge);
            self.tapped_lands.push(land);
        }
        if !spent.land_drop_used {
            let mut seen: Vec<Class> = Vec::new();
            for id in self.hand.clone() {
                let c = self.class(id);
                if !self.class_facts(c).is_land || seen.contains(&c) {
                    continue;
                }
                seen.push(c);
                for color in self.land_colors(id) {
                    let mut sp = spent;
                    sp.land_drop_used = true;
                    if color == Color::Black { sp.floating_black += 1 } else { sp.floating_other += 1 }
                    self.to_graveyard(id);
                    self.to_graveyard(edge);
                    best = best.max(self.expect_draw(sp));
                    self.to_hand(edge);
                    self.to_hand(id);
                    if best >= 1.0 {
                        return best;
                    }
                }
            }
        }
        best
    }

    /// Colours a land in hand can make this turn (a fetch: what it can find untapped).
    fn land_colors(&self, id: ObjId) -> Vec<Color> {
        let Some(def) = self.def(id) else { return Vec::new() };
        let mut out = Vec::new();
        for color in [Color::Black, Color::Blue] {
            let makes = if recipe::is_fetch(def) {
                recipe::fetch_reaches_color(&self.state, self.who, def, color)
            } else {
                recipe::produces_color(def, color) && !def.enters_tapped()
            };
            if makes {
                out.push(color);
            }
        }
        out
    }

    /// Ways to pay `{U}` (or `{1}{U}`) now: each yields the state change and the spent
    /// record after paying. The payer's land/Petal leaves the solver's view.
    fn payments(&mut self, cost: &str, spent: Spent) -> Vec<(Vec<ObjId>, Spent, Option<ObjId>)> {
        // (cards moved to graveyard, spent after, land tapped for the cantrip if any)
        let generic = cost.chars().filter(|c| c.is_ascii_digit()).map(|c| c.to_digit(10).unwrap()).sum::<u32>();
        let blue = cost.chars().filter(|&c| c == 'U').count() as u32;
        if blue != 1 || generic > 1 {
            return Vec::new();
        }
        let mut blue_sources: Vec<(Option<ObjId>, Spent, bool)> = Vec::new(); // (card used, spent after, land drop)
        if spent.floating_other >= 1 {
            let mut sp = spent;
            sp.floating_other -= 1;
            blue_sources.push((None, sp, false));
        }
        let mut seen: Vec<Class> = Vec::new();
        for id in self.hand.clone() {
            let c = self.class(id);
            if c == BLANK || seen.contains(&c) {
                continue;
            }
            let f = self.class_facts(c);
            if f.is_land {
                if spent.land_drop_used || !self.land_colors(id).contains(&Color::Blue) {
                    continue;
                }
                seen.push(c);
                let mut sp = spent;
                sp.land_drop_used = true;
                blue_sources.push((Some(id), sp, true));
            } else if f.zero_cost && f.makes_blue {
                seen.push(c);
                blue_sources.push((Some(id), spent, false));
            }
        }
        let mut out = Vec::new();
        for (used, sp, is_land) in blue_sources {
            if generic == 0 {
                out.push((used.into_iter().collect(), sp, if is_land { used } else { None }));
                continue;
            }
            // One generic more: floating mana of either colour, or a second source.
            if sp.floating_black >= 1 {
                let mut s2 = sp;
                s2.floating_black -= 1;
                out.push((used.into_iter().collect(), s2, if is_land { used } else { None }));
            }
            if sp.floating_other >= 1 {
                let mut s2 = sp;
                s2.floating_other -= 1;
                out.push((used.into_iter().collect(), s2, if is_land { used } else { None }));
            }
            for id in self.hand.clone() {
                if Some(id) == used {
                    continue;
                }
                let f = self.facts(id).clone();
                if f.is_land {
                    if sp.land_drop_used || self.land_colors(id).is_empty() {
                        continue;
                    }
                    let mut s2 = sp;
                    s2.land_drop_used = true;
                    let mut moved: Vec<ObjId> = used.into_iter().collect();
                    moved.push(id);
                    out.push((moved, s2, if is_land { used } else { Some(id) }));
                } else if f.zero_cost && (f.makes_blue || f.makes_black) {
                    let mut moved: Vec<ObjId> = used.into_iter().collect();
                    moved.push(id);
                    out.push((moved, sp, if is_land { used } else { None }));
                }
            }
        }
        out
    }

    /// Cast a cantrip with each way of paying for it, then resolve its shape.
    fn cantrip_value(&mut self, card: ObjId, f: &Facts, shape: DigShape, spent: Spent) -> f64 {
        let mut best = 0.0f64;
        for (moved, sp, tapped_land) in self.payments(&f.mana_cost, spent) {
            for &m in &moved {
                self.to_graveyard(m);
            }
            if let Some(l) = tapped_land {
                self.tapped_lands.push(l);
            }
            self.to_graveyard(card);
            best = best.max(self.resolve(shape, sp));
            self.to_hand(card);
            if tapped_land.is_some() {
                self.tapped_lands.pop();
            }
            for &m in moved.iter().rev() {
                self.to_hand(m);
            }
            if best >= 1.0 {
                break;
            }
        }
        best
    }

    /// Cast a library-top tutor: it stages the payoff on top; a later look draws it.
    fn tutor_value(&mut self, card: ObjId, f: &Facts, spent: Spent) -> f64 {
        let Some(dd_class) = self.names.iter().position(|n| n == DOOMSDAY) else { return 0.0 };
        let Some(dd) = self.lib[dd_class].pop() else { return 0.0 };
        let mut best = 0.0f64;
        for (moved, sp, tapped_land) in self.payments(&f.mana_cost, spent) {
            for &m in &moved {
                self.to_graveyard(m);
            }
            if let Some(l) = tapped_land {
                self.tapped_lands.push(l);
            }
            self.to_graveyard(card);
            let saved_top = std::mem::replace(&mut self.top, vec![dd]);
            best = best.max(self.value(sp));
            self.top = saved_top;
            self.to_hand(card);
            if tapped_land.is_some() {
                self.tapped_lands.pop();
            }
            for &m in moved.iter().rev() {
                self.to_hand(m);
            }
            if best >= 1.0 {
                break;
            }
        }
        self.lib[dd_class].push(dd);
        best
    }

    /// The cards the next `k` looks see: known top first, then a random window.
    fn with_seen<R>(&mut self, k: usize, spent: Spent, puts_back: bool, f: &mut dyn FnMut(&mut Oracle, &[ObjId]) -> R, combine: &mut dyn FnMut(f64, R)) {
        let from_top: Vec<ObjId> = self.top.iter().take(k).copied().collect();
        let rest = k - from_top.len();
        let saved_top: Vec<ObjId> = self.top.drain(..from_top.len()).collect();
        if rest == 0 {
            let r = f(self, &from_top);
            combine(1.0, r);
        } else {
            let groups = self.groups(spent, k, puts_back);
            for (window, p) in self.windows(rest, &groups) {
                let mut ids = from_top.clone();
                for &g in &window {
                    let id = self.pop_group(g, &groups);
                    ids.push(id);
                }
                let r = f(self, &ids);
                for &id in ids[from_top.len()..].iter().rev() {
                    self.push_class(id);
                }
                combine(p, r);
            }
        }
        self.top.splice(0..0, saved_top);
    }

    /// Resolve a cantrip of `shape` with `spent` already charged.
    fn resolve(&mut self, shape: DigShape, spent: Spent) -> f64 {
        let mut acc = 0.0;
        match shape {
            DigShape::DrawPutBack { draw, put_back } => {
                self.with_seen(draw as usize, spent, true, &mut |o: &mut Oracle, seen: &[ObjId]| {
                    for &id in seen {
                        o.to_hand(id);
                    }
                    let v = o.put_back_best(put_back as usize, spent);
                    for &id in seen {
                        o.to_library(id);
                    }
                    v
                }, &mut |p, v| acc += p * v);
            }
            DigShape::LookMayShuffleDraw { look } => {
                self.with_seen(look as usize, spent, true, &mut |o: &mut Oracle, seen: &[ObjId]| {
                    // Keep: draw one, the others stay on top in the better order.
                    let mut best = 0.0f64;
                    for i in 0..seen.len() {
                        let others: Vec<ObjId> = seen.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, &id)| id).collect();
                        let orders: Vec<Vec<ObjId>> = if others.len() == 2 && o.class(others[0]) != o.class(others[1]) { vec![others.clone(), vec![others[1], others[0]]] } else { vec![others] };
                        for order in orders {
                            o.to_hand(seen[i]);
                            let saved = std::mem::replace(&mut o.top, order);
                            best = best.max(o.value(spent));
                            o.top = saved;
                            o.to_library(seen[i]);
                        }
                    }
                    // Shuffle: the seen cards go back into the unknown library.
                    for &id in seen {
                        o.push_class(id);
                    }
                    let saved = std::mem::take(&mut o.top);
                    best = best.max(o.expect_draw(spent));
                    o.top = saved;
                    for &id in seen {
                        let c = o.class(id) as usize;
                        let v = &mut o.lib[c];
                        let pos = v.iter().rposition(|&x| x == id).unwrap();
                        v.remove(pos);
                    }
                    best
                }, &mut |p, v| acc += p * v);
            }
            // Surveil bins, scry bottoms: the same thing within the turn.
            DigShape::SurveilDraw { n } | DigShape::ScryDraw { n } => {
                self.with_seen(n as usize, spent, false, &mut |o: &mut Oracle, seen: &[ObjId]| {
                    let mut best = 0.0f64;
                    // Keep one on top and draw it (the rest stay beneath or are binned).
                    for i in 0..seen.len() {
                        o.to_hand(seen[i]);
                        let others: Vec<ObjId> = seen.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, &id)| id).collect();
                        let saved = std::mem::replace(&mut o.top, others);
                        best = best.max(o.value(spent));
                        o.top = saved;
                        o.to_library(seen[i]);
                    }
                    // Bin them all and draw blind.
                    let saved = std::mem::take(&mut o.top);
                    best = best.max(o.expect_draw(spent));
                    o.top = saved;
                    best
                }, &mut |p, v| acc += p * v);
            }
            DigShape::DigTake { n, take } => {
                self.with_seen(n as usize, spent, false, &mut |o: &mut Oracle, seen: &[ObjId]| {
                    let mut best = 0.0f64;
                    for keep in subsets(seen.len(), (take as usize).min(seen.len())) {
                        for &i in &keep {
                            o.to_hand(seen[i]);
                        }
                        best = best.max(o.value(spent));
                        for &i in &keep {
                            o.to_library(seen[i]);
                        }
                    }
                    best
                }, &mut |p, v| acc += p * v);
            }
        }
        acc
    }

    /// Brainstorm's put-back: cards with no role and no look are dominated, so they go
    /// back first; the remaining choices are enumerated.
    fn put_back_best(&mut self, k: usize, spent: Spent) -> f64 {
        let hand = self.hand.clone();
        let junk: Vec<ObjId> = hand.iter().copied().filter(|&id| self.class(id) == BLANK).collect();
        let mut best = 0.0f64;
        if junk.len() >= k {
            let back: Vec<ObjId> = junk[..k].to_vec();
            return self.with_put_back(&back, spent);
        }
        let rest: Vec<ObjId> = hand.iter().copied().filter(|id| !junk.contains(id)).collect();
        let need = k - junk.len();
        let mut tried: Vec<Vec<Class>> = Vec::new();
        for pick in subsets(rest.len(), need.min(rest.len())) {
            let mut classes: Vec<Class> = pick.iter().map(|&i| self.class(rest[i])).collect();
            classes.sort_unstable();
            if tried.contains(&classes) {
                continue;
            }
            tried.push(classes);
            let mut back = junk.clone();
            back.extend(pick.iter().map(|&i| rest[i]));
            best = best.max(self.with_put_back(&back, spent));
            if best >= 1.0 {
                break;
            }
        }
        best
    }

    fn with_put_back(&mut self, back: &[ObjId], spent: Spent) -> f64 {
        for &id in back {
            self.to_library(id);
        }
        let saved = std::mem::replace(&mut self.top, back.to_vec());
        let v = self.value(spent);
        self.top = saved;
        for &id in back {
            self.to_hand(id);
        }
        v
    }
}

fn binom(n: usize, k: usize) -> f64 {
    if k > n {
        return 0.0;
    }
    let k = k.min(n - k);
    let mut r = 1.0;
    for i in 0..k {
        r = r * (n - i) as f64 / (i + 1) as f64;
    }
    r
}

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

/// The library an opening `hand` leaves: the deck's main board minus the hand.
pub fn library_for(deck: &[(String, i32, String)], hand: &[String]) -> Vec<String> {
    let mut pool: Vec<String> = Vec::new();
    for (name, qty, board) in deck {
        if board == "main" {
            for _ in 0..*qty {
                pool.push(name.clone());
            }
        }
    }
    for h in hand {
        if let Some(i) = pool.iter().position(|c| c == h) {
            pool.remove(i);
        }
    }
    pool
}

/// P(turn-1 Doomsday) of `hand` from `deck` (the library is the deck minus the hand).
pub fn p_turn_one(deck: &[(String, i32, String)], hand: &[String], on_play: bool) -> f64 {
    p_turn_one_counted(deck, hand, on_play).0
}

/// [`p_turn_one`] with the number of deterministic checks it took.
pub fn p_turn_one_counted(deck: &[(String, i32, String)], hand: &[String], on_play: bool) -> (f64, u64) {
    let catalog = libmtg_engine::build_catalog();
    let pool = library_for(deck, hand);
    let mut o = Oracle::new(&catalog, hand, &pool);
    let t = std::time::Instant::now();
    let p = o.p_turn_one(on_play);
    if std::env::var_os("ORACLE_SHOW").is_some() {
        let total = t.elapsed().as_nanos();
        let ms = |n: u128| n as f64 / 1e6;
        eprintln!(
            "total {:.0}ms | value calls {} (memo hits {}) | key {:.0}ms | det {} checks {:.0}ms | windows {} calls, {} entries, {:.0}ms | rezone {:.0}ms | draws {} | memo {} entries",
            ms(total), o.prof.value_calls, o.prof.memo_hits, ms(o.prof.key_ns), o.det_checks, ms(o.prof.det_ns),
            o.prof.windows_calls, o.prof.windows_entries, ms(o.prof.windows_ns), ms(o.prof.rezone_ns), o.prof.draws, o.memo.len()
        );
    }
    (p, o.det_checks)
}
