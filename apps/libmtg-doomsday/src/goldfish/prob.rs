//! P(cast Doomsday by a turn) for an opening hand. The hand's own looks (cantrips,
//! free cyclers, a top tutor), its land drops, fetch shuffles and the turn boundary are
//! the choices; each look and draw step is expanded over the classes that can still
//! complete a plan, weighted by the hypergeometric over the library, and the planner
//! decides every leaf. A look drawn during the game is never cast: the value is a max
//! over the opening hand's sequencing, so it is the principled player's probability for
//! that vocabulary and a lower bound on the full game.

use std::collections::HashMap;

use libmtg_engine::{CardDef, Color, DigShape, ObjId, PlayerId, PlayerState, SimState, Zone};

use super::plan;
use super::recipe::{self, CardRole, Spent};

pub mod dig;

type Class = u8;
const BLANK: Class = 0;
const LOCAL: Class = u8::MAX;
/// Under [`Prob::outcomes`], the looks among the cards [`LOCAL`] would merge: a line never
/// casts a look it draws, and where it ends holding one is told apart.
const LOCAL_LOOK: Class = 0xFD;
const SEP: u8 = 0xFE;
const DOOMSDAY: &str = "Doomsday";

#[derive(Default, Clone)]
struct Facts {
    is_land: bool,
    black: bool,
    blue: bool,
    any_mana: bool,
    enters_tapped: bool,
    etb_surveil: u32,
    fetch: bool,
    free_cycle: bool,
    sac_cycle: bool,
    dig: Option<DigShape>,
    cantrip: bool,
    tutor: bool,
    petal: bool,
    mana_cost: String,
}

impl Facts {
    fn of(state: &SimState, who: PlayerId, def: &CardDef) -> Facts {
        let is_land = def.is_land();
        let fetch = is_land && recipe::is_fetch(def);
        Facts {
            is_land,
            black: if fetch { recipe::fetch_reaches_color(state, who, def, Color::Black) } else { recipe::produces_color(def, Color::Black) },
            blue: if fetch { recipe::fetch_reaches_color(state, who, def, Color::Blue) } else { recipe::produces_color(def, Color::Blue) },
            any_mana: !def.mana_abilities().is_empty() || fetch,
            enters_tapped: def.enters_tapped(),
            etb_surveil: def.etb_surveil().unwrap_or(0),
            fetch,
            free_cycle: def.has_free_cycling_draw(),
            sac_cycle: def.cycling_sacrifice_filter().is_some(),
            dig: def.dig_shape(),
            cantrip: def.dig_shape().is_some() && (def.is_instant() || def.is_sorcery()),
            tutor: !is_land && def.library_top_tutor().is_some(),
            petal: !is_land && def.mana_cost().trim() == "0" && recipe::produces_color(def, Color::Black) && recipe::produces_color(def, Color::Blue),
            mana_cost: def.mana_cost().to_string(),
        }
    }

    fn look(&self) -> bool {
        self.free_cycle || self.cantrip || self.tutor
    }

    fn arranges_top(&self) -> bool {
        self.tutor || matches!(self.dig, Some(DigShape::LookMayShuffleDraw { .. }) | Some(DigShape::ScryDraw { n: 2.. }) | Some(DigShape::SurveilDraw { n: 2.. }))
    }

    fn makes(&self, c: Color) -> bool {
        match c {
            Color::Black => self.black,
            Color::Blue => self.blue,
            _ => false,
        }
    }
}

/// The evaluation state over one hand. Lands in play, their tapped flags and the
/// turn live in `state`; mana floating and the land drop in `spent`; the known top in
/// `top`; the unknown library by class in `lib`.
pub struct Prob {
    state: SimState,
    who: PlayerId,
    cutoff: u32,
    names: Vec<String>,
    facts: Vec<Facts>,
    class_of: HashMap<ObjId, Class>,
    /// The opening hand's looks: the only ones ever cast.
    looks: Vec<ObjId>,
    hand: Vec<ObjId>,
    lib: Vec<Vec<ObjId>>,
    top: Vec<ObjId>,
    /// Library cards no draw or look reaches before a shuffle.
    bottom: Vec<ObjId>,
    turn: u32,
    spent: Spent,
    /// Looks cast this turn (under `PROB_DEVELOP_EARLY` a plain land drop precedes them).
    looked: u32,
    /// Caches keyed by a 64-bit hash of the position (see [`Prob::key`]); a collision
    /// is a value error at odds of ~2⁻⁶⁴ per pair.
    memo: HashMap<u64, f64>,
    det_memo: HashMap<u64, bool>,
    rel_memo: HashMap<u64, Vec<Class>>,
    pub det_checks: u64,
    pub nodes: u64,
    pub rel_calls: u64,
    pub rel_plans: u64,
    pub det_ns: u128,
    pub key_ns: u128,
    /// Positions expanded past this count are valued 0 (`PROB_BUDGET`, 0 = none).
    budget: u64,
    pub over_budget: bool,
    /// What a leaf must satisfy.
    hit: dig::Hit,
    /// Whether Doomsday is castable at all, by the position less its defence-only cards:
    /// the cheap half of [`dig::Hit::Protected`].
    cast_memo: HashMap<u64, bool>,
    /// Classes that are no part of casting Doomsday.
    defence_only: Vec<Class>,
    /// Library cards [`dig::Hit::Find`] looks for.
    wanted: std::collections::HashSet<ObjId>,
    /// Hand cards never put back: what [`dig::Hit::Holding`] holds.
    reserved: Vec<ObjId>,
    /// A discard spell has been cast by the line.
    stripped: bool,
    /// The moves to make, in order, and the next one's index; without a line every
    /// choice is maximized over.
    line: Option<Vec<dig::Step>>,
    at: usize,
    /// Set while a line is being explained (see [`dig::Tally`]).
    tally: Option<dig::Tally>,
    /// The probability of the path from the position being tallied to here.
    weight: f64,
    opening: Vec<ObjId>,
    /// Cards are told apart by every standard of [`Prob::meets`], not the hit alone, so
    /// that where a line ends can be judged by each.
    outcomes: bool,
    /// Set while [`Prob::completing_by_turn`] walks ahead: the classes, `acquire` and
    /// result so far.
    framing: Option<(Vec<Class>, usize, Vec<Class>)>,
    /// While explaining: the step (as in `dig::Stage`) after which each drawn card in
    /// hand was first seen there, and the cards drawn as one of a merged group.
    came: HashMap<ObjId, (u32, Option<usize>)>,
    /// The drawn look, cast on the way, that put each card in hand.
    found: HashMap<ObjId, ObjId>,
    /// Per [`Prob::cast_drawn`] look, [`Prob::here`] when it was cast.
    cast_here: Vec<(u32, Option<usize>)>,
    /// Whether `came` is kept: it multiplies the positions of an explanation.
    pub(crate) dated: bool,
    merged: Vec<ObjId>,
    /// No class is merged with another at a draw: the check on [`Prob::relevant_here`].
    pub(crate) exhaustive: bool,
    standard_memo: HashMap<(u64, u8), bool>,
    /// Only a card that completes the hand alone is told apart from a blank, so the value
    /// is a lower bound: completions of two cards or more count as misses.
    pub(crate) singles_only: bool,
    /// How many looks drawn along a line may be cast (see [`Prob::follow`]).
    pub(crate) drawn_cap: usize,
    /// A drawn cycler that sacrifices a land may be cast as a look.
    pub(crate) land_looks: bool,
    /// The drawn looks cast so far, with the turn of each.
    cast_drawn: Vec<(ObjId, u32)>,
    /// Cards drawn as one of a merged group, with the card each really is. While out of
    /// the library such a card is [`dig::INERT`] to the planner and of class [`BLANK`], so
    /// that merging a card that could have mattered loses its hits and never adds any.
    blanked: HashMap<ObjId, String>,
}

impl Prob {
    pub fn new(catalog: &HashMap<String, CardDef>, hand: &[String], library: &[String], cutoff: u32) -> Prob {
        Prob::for_hit(catalog, hand, library, &[], cutoff, dig::Hit::Cast, false)
    }

    /// `library` is the part in random order; `bottom` lies under it.
    fn for_hit(catalog: &HashMap<String, CardDef>, hand: &[String], library: &[String], bottom: &[String], cutoff: u32, hit: dig::Hit, outcomes: bool) -> Prob {
        let mut state = SimState::new(PlayerState::new("us"), PlayerState::new("opp"));
        let inert = [dig::INERT.to_string()];
        for n in hand.iter().chain(library).chain(bottom).chain(&inert) {
            if let Some(d) = catalog.get(n) {
                state.catalog.entry(n.clone()).or_insert_with(|| d.clone());
            }
        }
        let who = PlayerId::Us;
        let hand_ids: Vec<ObjId> = hand.iter().map(|n| state.place_card(who, n, Zone::Hand { known: false })).collect();
        let lib_ids: Vec<ObjId> = library.iter().map(|n| state.place_card(who, n, Zone::Library)).collect();
        let bottom_ids: Vec<ObjId> = bottom.iter().map(|n| state.place_card(who, n, Zone::Library)).collect();
        state.current_turn = 1;
        let mut p = Prob {
            state,
            who,
            cutoff,
            names: vec![String::new()],
            facts: vec![Facts::default()],
            class_of: HashMap::new(),
            looks: Vec::new(),
            hand: hand_ids.clone(),
            lib: vec![Vec::new()],
            top: Vec::new(),
            bottom: bottom_ids.clone(),
            turn: 1,
            spent: Spent::default(),
            looked: 0,
            memo: HashMap::new(),
            det_memo: HashMap::new(),
            rel_memo: HashMap::new(),
            det_checks: 0,
            nodes: 0,
            rel_calls: 0,
            rel_plans: 0,
            det_ns: 0,
            key_ns: 0,
            budget: std::env::var("PROB_BUDGET").ok().and_then(|v| v.parse().ok()).unwrap_or(0),
            over_budget: false,
            wanted: match &hit {
                dig::Hit::Find(names) => lib_ids.iter().zip(library).filter(|(_, n)| names.contains(n)).map(|(&id, _)| id).collect(),
                _ => Default::default(),
            },
            reserved: match &hit {
                dig::Hit::Holding(names) => names.iter().filter_map(|n| hand.iter().position(|h| h == n)).map(|i| hand_ids[i]).collect(),
                _ => Vec::new(),
            },
            hit,
            cast_memo: HashMap::new(),
            defence_only: Vec::new(),
            stripped: false,
            line: None,
            at: 0,
            tally: None,
            weight: 1.0,
            opening: hand_ids.clone(),
            outcomes,
            framing: None,
            came: HashMap::new(),
            found: HashMap::new(),
            cast_here: Vec::new(),
            dated: false,
            merged: Vec::new(),
            exhaustive: false,
            standard_memo: HashMap::new(),
            singles_only: false,
            drawn_cap: 0,
            land_looks: true,
            cast_drawn: Vec::new(),
            blanked: HashMap::new(),
        };
        for &id in hand_ids.iter().chain(&lib_ids).chain(&bottom_ids) {
            let c = p.classify(id);
            p.class_of.insert(id, c);
        }
        for id in lib_ids {
            let c = p.class(id);
            p.lib[c as usize].push(id);
        }
        p.looks = hand_ids.iter().copied().filter(|&id| p.facts(id).look()).collect();
        p
    }

    fn def(&self, id: ObjId) -> Option<&CardDef> {
        self.state.objects.get(&id).and_then(|o| self.state.catalog.get(&o.catalog_key))
    }

    fn name(&self, id: ObjId) -> &str {
        self.state.objects.get(&id).map_or("", |o| o.catalog_key.as_str())
    }

    /// Class: lands by what they make (every fetch reaching the same colours is one
    /// class), other cards by name when a plan can consume them or they are a look.
    fn classify(&mut self, id: ObjId) -> Class {
        let Some(def) = self.def(id) else { return BLANK };
        let f = Facts::of(&self.state, self.who, def);
        let relevant = recipe::card_role(&self.state, self.who, id) != CardRole::Other || f.any_mana || f.look() || f.petal;
        let defends = if self.hit == dig::Hit::Protected || self.outcomes { recipe::defence_class(self.name(id), def) } else { None };
        let wanted = self.wanted.contains(&id);
        if !relevant && defends.is_none() && !wanted {
            return BLANK;
        }
        let key = if wanted {
            format!("wanted:{}", self.name(id))
        } else if let (Some(d), false) = (defends, relevant) {
            d.to_string()
        } else if f.is_land {
            format!("land:{}{}{}{}", u8::from(f.black), u8::from(f.blue), u8::from(f.enters_tapped), u8::from(f.fetch))
        } else {
            self.name(id).to_string()
        };
        if let Some(i) = self.names.iter().position(|n| *n == key) {
            return i as Class;
        }
        assert!(self.names.len() < LOCAL_LOOK as usize);
        if !relevant && !wanted {
            self.defence_only.push(self.names.len() as Class);
        }
        self.names.push(key);
        self.facts.push(f);
        self.lib.push(Vec::new());
        (self.names.len() - 1) as Class
    }

    fn class(&self, id: ObjId) -> Class {
        if self.blanked.contains_key(&id) {
            return BLANK;
        }
        self.class_of.get(&id).copied().unwrap_or(BLANK)
    }

    /// The card's own name, also while it is [`Prob::blanked`].
    pub(super) fn printed(&self, id: ObjId) -> &str {
        self.blanked.get(&id).map_or_else(|| self.name(id), String::as_str)
    }

    pub(super) fn is_blanked(&self, id: ObjId) -> bool {
        self.blanked.contains_key(&id)
    }

    fn blank(&mut self, id: ObjId) {
        let card = self.state.objects.get_mut(&id).expect("a card");
        self.blanked.insert(id, std::mem::replace(&mut card.catalog_key, dig::INERT.to_string()));
    }

    /// Undoes [`Prob::blank`]; whether there was anything to undo.
    fn unblank(&mut self, id: ObjId) -> bool {
        let Some(key) = self.blanked.remove(&id) else { return false };
        self.state.objects.get_mut(&id).expect("a card").catalog_key = key;
        true
    }

    fn facts(&self, id: ObjId) -> &Facts {
        &self.facts[self.class(id) as usize]
    }

    fn cf(&self, c: Class) -> &Facts {
        &self.facts[c as usize]
    }

    pub fn p_cast(&mut self, on_play: bool) -> f64 {
        if on_play {
            self.value()
        } else {
            self.expect_draw()
        }
    }

    /// [`Prob::p_cast`] with the hand cards not in `keep` bottomed (a London mulligan).
    pub fn p_cast_keeping(&mut self, keep: &[String], on_play: bool) -> f64 {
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
        let saved_looks = std::mem::take(&mut self.looks);
        self.looks = saved_looks.iter().copied().filter(|id| !bottom.contains(id)).collect();
        let v = self.p_cast(on_play);
        self.looks = saved_looks;
        for &id in bottom.iter().rev() {
            self.to_hand(id);
        }
        v
    }

    /// The best `n`-card keep (see `Oracle::best_keep`).
    pub fn best_keep(&mut self, n: usize, on_play: bool) -> f64 {
        // A guaranteed seven is guaranteed at every size that holds the plan's cards.
        if let Some(p) = plan::plan(&self.state, self.who, self.cutoff) {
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
            best = best.max(self.p_cast_keeping(&keep, on_play));
            if best >= 1.0 {
                break;
            }
        }
        best
    }

    // ── Keys ────────────────────────────────────────────────────────────────────

    /// The position as the planner sees it: blanks in hand and library counts are not
    /// part of it.
    fn det_key(&self) -> Vec<u8> {
        self.position_key_inner(false)
    }

    fn position_key(&self) -> Vec<u8> {
        self.position_key_inner(true)
    }

    fn position_key_inner(&self, with_blanks: bool) -> Vec<u8> {
        let mut k: Vec<u8> = Vec::with_capacity(64);
        k.extend(self.hand.iter().map(|&id| self.class(id)).filter(|&c| with_blanks || c != BLANK));
        k.sort_unstable();
        k.push(SEP);
        // Looks still castable, by name class (a drawn copy never is).
        let mut looks: Vec<u8> = self.looks.iter().filter(|id| self.hand.contains(id)).map(|&id| self.class(id)).collect();
        looks.sort_unstable();
        k.extend(looks);
        k.extend([SEP, self.spent.floating_black as u8, self.spent.floating_other as u8, self.spent.land_drop_used as u8, self.turn as u8, (self.looked > 0) as u8, self.stripped as u8, SEP]);
        let mut bf: Vec<(u8, u8)> = self.state.permanents_of(self.who).map(|p| (self.class(p.id), u8::from(p.bf().is_some_and(|b| b.tapped)))).collect();
        bf.sort_unstable();
        for (c, t) in bf {
            k.push(c);
            k.push(t);
        }
        k.push(SEP);
        k.extend(self.top.iter().map(|&id| self.class(id)));
        k
    }

    fn key(&self) -> Vec<u8> {
        let mut k = self.position_key();
        k.push(SEP);
        k.extend(self.lib.iter().map(|v| v.len() as u8));
        k.push(self.bottom.len() as u8);
        if self.line.is_some() {
            k.extend([SEP, self.at as u8, self.cast_drawn.len() as u8]);
        }
        k
    }

    fn casts_by_cutoff(&mut self) -> bool {
        let position = self.det_key();
        let k = hash(&position);
        if let Some(&v) = self.det_memo.get(&k) {
            return v;
        }
        self.det_checks += 1;
        let t = clock();
        let v = self.castable(position) && self.leaf_hits();
        self.det_ns += nanos(t);
        self.det_memo.insert(k, v);
        v
    }

    /// False only where [`Prob::leaf_hits`] is false. `position` is [`Prob::det_key`].
    fn castable(&mut self, mut position: Vec<u8>) -> bool {
        if self.hit != dig::Hit::Protected {
            return true;
        }
        let hand = position.iter().position(|&b| b == SEP).expect("hand section");
        let mut i = 0;
        position.retain(|c| {
            i += 1;
            i > hand || !self.defence_only.contains(c)
        });
        let k = hash(&position);
        if let Some(&v) = self.cast_memo.get(&k) {
            return v;
        }
        let v = plan::plan_spent(&self.state, self.who, self.spent, self.cutoff).is_some();
        self.cast_memo.insert(k, v);
        v
    }

    // ── Reversible moves ────────────────────────────────────────────────────────

    fn to_hand(&mut self, id: ObjId) {
        self.state.rezone(id, Zone::Hand { known: false });
        self.hand.push(id);
    }

    fn leave_hand(&mut self, id: ObjId, zone: Zone) {
        if matches!(zone, Zone::Library) {
            self.came.remove(&id);
            self.found.remove(&id);
            self.merged.retain(|&m| m != id);
        }
        self.state.rezone(id, zone);
        if let Some(i) = self.hand.iter().rposition(|&h| h == id) {
            self.hand.swap_remove(i);
        }
    }

    fn to_graveyard(&mut self, id: ObjId) {
        self.leave_hand(id, Zone::Graveyard);
    }

    fn to_library(&mut self, id: ObjId) {
        self.leave_hand(id, Zone::Library);
    }

    fn pop_class(&mut self, c: Class) -> ObjId {
        self.lib[c as usize].pop().expect("library has the card")
    }

    fn push_class(&mut self, id: ObjId) {
        self.unblank(id);
        let c = self.class(id);
        self.lib[c as usize].push(id);
    }

    fn remove_from_lib(&mut self, id: ObjId) {
        let c = self.class(id) as usize;
        let pos = self.lib[c].iter().rposition(|&x| x == id).expect("in lib");
        self.lib[c].remove(pos);
    }

    fn draw_class(&mut self, c: Class) -> ObjId {
        let id = self.pop_class(c);
        self.to_hand(id);
        id
    }

    fn undraw(&mut self, id: ObjId) {
        self.to_library(id);
        self.push_class(id);
    }

    /// Play a land from hand (the land drop); it enters tapped if it says so.
    fn play_land(&mut self, id: ObjId) {
        let tapped = self.facts(id).enters_tapped;
        if let Some(i) = self.hand.iter().rposition(|&h| h == id) {
            self.hand.swap_remove(i);
        }
        self.state.rezone_onto_battlefield(id, tapped);
        self.spent.land_drop_used = true;
    }

    fn unplay_land(&mut self, id: ObjId) {
        self.state.rezone(id, Zone::Hand { known: false });
        self.hand.push(id);
        self.spent.land_drop_used = false;
    }

    fn tapped(&self, id: ObjId) -> bool {
        self.state.objects.get(&id).and_then(|o| o.bf()).is_some_and(|b| b.tapped)
    }

    fn lands_in_play(&self) -> Vec<ObjId> {
        self.state.permanents_of(self.who).filter(|p| self.facts(p.id).is_land).map(|p| p.id).collect()
    }

    /// One card of each class a search of the library finds, the known top aside.
    fn searchable(&self) -> Vec<ObjId> {
        self.lib.iter().filter_map(|v| v.last().copied()).chain(self.bottom.iter().copied()).collect()
    }

    /// Shuffle the library: the known top and the bottom join the random part.
    fn shuffle(&mut self) -> Shuffled {
        let mut s = Shuffled { top: std::mem::take(&mut self.top), bottom: std::mem::take(&mut self.bottom), blank: Vec::new() };
        for &id in s.top.iter().chain(&s.bottom) {
            if self.blanked.contains_key(&id) {
                s.blank.push(id);
            }
            self.push_class(id);
        }
        s
    }

    fn unshuffle(&mut self, s: Shuffled) {
        for &id in s.bottom.iter().rev().chain(s.top.iter().rev()) {
            self.remove_from_lib(id);
            if s.blank.contains(&id) {
                self.blank(id);
            }
        }
        self.top = s.top;
        self.bottom = s.bottom;
    }

    /// The library card a fetch finds for `color`: a dual first, from the unknown library.
    fn fetch_target(&self, color: Color) -> Option<ObjId> {
        let mut best: Option<(u8, ObjId)> = None;
        for id in self.searchable() {
            let f = self.facts(id);
            if !f.is_land || f.fetch || f.enters_tapped || !f.makes(color) {
                continue;
            }
            let score = u8::from(f.black) + u8::from(f.blue);
            if best.map_or(true, |(s, _)| score > s) {
                best = Some((score, id));
            }
        }
        best.map(|(_, id)| id)
    }

    /// Crack a fetch in play: it goes to the graveyard, the target enters untapped, the
    /// known top is shuffled away. Returns what to undo with.
    fn crack(&mut self, fetch: ObjId, color: Color) -> Option<(ObjId, Shuffled)> {
        let target = self.fetch_target(color)?;
        self.state.rezone(fetch, Zone::Graveyard);
        let shuffled = self.shuffle();
        // `PROB_FETCH_KEEP` (test only): leave the target's slot in the unknown library,
        // reproducing the old oracle's fetch model.
        if std::env::var_os("PROB_FETCH_KEEP").is_none() {
            self.remove_from_lib(target);
        } else {
            let c = self.class(target) as usize;
            let pos = self.lib[c].iter().rposition(|&x| x == target).expect("in lib");
            self.lib[c].remove(pos);
            let stand_in = self.lib[c].first().copied().unwrap_or(target);
            self.lib[c].push(stand_in);
        }
        self.state.rezone_onto_battlefield(target, false);
        Some((target, shuffled))
    }

    fn uncrack(&mut self, fetch: ObjId, target: ObjId, shuffled: Shuffled) {
        self.state.rezone(target, Zone::Library);
        if std::env::var_os("PROB_FETCH_KEEP").is_none() {
            self.push_class(target);
        } else {
            let c = self.class(target) as usize;
            self.lib[c].pop();
            self.lib[c].push(target);
        }
        self.unshuffle(shuffled);
        self.state.rezone_onto_battlefield(fetch, false);
    }

    // ── The recursion ───────────────────────────────────────────────────────────

    fn value(&mut self) -> f64 {
        self.nodes += 1;
        let t = clock();
        if self.tally.is_some() && !self.dated {
            return self.value_tallied(hash(&self.key()));
        }
        if self.tally.is_some() {
            // An ending tells when each card was drawn, so positions differ by it too.
            let here = self.here();
            let mut k = self.key();
            k.push(SEP);
            // A card first seen where the last drawn look was cast came off that look.
            let by = (self.cast_here.last() == Some(&here)).then(|| self.cast_drawn.last().expect("cast with a place").0);
            let mut when: Vec<[u8; 5]> = Vec::new();
            for i in 0..self.hand.len() {
                let id = self.hand[i];
                if !self.opening.contains(&id) {
                    if !self.came.contains_key(&id) {
                        self.came.insert(id, here);
                        if let Some(look) = by {
                            self.found.insert(id, look);
                        }
                    }
                    let (turn, step) = self.came[&id];
                    let look = self.found.get(&id).map_or(0, |&l| 1 + self.class(l));
                    when.push([self.class(id), turn as u8, step.map_or(0, |s| 1 + s as u8), self.merged.contains(&id) as u8, look]);
                }
            }
            when.sort_unstable();
            k.extend(when.into_iter().flatten());
            return self.value_tallied(hash(&k));
        }
        let key = hash(&self.key());
        self.key_ns += nanos(t);
        if let Some(&v) = self.memo.get(&key) {
            return v;
        }
        if self.casts_by_cutoff() {
            self.memo.insert(key, 1.0);
            return 1.0;
        }
        if self.budget > 0 && self.nodes + PLAN_WEIGHT * self.det_checks > self.budget {
            self.over_budget = true;
            return 0.0;
        }
        if self.line.is_some() {
            let v = self.follow();
            self.memo.insert(key, v);
            return v;
        }
        let looks: Vec<ObjId> = self.looks.iter().copied().filter(|id| self.hand.contains(id)).collect();
        // A costless, choiceless draw from an unknown top is never worse taken first
        // unless a look still to come could arrange that top for it (see `oracle`).
        if self.top.is_empty() && !looks.iter().any(|&id| self.facts(id).arranges_top()) {
            if let Some(id) = looks.iter().copied().find(|&id| self.facts(id).free_cycle && !self.facts(id).sac_cycle) {
                self.to_graveyard(id);
                let v = self.expect_draw();
                self.to_hand(id);
                self.memo.insert(key, v);
                return v;
            }
        }
        let mut best = 0.0f64;
        let mut seen: Vec<Class> = Vec::new();
        for id in looks {
            let c = self.class(id);
            if seen.contains(&c) {
                continue;
            }
            seen.push(c);
            let f = self.cf(c).clone();
            self.looked += 1;
            let v = self.look_value(id, &f);
            self.looked -= 1;
            best = best.max(v);
            if best >= 1.0 {
                break;
            }
        }
        // Develop: the land drop on its own.
        let develop_early = std::env::var_os("PROB_DEVELOP_EARLY").is_some();
        if best < 1.0 && !self.spent.land_drop_used && std::env::var_os("PROB_NODEVELOP").is_none() {
            let mut seen_land: Vec<Class> = Vec::new();
            for id in self.hand.clone() {
                let c = self.class(id);
                let f = self.cf(c);
                if !f.is_land || seen_land.contains(&c) || (develop_early && self.looked > 0 && !f.fetch) {
                    continue;
                }
                seen_land.push(c);
                self.play_land(id);
                best = best.max(self.value());
                self.unplay_land(id);
                if best >= 1.0 {
                    break;
                }
            }
        }
        // Crack a fetch in play (a shuffle, and a land for the planner).
        let shuffle_only = std::env::var_os("PROB_CRACK_SHUFFLE_ONLY").is_some();
        if best < 1.0 && std::env::var_os("PROB_NOCRACK").is_none() && !(shuffle_only && self.top.is_empty()) {
            let fetches: Vec<ObjId> = self.lands_in_play().into_iter().filter(|&id| self.facts(id).fetch && !self.tapped(id)).collect();
            if let Some(&fetch) = fetches.first() {
                for color in [Color::Black, Color::Blue] {
                    if let Some((target, shuffled)) = self.crack(fetch, color) {
                        best = best.max(self.value());
                        self.uncrack(fetch, target, shuffled);
                        if best >= 1.0 {
                            break;
                        }
                    }
                }
            }
        }
        // Pass the turn.
        if best < 1.0 && self.turn < self.cutoff {
            best = best.max(self.pass_value());
        }
        self.memo.insert(key, best);
        best
    }

    fn look_value(&mut self, id: ObjId, f: &Facts) -> f64 {
        {
            if f.free_cycle {
                if f.sac_cycle {
                    return self.edge_value(id);
                } else {
                    self.to_graveyard(id);
                    let v = self.expect_draw();
                    self.to_hand(id);
                    return v;
                }
            } else if f.tutor {
                return self.tutor_value(id, f);
            } else if let Some(shape) = f.dig {
                if f.cantrip {
                    return self.cantrip_value(id, f, shape);
                }
            }
            0.0
        }
    }

    /// Untap, clear the pool, take the next turn's draw step.
    fn pass_value(&mut self) -> f64 {
        let tapped: Vec<ObjId> = self.state.permanents_of(self.who).filter(|p| p.bf().is_some_and(|b| b.tapped)).map(|p| p.id).collect();
        for &id in &tapped {
            self.state.set_tapped(id, false);
        }
        let saved_spent = self.spent;
        let saved_looked = self.looked;
        self.spent = Spent::default();
        self.looked = 0;
        self.turn += 1;
        self.state.current_turn = self.turn as u8;
        let v = self.expect_draw();
        self.turn -= 1;
        self.state.current_turn = self.turn as u8;
        self.spent = saved_spent;
        self.looked = saved_looked;
        for &id in &tapped {
            self.state.set_tapped(id, true);
        }
        v
    }

    /// An upper bound on the new cards this position can still put in hand: one for each
    /// draw step before the cutoff and, for each look in hand, the cards it takes. A card a
    /// look leaves known on top reaches the hand only through another of these.
    fn acquirable(&self) -> usize {
        let takes = |f: &Facts| match f.dig.filter(|_| f.cantrip) {
            Some(DigShape::DrawPutBack { draw, .. }) => draw,
            Some(DigShape::DigTake { take, .. }) => take,
            _ => 1,
        };
        let looks: u32 = self.live_looks().into_iter().map(|id| takes(self.facts(id))).sum();
        looks as usize + (self.cutoff - self.turn) as usize
    }

    /// The looks in hand that can still be cast: the opening hand's, and drawn ones while
    /// fewer than [`Prob::drawn_cap`] have been.
    pub(super) fn live_looks(&self) -> Vec<ObjId> {
        let drawn = self.cast_drawn.len() < self.drawn_cap;
        self.hand.iter().copied().filter(|id| self.looks.contains(id) || (drawn && !self.opening.contains(id) && self.facts(*id).look())).collect()
    }

    fn lib_classes(&self) -> Vec<Class> {
        (1..self.lib.len()).filter(|&i| !self.lib[i].is_empty()).map(|i| i as Class).collect()
    }

    /// Classes that can complete a plan from here: members of a one-, two- or
    /// three-card completion over what can still be acquired. Everything else is
    /// interchangeable and enumerated as one group.
    fn relevant_here(&mut self, acquire: usize) -> Vec<Class> {
        self.rel_calls += 1;
        let before = self.det_checks;
        let r = self.relevant_inner(acquire);
        self.rel_plans += self.det_checks - before;
        r
    }

    /// The hit, or one standard of [`Prob::meets`].
    fn reaches(&mut self, standard: Option<u8>) -> bool {
        match standard {
            None => self.casts_by_cutoff(),
            Some(s) => self.meets(s),
        }
    }

    /// Whether the position is certain of Doomsday by turn 1 (`standard` 0 and 2) or 2
    /// (1 and 3), with protection for 2 and 3: the rules of `hand_table::RULES`.
    pub(super) fn meets(&mut self, standard: u8) -> bool {
        let (by, protected) = (1 + u32::from(standard % 2), standard >= 2);
        if by < self.turn {
            return false;
        }
        let key = (hash(&self.det_key()), standard);
        if let Some(&v) = self.standard_memo.get(&key) {
            return v;
        }
        self.det_checks += 1;
        let cast = plan::plan_spent(&self.state, self.who, self.spent, by).is_some();
        let v = cast && (!protected || self.stripped || recipe::deterministic_protected_cast_spent(&self.state, self.who, self.spent, by).is_some());
        self.standard_memo.insert(key, v);
        v
    }

    /// [`Prob::completing_here`] now and again in every position still ahead with nothing
    /// more drawn: a card that completes alone today (a land beside a tutor and a cycler
    /// to draw with) may need a partner once the turn has passed or the line has spent
    /// the cycler, and that partner has to be told apart from a blank if it is drawn first.
    /// A line's positions ahead are its remaining steps; without one, the later turns.
    /// `acquire` bounds the cards still to come from the position asked about, and holds
    /// for the positions ahead: a look the walk spends there showed its cards on the way.
    fn completing_by_turn(&mut self, classes: &[Class], acquire: usize, rel: &mut Vec<Class>) {
        self.completing_here(classes, acquire, rel);
        if let Some(line) = self.line.clone() {
            self.framing = Some((classes.to_vec(), acquire, std::mem::take(rel)));
            self.walk(&line[self.at.min(line.len())..]);
            *rel = self.framing.take().expect("set above").2;
        } else if self.turn < self.cutoff {
            self.as_of_next_turn(|p| p.completing_by_turn(classes, acquire, rel));
        }
    }

    /// [`Prob::completing`] for the hit and, under [`Prob::outcomes`], each standard; and
    /// the looks worth casting if drawn (see [`Prob::worth_casting`]).
    fn completing_here(&mut self, classes: &[Class], acquire: usize, rel: &mut Vec<Class>) {
        let standards = if self.outcomes { 4 } else { 0 };
        for standard in std::iter::once(None).chain((0..standards).map(Some)) {
            for c in self.completing(classes, acquire, standard) {
                if !rel.contains(&c) {
                    rel.push(c);
                }
            }
        }
        if self.cast_drawn.len() < self.drawn_cap {
            for &c in classes {
                if self.cf(c).look() && !rel.contains(&c) && !self.lib[c as usize].is_empty() {
                    let id = self.draw_class(c);
                    let worth = self.worth_casting(id);
                    self.undraw(id);
                    if worth {
                        rel.push(c);
                    }
                }
            }
        }
    }

    /// Whether some single card still completes the hand once the look `id` in hand has
    /// been paid for. A drawn look is cast only then, which leaves out a cast that could
    /// pay off through two cards or more.
    pub(super) fn worth_casting(&mut self, id: ObjId) -> bool {
        let f = self.facts(id).clone();
        let ways: Vec<Vec<Pay>> = if f.sac_cycle {
            if self.lands_in_play().is_empty() { vec![] } else { vec![vec![]] }
        } else if f.free_cycle {
            vec![vec![]]
        } else {
            self.payments(&f.mana_cost)
        };
        let classes: Vec<Class> = (1..self.lib.len()).filter(|&i| !self.lib[i].is_empty()).map(|i| i as Class).collect();
        ways.iter().any(|pays| {
            self.with_payment(pays, |p| {
                p.to_graveyard(id);
                let found = classes.iter().any(|&c| {
                    let card = p.draw_class(c);
                    let hit = p.reaches(None);
                    p.undraw(card);
                    hit
                });
                p.to_hand(id);
                found
            })
        })
    }

    /// A position of [`Prob::walk`], for [`Prob::completing_by_turn`].
    fn frame(&mut self) {
        if let Some((classes, acquire, mut rel)) = self.framing.take() {
            // The walk moves `turn` alone.
            let now = std::mem::replace(&mut self.state.current_turn, self.turn as u8);
            self.completing_here(&classes, acquire, &mut rel);
            self.state.current_turn = now;
            self.framing = Some((classes, acquire, rel));
        }
    }

    /// Run `f` with the turn passed and nothing drawn for it.
    fn as_of_next_turn<R>(&mut self, f: impl FnOnce(&mut Prob) -> R) -> R {
        let tapped: Vec<ObjId> = self.state.permanents_of(self.who).filter(|p| p.bf().is_some_and(|b| b.tapped)).map(|p| p.id).collect();
        for &id in &tapped {
            self.state.set_tapped(id, false);
        }
        let (spent, looked) = (std::mem::take(&mut self.spent), std::mem::take(&mut self.looked));
        self.turn += 1;
        self.state.current_turn = self.turn as u8;
        let r = f(self);
        self.turn -= 1;
        self.state.current_turn = self.turn as u8;
        (self.spent, self.looked) = (spent, looked);
        for &id in &tapped {
            self.state.set_tapped(id, true);
        }
        r
    }

    /// Classes in a one-, two- or three-card completion of `standard` (`None`: the hit).
    fn completing(&mut self, classes: &[Class], acquire: usize, standard: Option<u8>) -> Vec<Class> {
        // A walked line may have taken a class's last copy out of the library.
        let classes: Vec<Class> = classes.iter().copied().filter(|&c| !self.lib[c as usize].is_empty()).collect();
        let classes = &classes[..];
        let mut rel: Vec<Class> = Vec::new();
        for &c in classes {
            let id = self.draw_class(c);
            let hit = self.reaches(standard);
            self.undraw(id);
            if hit {
                rel.push(c);
            }
        }
        if self.singles_only {
            return rel;
        }
        let rest: Vec<Class> = classes.iter().copied().filter(|c| !rel.contains(c)).collect();
        let mut hits: Vec<Class> = Vec::new();
        if acquire >= 2 {
            for (i, &a) in rest.iter().enumerate() {
                for &b in &rest[i..] {
                    if a == b && self.lib[a as usize].len() < 2 {
                        continue;
                    }
                    let x = self.draw_class(a);
                    let y = self.draw_class(b);
                    let hit = self.reaches(standard);
                    self.undraw(y);
                    self.undraw(x);
                    if hit {
                        hits.push(a);
                        hits.push(b);
                    }
                }
            }
        }
        // Three-card completions are searched for the hit alone.
        if acquire >= 3 && standard.is_none() {
            // A triple holding a completing pair says nothing of its third card.
            let pairs: Vec<(Class, Class)> = hits.chunks(2).map(|p| (p[0], p[1])).collect();
            for (i, &a) in rest.iter().enumerate() {
                for (j, &b) in rest[i..].iter().enumerate() {
                    for &c in &rest[i + j..] {
                        let need = |k: Class| [a, b, c].iter().filter(|&&x| x == k).count();
                        if [a, b, c].iter().any(|&k| self.lib[k as usize].len() < need(k)) || [a, b, c].iter().all(|k| hits.contains(k)) {
                            continue;
                        }
                        if pairs.iter().any(|&(x, y)| if x == y { need(x) >= 2 } else { need(x) >= 1 && need(y) >= 1 }) {
                            continue;
                        }
                        let x = self.draw_class(a);
                        let y = self.draw_class(b);
                        let z = self.draw_class(c);
                        let hit = self.reaches(standard);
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
        rel
    }

    fn relevant_inner(&mut self, acquire: usize) -> Vec<Class> {
        // Over every class with a copy anywhere (the result is cached by position, not
        // by library counts, so a class drawn out on one path must still be judged).
        let classes: Vec<Class> = (1..self.lib.len()).filter(|&i| !self.lib[i].is_empty() || self.hand.iter().any(|&h| self.class(h) as usize == i) || self.top.iter().any(|&t| self.class(t) as usize == i)).map(|i| i as Class).collect();
        let classes: Vec<Class> = classes.into_iter().filter(|&c| !self.lib[c as usize].is_empty()).collect();
        let mut rel = Vec::new();
        let acquire = acquire + self.acquirable();
        self.completing_by_turn(&classes, acquire, &mut rel);
        // Mana a look still in hand could be paid with: Petals, and lands while a drop
        // remains this turn or a later turn is still to come.
        let look_in_hand = self.live_looks().into_iter().any(|id| !self.facts(id).free_cycle);
        if look_in_hand {
            let drop_possible = !self.spent.land_drop_used || self.turn < self.cutoff;
            for &c in &classes {
                let f = self.cf(c);
                // A line plays only the lands it names, so under `singles_only` a drawn land pays for nothing.
                if !rel.contains(&c) && (f.petal || (f.is_land && f.any_mana && drop_possible && !(self.singles_only && self.line.is_some()))) {
                    rel.push(c);
                }
            }
        }
        rel.sort_unstable();
        rel
    }

    fn groups(&mut self, acquire: usize) -> Vec<(Class, usize)> {
        let noprune = self.exhaustive || std::env::var_os("PROB_NOPRUNE").is_some();
        let rel = if noprune {
            (0..self.lib.len()).map(|i| i as Class).collect()
        } else {
            // Keyed with the library counts: the pair and triple tests need the copies.
            let mut k = self.key();
            k.extend([SEP, acquire as u8]);
            // What matters depends on the steps still to come (see `completing_by_turn`).
            if let Some(line) = &self.line {
                k.extend(format!("{:?}", &line[self.at.min(line.len())..]).bytes());
            }
            let k = hash(&k);
            match self.rel_memo.get(&k) {
                Some(r) => r.clone(),
                None => {
                    let r = self.relevant_here(acquire);
                    self.rel_memo.insert(k, r.clone());
                    r
                }
            }
        };
        let mut out: Vec<(Class, usize)> = Vec::new();
        let (mut local, mut looks) = (0usize, 0usize);
        for (i, v) in self.lib.iter().enumerate() {
            if v.is_empty() {
                continue;
            }
            if rel.contains(&(i as Class)) {
                out.push((i as Class, v.len()));
            } else if self.outcomes && self.facts[i].look() {
                looks += v.len();
            } else {
                local += v.len();
            }
        }
        if local > 0 {
            out.push((LOCAL, local));
        }
        if looks > 0 {
            out.push((LOCAL_LOOK, looks));
        }
        out
    }

    fn pop_group(&mut self, g: Class, rel: &[(Class, usize)]) -> ObjId {
        if g != LOCAL && g != LOCAL_LOOK {
            return self.pop_class(g);
        }
        let class = (0..self.lib.len())
            .filter(|&i| !self.lib[i].is_empty() && !rel.iter().any(|&(r, _)| r as usize == i))
            .filter(|&i| !self.outcomes || self.facts[i].look() == (g == LOCAL_LOOK))
            .max_by_key(|&i| self.lib[i].len())
            .expect("a merged class remains");
        let id = self.lib[class].pop().unwrap();
        self.blank(id);
        if self.tally.is_some() {
            self.merged.push(id);
        }
        id
    }

    fn lib_size(&self) -> usize {
        self.lib.iter().map(Vec::len).sum()
    }

    /// Draw one card: the known top first, else each class by its share.
    fn expect_draw(&mut self) -> f64 {
        if let Some(id) = self.top.first().copied() {
            self.top.remove(0);
            self.to_hand(id);
            let v = self.value();
            self.to_library(id);
            self.top.insert(0, id);
            return v;
        }
        let total = self.lib_size() as f64;
        if total == 0.0 {
            return 0.0;
        }
        let groups = self.groups(1);
        let mut acc = 0.0;
        for &(g, count) in &groups {
            let id = self.pop_group(g, &groups);
            self.to_hand(id);
            let weight = self.weight;
            self.weight *= count as f64 / total;
            let v = self.value();
            self.weight = weight;
            self.undraw(id);
            acc += count as f64 / total * v;
        }
        acc
    }

    fn windows(&self, k: usize, names: &[(Class, usize)]) -> Vec<(Vec<Class>, f64)> {
        let total = self.lib_size();
        if total < k {
            return Vec::new();
        }
        let denom = binom(total, k);
        let mut out = Vec::new();
        let mut cur: Vec<(usize, usize)> = Vec::new();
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

    /// Edge of Autumn: sacrifice a land in play (tapping it for mana first when it is
    /// untapped), or play one and sacrifice it.
    fn edge_value(&mut self, edge: ObjId) -> f64 {
        let choice = self.choose();
        let v = self.edge_best(edge);
        self.chosen(choice);
        v
    }

    fn edge_best(&mut self, edge: ObjId) -> f64 {
        let mut best = 0.0f64;
        let mut seen: Vec<(Class, bool)> = Vec::new();
        for land in self.lands_in_play() {
            let c = self.class(land);
            let was_tapped = self.tapped(land);
            if seen.contains(&(c, was_tapped)) {
                continue;
            }
            seen.push((c, was_tapped));
            let f = self.cf(c).clone();
            let colors: Vec<Option<Color>> = if was_tapped || f.fetch {
                vec![None]
            } else {
                let mut cs: Vec<Option<Color>> = Vec::new();
                if f.black { cs.push(Some(Color::Black)) }
                if f.blue { cs.push(Some(Color::Blue)) }
                if cs.is_empty() { cs.push(None) }
                cs
            };
            for color in colors {
                let saved = self.spent;
                if !was_tapped {
                    self.state.set_tapped(land, true);
                    match color {
                        Some(Color::Black) => self.spent.floating_black += 1,
                        Some(_) => self.spent.floating_other += 1,
                        None => {}
                    }
                }
                self.state.rezone(land, Zone::Graveyard);
                self.to_graveyard(edge);
                self.option();
                let v = self.expect_draw();
                self.option_valued(v, None);
                best = best.max(v);
                self.to_hand(edge);
                self.state.rezone_onto_battlefield(land, was_tapped || color.is_some());
                if !was_tapped {
                    self.state.set_tapped(land, false);
                }
                self.spent = saved;
                if best >= 1.0 {
                    return best;
                }
            }
        }
        if !self.spent.land_drop_used {
            let mut seen_c: Vec<Class> = Vec::new();
            for id in self.hand.clone() {
                let c = self.class(id);
                let f = self.cf(c).clone();
                if !f.is_land || f.fetch || seen_c.contains(&c) {
                    continue;
                }
                seen_c.push(c);
                let mut cs: Vec<Option<Color>> = Vec::new();
                if f.black && !f.enters_tapped { cs.push(Some(Color::Black)) }
                if f.blue && !f.enters_tapped { cs.push(Some(Color::Blue)) }
                if cs.is_empty() { cs.push(None) }
                for color in cs {
                    let saved = self.spent;
                    self.play_land(id);
                    match color {
                        Some(Color::Black) => self.spent.floating_black += 1,
                        Some(_) => self.spent.floating_other += 1,
                        None => {}
                    }
                    self.state.rezone(id, Zone::Graveyard);
                    self.to_graveyard(edge);
                    self.option();
                    let v = self.expect_draw();
                    self.option_valued(v, None);
                    best = best.max(v);
                    self.to_hand(edge);
                    self.state.rezone_onto_battlefield(id, false);
                    self.unplay_land(id);
                    self.spent = saved;
                    if best >= 1.0 {
                        return best;
                    }
                }
            }
        }
        best
    }

    /// One way to pay a look: the moves it makes, in order.
    fn pay_options(&self, cost: &str) -> Vec<Vec<Pay>> {
        let generic = cost.chars().filter(|c| c.is_ascii_digit()).map(|c| c.to_digit(10).unwrap()).sum::<u32>();
        let blue = cost.chars().filter(|&c| c == 'U').count() as u32;
        if blue != 1 || generic > 1 {
            return Vec::new();
        }
        let in_play: Vec<ObjId> = self.lands_in_play().into_iter().filter(|&id| !self.tapped(id)).collect();
        let mut blue_sources: Vec<(Pay, bool)> = Vec::new(); // (pay, uses the land drop)
        if self.spent.floating_other >= 1 {
            blue_sources.push((Pay::Float { black: false }, false));
        }
        let mut seen: Vec<(Class, u8)> = Vec::new();
        for &id in &in_play {
            let f = self.facts(id);
            if f.fetch {
                if f.blue && self.fetch_target(Color::Blue).is_some() && !seen.contains(&(self.class(id), 1)) {
                    seen.push((self.class(id), 1));
                    blue_sources.push((Pay::CrackTap { fetch: id, color: Color::Blue }, false));
                }
            } else if f.blue && !seen.contains(&(self.class(id), 1)) {
                seen.push((self.class(id), 1));
                blue_sources.push((Pay::Tap(id), false));
            }
        }
        if !self.spent.land_drop_used {
            for &id in &self.hand {
                let f = self.facts(id);
                if !f.is_land || !f.blue || seen.contains(&(self.class(id), 2)) {
                    continue;
                }
                seen.push((self.class(id), 2));
                if f.fetch {
                    if self.fetch_target(Color::Blue).is_some() {
                        blue_sources.push((Pay::PlayCrackTap { fetch: id, color: Color::Blue }, true));
                    }
                } else if !f.enters_tapped {
                    blue_sources.push((Pay::PlayTap(id), true));
                }
            }
        }
        for &id in &self.hand {
            if self.facts(id).petal && !seen.contains(&(self.class(id), 3)) {
                seen.push((self.class(id), 3));
                blue_sources.push((Pay::Petal(id), false));
            }
        }
        let mut out: Vec<Vec<Pay>> = Vec::new();
        for (first, used_drop) in blue_sources {
            if generic == 0 {
                out.push(vec![first.clone()]);
                continue;
            }
            let drop_free = !self.spent.land_drop_used && !used_drop;
            let mut seconds: Vec<Pay> = Vec::new();
            if self.spent.floating_black >= 1 {
                seconds.push(Pay::Float { black: true });
            }
            if self.spent.floating_other >= (1 + u32::from(matches!(first, Pay::Float { black: false }))) {
                seconds.push(Pay::Float { black: false });
            }
            let mut seen2: Vec<(Class, u8)> = Vec::new();
            for &id in &in_play {
                if first.uses(id) {
                    continue;
                }
                let f = self.facts(id);
                if !f.any_mana || seen2.contains(&(self.class(id), 1)) {
                    continue;
                }
                seen2.push((self.class(id), 1));
                if f.fetch {
                    let color = if f.black { Color::Black } else { Color::Blue };
                    if self.fetch_target(color).is_some() {
                        seconds.push(Pay::CrackTap { fetch: id, color });
                    }
                } else {
                    seconds.push(Pay::Tap(id));
                }
            }
            if drop_free {
                for &id in &self.hand {
                    if first.uses(id) {
                        continue;
                    }
                    let f = self.facts(id);
                    if !f.is_land || !f.any_mana || f.enters_tapped || seen2.contains(&(self.class(id), 2)) {
                        continue;
                    }
                    seen2.push((self.class(id), 2));
                    if f.fetch {
                        let color = if f.black { Color::Black } else { Color::Blue };
                        if self.fetch_target(color).is_some() {
                            seconds.push(Pay::PlayCrackTap { fetch: id, color });
                        }
                    } else {
                        seconds.push(Pay::PlayTap(id));
                    }
                }
            }
            for &id in &self.hand {
                if first.uses(id) || !self.facts(id).petal || seen2.contains(&(self.class(id), 3)) {
                    continue;
                }
                seen2.push((self.class(id), 3));
                seconds.push(Pay::Petal(id));
            }
            for second in seconds {
                out.push(vec![first.clone(), second]);
            }
        }
        out
    }

    /// Apply one payment move; the returned undo reverses it.
    fn apply(&mut self, pay: &Pay) -> Undo {
        match *pay {
            Pay::Float { black } => {
                if black { self.spent.floating_black -= 1 } else { self.spent.floating_other -= 1 }
                Undo::Float { black }
            }
            Pay::Tap(id) => {
                self.state.set_tapped(id, true);
                Undo::Tap(id)
            }
            Pay::PlayTap(id) => {
                self.play_land(id);
                self.state.set_tapped(id, true);
                Undo::PlayTap(id)
            }
            Pay::CrackTap { fetch, color } => {
                let (target, shuffled) = self.crack(fetch, color).expect("fetch target");
                self.state.set_tapped(target, true);
                Undo::CrackTap { fetch, target, shuffled }
            }
            Pay::PlayCrackTap { fetch, color } => {
                self.play_land(fetch);
                let (target, shuffled) = self.crack(fetch, color).expect("fetch target");
                self.state.set_tapped(target, true);
                Undo::PlayCrackTap { fetch, target, shuffled }
            }
            Pay::Petal(id) => {
                self.to_graveyard(id);
                Undo::Petal(id)
            }
        }
    }

    fn revert(&mut self, undo: Undo) {
        match undo {
            Undo::Float { black } => {
                if black { self.spent.floating_black += 1 } else { self.spent.floating_other += 1 }
            }
            Undo::Tap(id) => self.state.set_tapped(id, false),
            Undo::PlayTap(id) => {
                self.state.set_tapped(id, false);
                self.unplay_land(id);
            }
            Undo::CrackTap { fetch, target, shuffled } => {
                self.state.set_tapped(target, false);
                self.uncrack(fetch, target, shuffled);
            }
            Undo::PlayCrackTap { fetch, target, shuffled } => {
                self.state.set_tapped(target, false);
                self.uncrack(fetch, target, shuffled);
                self.unplay_land(fetch);
            }
            Undo::Petal(id) => self.to_hand(id),
        }
    }

    fn with_payment<R>(&mut self, pays: &[Pay], f: impl FnOnce(&mut Prob) -> R) -> R {
        let mut undos = Vec::new();
        for p in pays {
            undos.push(self.apply(p));
        }
        let r = f(self);
        for u in undos.into_iter().rev() {
            self.revert(u);
        }
        r
    }

    fn cantrip_value(&mut self, card: ObjId, f: &Facts, shape: DigShape) -> f64 {
        let mut best = 0.0f64;
        let choice = self.choose();
        for pays in self.payments(&f.mana_cost) {
            // A payment that shuffles must come before the cast (the cantrip's own
            // sight is over the shuffled library).
            self.option();
            let v = self.with_payment(&pays, |p| {
                p.to_graveyard(card);
                let v = p.resolve(shape);
                p.to_hand(card);
                v
            });
            self.option_valued(v, None);
            best = best.max(v);
            if best >= 1.0 {
                break;
            }
        }
        self.chosen(choice);
        best
    }

    fn tutor_value(&mut self, card: ObjId, f: &Facts) -> f64 {
        let Some(dd_class) = self.names.iter().position(|n| n == DOOMSDAY) else { return 0.0 };
        let mut best = 0.0f64;
        let choice = self.choose();
        for pays in self.payments(&f.mana_cost) {
            self.option();
            let v = self.with_payment(&pays, |p| {
                let shuffled = p.shuffle();
                let Some(dd) = p.lib[dd_class].pop() else {
                    p.unshuffle(shuffled);
                    return 0.0;
                };
                p.to_graveyard(card);
                p.top = vec![dd];
                let v = p.value();
                p.top.clear();
                p.to_hand(card);
                p.lib[dd_class].push(dd);
                p.unshuffle(shuffled);
                v
            });
            self.option_valued(v, None);
            best = best.max(v);
            if best >= 1.0 {
                break;
            }
        }
        self.chosen(choice);
        best
    }

    /// `f` over each set of `k` cards the top of the library can show, of which `taken`
    /// at most go to hand.
    fn with_seen<R>(&mut self, k: usize, taken: usize, f: &mut dyn FnMut(&mut Prob, &[ObjId]) -> R, combine: &mut dyn FnMut(f64, R)) {
        let from_top: Vec<ObjId> = self.top.iter().take(k).copied().collect();
        let rest = k - from_top.len();
        let saved_top: Vec<ObjId> = self.top.drain(..from_top.len()).collect();
        if rest == 0 {
            let r = f(self, &from_top);
            combine(1.0, r);
        } else {
            let groups = self.groups(taken);
            for (window, p) in self.windows(rest, &groups) {
                let mut ids = from_top.clone();
                for &g in &window {
                    ids.push(self.pop_group(g, &groups));
                }
                let weight = self.weight;
                self.weight *= p;
                let r = f(self, &ids);
                self.weight = weight;
                for &id in ids[from_top.len()..].iter().rev() {
                    self.push_class(id);
                }
                combine(p, r);
            }
        }
        self.top.splice(0..0, saved_top);
    }

    fn resolve(&mut self, shape: DigShape) -> f64 {
        let mut acc = 0.0;
        match shape {
            DigShape::DrawPutBack { draw, put_back } => {
                self.with_seen(draw as usize, draw as usize, &mut |o: &mut Prob, seen: &[ObjId]| {
                    for &id in seen {
                        o.to_hand(id);
                    }
                    let v = o.put_back_best(put_back as usize);
                    for &id in seen {
                        o.to_library(id);
                    }
                    v
                }, &mut |p, v| acc += p * v);
            }
            DigShape::LookMayShuffleDraw { look } => {
                self.with_seen(look as usize, 1, &mut |o: &mut Prob, seen: &[ObjId]| {
                    let mut best = 0.0f64;
                    let choice = o.choose();
                    for i in 0..seen.len() {
                        let others: Vec<ObjId> = seen.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, &id)| id).collect();
                        let orders: Vec<Vec<ObjId>> = if o.no_more_draws() { vec![Vec::new()] } else if others.len() == 2 && o.class(others[0]) != o.class(others[1]) { vec![others.clone(), vec![others[1], others[0]]] } else { vec![others] };
                        for order in orders {
                            o.to_hand(seen[i]);
                            let saved = std::mem::replace(&mut o.top, order);
                            o.option();
                            let v = o.value();
                            o.option_valued(v, Some("took one of the cards it looked at"));
                            best = best.max(v);
                            o.top = saved;
                            o.to_library(seen[i]);
                        }
                    }
                    for &id in seen {
                        o.push_class(id);
                    }
                    let shuffled = o.shuffle();
                    o.option();
                    let v = o.expect_draw();
                    o.option_valued(v, Some("shuffled and drew"));
                    best = best.max(v);
                    o.chosen(choice);
                    o.unshuffle(shuffled);
                    for &id in seen {
                        o.remove_from_lib(id);
                    }
                    best
                }, &mut |p, v| acc += p * v);
            }
            DigShape::SurveilDraw { n } | DigShape::ScryDraw { n } => {
                self.with_seen(n as usize, 1, &mut |o: &mut Prob, seen: &[ObjId]| {
                    let mut best = 0.0f64;
                    let choice = o.choose();
                    for i in 0..seen.len() {
                        o.to_hand(seen[i]);
                        let others: Vec<ObjId> = seen.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, &id)| id).collect();
                        let saved = std::mem::replace(&mut o.top, others);
                        o.option();
                        let v = o.value();
                        o.option_valued(v, Some("drew a card it looked at"));
                        best = best.max(v);
                        o.top = saved;
                        o.to_library(seen[i]);
                    }
                    let saved = std::mem::take(&mut o.top);
                    o.option();
                    let v = o.expect_draw();
                    o.option_valued(v, Some("moved what it saw away and drew the next card"));
                    best = best.max(v);
                    o.chosen(choice);
                    o.top = saved;
                    best
                }, &mut |p, v| acc += p * v);
            }
            DigShape::DigTake { n, take } => {
                self.with_seen(n as usize, take as usize, &mut |o: &mut Prob, seen: &[ObjId]| {
                    let mut best = 0.0f64;
                    let choice = o.choose();
                    for keep in subsets(seen.len(), (take as usize).min(seen.len())) {
                        for &i in &keep {
                            o.to_hand(seen[i]);
                        }
                        o.option();
                        let v = o.value();
                        o.option_valued(v, None);
                        best = best.max(v);
                        for &i in &keep {
                            o.to_library(seen[i]);
                        }
                    }
                    o.chosen(choice);
                    best
                }, &mut |p, v| acc += p * v);
            }
        }
        acc
    }

    /// Brainstorm's put-back: blanks go back first; among the rest the choice is
    /// enumerated by class, and the order of the put-backs (a later draw returns the
    /// top one first).
    fn put_back_best(&mut self, k: usize) -> f64 {
        let choice = self.choose();
        let v = self.put_back_options(k);
        self.chosen(choice);
        v
    }

    fn put_back_options(&mut self, k: usize) -> f64 {
        let hand: Vec<ObjId> = self.hand.iter().copied().filter(|id| !self.reserved.contains(id)).collect();
        let last = self.no_more_draws();
        let junk: Vec<ObjId> = hand.iter().copied().filter(|&id| self.class(id) == BLANK).collect();
        let rest: Vec<ObjId> = hand.iter().copied().filter(|&id| self.class(id) != BLANK).collect();
        if junk.len() >= k {
            let back: Vec<ObjId> = junk[..k].to_vec();
            self.option();
            let v = self.with_put_back(&back);
            self.option_valued(v, None);
            return v;
        }
        let need = k - junk.len();
        let mut tried: Vec<Vec<Class>> = Vec::new();
        let mut best = 0.0f64;
        for pick in subsets(rest.len(), need.min(rest.len())) {
            let mut classes: Vec<Class> = pick.iter().map(|&i| self.class(rest[i])).collect();
            classes.sort_unstable();
            if tried.contains(&classes) {
                continue;
            }
            tried.push(classes);
            let picked: Vec<ObjId> = pick.iter().map(|&i| rest[i]).collect();
            let mut orders: Vec<Vec<ObjId>> = Vec::new();
            let mut a = junk.clone();
            a.extend(picked.iter().copied());
            orders.push(a);
            if !last && !junk.is_empty() {
                let mut b = picked.clone();
                b.extend(junk.iter().copied());
                orders.push(b);
            }
            if !last && picked.len() == 2 && self.class(picked[0]) != self.class(picked[1]) {
                let mut c = junk.clone();
                c.push(picked[1]);
                c.push(picked[0]);
                orders.push(c);
            }
            for back in orders {
                self.option();
                let v = self.with_put_back(&back);
                self.option_valued(v, None);
                best = best.max(v);
                if best >= 1.0 {
                    return best;
                }
            }
        }
        best
    }

    fn with_put_back(&mut self, back: &[ObjId]) -> f64 {
        for &id in back {
            self.to_library(id);
        }
        let top = if self.no_more_draws() { Vec::new() } else { back.to_vec() };
        let saved = std::mem::replace(&mut self.top, top);
        let v = self.value();
        self.top = saved;
        for &id in back {
            self.to_hand(id);
        }
        v
    }
}

#[derive(Clone, Debug)]
enum Pay {
    Float { black: bool },
    Tap(ObjId),
    PlayTap(ObjId),
    CrackTap { fetch: ObjId, color: Color },
    PlayCrackTap { fetch: ObjId, color: Color },
    Petal(ObjId),
}

impl Pay {
    fn uses(&self, id: ObjId) -> bool {
        match *self {
            Pay::Float { .. } => false,
            Pay::Tap(x) | Pay::PlayTap(x) | Pay::Petal(x) => x == id,
            Pay::CrackTap { fetch, .. } | Pay::PlayCrackTap { fetch, .. } => fetch == id,
        }
    }
}

/// What [`Prob::shuffle`] took from the known top and from the bottom.
struct Shuffled {
    top: Vec<ObjId>,
    bottom: Vec<ObjId>,
    /// Those of `top` and `bottom` that were [`Prob::blanked`].
    blank: Vec<ObjId>,
}

enum Undo {
    Float { black: bool },
    Tap(ObjId),
    PlayTap(ObjId),
    CrackTap { fetch: ObjId, target: ObjId, shuffled: Shuffled },
    PlayCrackTap { fetch: ObjId, target: ObjId, shuffled: Shuffled },
    Petal(ObjId),
}

/// Positions a planner call costs as much as, for the budget.
const PLAN_WEIGHT: u64 = 10;

/// `Instant` panics on wasm, where the timings are not reported.
fn clock() -> Option<std::time::Instant> {
    (!cfg!(target_arch = "wasm32")).then(std::time::Instant::now)
}

fn nanos(t: Option<std::time::Instant>) -> u128 {
    t.map_or(0, |t| t.elapsed().as_nanos())
}

/// FNV-1a over the key bytes.
fn hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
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

/// P(cast by `cutoff`) of `hand` from `deck`, with the node count.
pub fn p_cast_by(deck: &[(String, i32, String)], hand: &[String], cutoff: u32, on_play: bool) -> (f64, u64, u64) {
    let catalog = libmtg_engine::build_catalog();
    let library = super::oracle::library_for(deck, hand);
    let mut p = Prob::new(&catalog, hand, &library, cutoff);
    let v = p.p_cast(on_play);
    if std::env::var_os("PROB_SHOW").is_some() {
        eprintln!("nodes {} | plans {} (of which relevance {} over {} computations) | memo {} | det memo {} | planner {:.0}ms | keys {:.0}ms", p.nodes, p.det_checks, p.rel_plans, p.rel_calls, p.memo.len(), p.det_memo.len(), p.det_ns as f64 / 1e6, p.key_ns as f64 / 1e6);
    }
    if p.over_budget {
        eprintln!("over budget: {} nodes; value is a lower bound", p.nodes);
    }
    (v, p.nodes, p.det_checks)
}
