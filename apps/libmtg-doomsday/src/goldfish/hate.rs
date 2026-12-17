//! `HateBot` — a configurable scripted "hate" opponent for the goldfish.
//!
//! The goldfish normally plays against an inert `AlwaysPass` opponent, so a naked
//! send is never punished. To evaluate the pilot's play modes by "playing through
//! hate", `HateBot` models a single, tunable disruptive opponent: a **rigged tiny
//! opening hand** (the *kit* — e.g. two Force of Wills, or a Swamp + Thoughtseize),
//! an inert filler library, and a **tunable propensity** (`use_prob`) to actually
//! fire its interaction at each opportunity. `use_prob = 1.0` is the worst case
//! (always has it, always uses it); `0.0` is inert; values between sweep the middle.
//!
//! The kit's opening hand is installed via `Scenario::fixed_opp_hand`; the library
//! is dead NON-LAND filler (blank cards) so the opponent has no mana it didn't
//! deliberately play — in particular it can't pay our Daze's {1} when we counter
//! back, keeping the counter-war clean.

use libmtg_engine::*;
use rand::rngs::SmallRng;
use rand::{Rng, SeedableRng};

use crate::strategy::find_counter_in_legal;

const DOOMSDAY: &str = "Doomsday";
const FANTASTICAR: &str = "The Fantasticar";
const FORCE_OF_WILL: &str = "Force of Will";
const DAZE: &str = "Daze";
const THOUGHTSEIZE: &str = "Thoughtseize";
const WASTELAND: &str = "Wasteland";
/// Stand-in for a one-drop mana creature (Ignoble Hierarch is not in the catalog and the
/// sim has no clock, so the body only matters as a Fatal Push target).
const DORK: &str = "Delver of Secrets";
/// Inert library filler. Must be a catalog card (every object needs a catalog entry) that
/// is non-land, so the opponent never has mana it did not deliberately play and cannot pay
/// our Daze's {1}. `HateBot` never casts non-kit cards, so the filler is never cast.
const FILLER: &str = "Ponder";

/// What kind of interaction the fixed opponent packs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HateKit {
    /// Never acts — the classic inert goldfish opponent (baseline).
    Inert,
    /// Hard counter (Force of Will): counters our payoff on the stack, free (pitch a blue card).
    Counter,
    /// Soft counter (Daze): counters our payoff unless we pay {1} — bites when we're tapped out.
    SoftCounter,
    /// Targeted discard (Thoughtseize): strips our most valuable card pre-send
    /// (`choose_for_effect` ranks by `opp_card_value`).
    Discard,
    /// T1 Wasteland, fired at our first mana-producing nonbasic.
    Wasteland,
    /// T1 Swamp + Thoughtseize, T2 Wasteland.
    DiscardThenWasteland,
    /// T1 land + one-drop creature, then a Wasteland on each of T2 and T3.
    DorkWasteland,
}

impl HateKit {
    pub fn from_str_or_default(s: &str) -> HateKit {
        match s.trim().to_ascii_lowercase().as_str() {
            "counter" | "force" | "fow" => HateKit::Counter,
            "soft" | "softcounter" | "daze" => HateKit::SoftCounter,
            "discard" | "thoughtseize" | "ts" => HateKit::Discard,
            "wasteland" | "waste" => HateKit::Wasteland,
            "ts-waste" | "discard-wasteland" => HateKit::DiscardThenWasteland,
            "dork-waste" | "dork" => HateKit::DorkWasteland,
            _ => HateKit::Inert,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            HateKit::Inert => "inert",
            HateKit::Counter => "counter",
            HateKit::SoftCounter => "soft-counter",
            HateKit::Discard => "discard",
            HateKit::Wasteland => "wasteland",
            HateKit::DiscardThenWasteland => "ts-then-waste",
            HateKit::DorkWasteland => "dork+2waste",
        }
    }

    /// Does this kit proactively cast Thoughtseize on its own turn?
    fn discards(self) -> bool {
        matches!(self, HateKit::Discard | HateKit::DiscardThenWasteland)
    }

    /// Does this kit interact by countering our spells on the stack (vs a proactive strip)?
    fn counters(self) -> bool {
        matches!(self, HateKit::Counter | HateKit::SoftCounter)
    }
}

/// A parametrized fixed-hate opponent profile: `pieces` copies of the kit's
/// interaction in the opening hand, fired with probability `use_prob` per opportunity.
#[derive(Clone, Copy, Debug)]
pub struct HateProfile {
    pub kit: HateKit,
    /// Probability the opp fires its interaction at each opportunity (0 = inert, 1 = always).
    pub use_prob: f64,
    /// How many interaction pieces the opp holds in its opening hand (e.g. 2 Forces).
    pub pieces: u8,
}

impl HateProfile {
    pub fn new(kit: HateKit, use_prob: f64, pieces: u8) -> Self {
        HateProfile { kit, use_prob: use_prob.clamp(0.0, 1.0), pieces: pieces.max(1) }
    }

    /// The opp's rigged opening hand (catalog keys), or `None` for the inert kit (deal
    /// normally). Fodder is listed FIRST so the default Force-of-Will pitch
    /// (`propose_announcement` picks the first candidate) exiles a spare card, not a counter.
    pub fn fixed_hand(&self) -> Option<Vec<String>> {
        let p = self.pieces as usize;
        let repeat = |s: &str, n: usize| std::iter::repeat(s.to_string()).take(n);
        match self.kit {
            HateKit::Inert => None,
            HateKit::Counter => {
                // p blue pitch cards (fodder), then p Force of Will.
                let mut h: Vec<String> = repeat("Ponder", p).collect();
                h.extend(repeat(FORCE_OF_WILL, p));
                Some(h)
            }
            HateKit::SoftCounter => {
                let mut h = vec!["Island".to_string()];
                h.extend(repeat(DAZE, p));
                Some(h)
            }
            HateKit::Discard => {
                let mut h = vec!["Swamp".to_string()];
                h.extend(repeat(THOUGHTSEIZE, p));
                Some(h)
            }
            HateKit::Wasteland => Some(repeat(WASTELAND, p).collect()),
            HateKit::DiscardThenWasteland => {
                Some(vec!["Swamp".to_string(), THOUGHTSEIZE.to_string(), WASTELAND.to_string()])
            }
            HateKit::DorkWasteland => Some(vec![
                "Island".to_string(), DORK.to_string(), WASTELAND.to_string(), WASTELAND.to_string(),
            ]),
        }
    }

    /// The opp's library: 60 inert dead NON-LAND blanks — never decks within the (short)
    /// goldfish horizon and yields the opp no mana of its own.
    pub fn deck(&self) -> Vec<(String, i32, String)> {
        vec![(FILLER.to_string(), 60, "main".to_string())]
    }
}

/// The scripted hate opponent. Deploys its kit proactively on its own turn and/or
/// counters our payoff on ours, each gated by a `use_prob` Bernoulli roll.
pub struct HateBot {
    player_id: PlayerId,
    profile: HateProfile,
    rng: SmallRng,
    decisions: Vec<String>,
}

impl HateBot {
    pub fn new(player_id: PlayerId, profile: HateProfile) -> Self {
        HateBot { player_id, profile, rng: SmallRng::from_entropy(), decisions: Vec::new() }
    }

    fn dlog(&mut self, msg: impl Into<String>) {
        self.decisions.push(msg.into());
    }

    fn roll(&mut self) -> bool {
        self.rng.gen_bool(self.profile.use_prob)
    }

    /// True if the (our-owned) spell at `spell_id` is worth spending a counter on: our
    /// payoff itself, the pop-enabling 4th noncreature spell, or a spell we cast to counter
    /// one of the opp's own spells already on the stack (defend the counter-war).
    fn worth_countering(&self, state: &SimState, spell_id: ObjId) -> bool {
        let opp = self.player_id;
        let us = if opp == PlayerId::Us { PlayerId::Opp } else { PlayerId::Us };
        let key = state.objects.get(&spell_id).map(|c| c.catalog_key.as_str()).unwrap_or("");
        if key == DOOMSDAY || key == FANTASTICAR {
            return true;
        }
        // Defend our own interaction: a spell targeting one of the opp's stack objects.
        if let Some(sp) = state.objects.get(&spell_id).and_then(|c| c.spell()) {
            let opp_id = state.player_id(opp);
            if sp.chosen_targets.iter().any(|&t| {
                state.stack.iter().any(|&s| s == t) && state.stack_item_owner(t) == opp_id
            }) {
                return true;
            }
        }
        // The car pop's enabling 4th noncreature spell (car in play, three casts made).
        let car_out = state.permanents_of(us).any(|p| p.catalog_key == FANTASTICAR);
        car_out && state.noncreature_casts_this_turn(us) >= 3
    }

    fn is_named(&self, state: &SimState, a: &LegalAction, name: &str) -> bool {
        let id = match a {
            LegalAction::LandDrop(id) => *id,
            LegalAction::CastSpell { card_id, .. } => *card_id,
            LegalAction::ActivateAbility { source_id, .. } => *source_id,
            _ => return false,
        };
        state.objects.get(&id).map_or(false, |c| c.catalog_key == name)
    }

    fn cast_named(&self, state: &SimState, legal: &[LegalAction], name: &str) -> Option<LegalAction> {
        legal.iter().find(|a| matches!(a, LegalAction::CastSpell { .. }) && self.is_named(state, a, name)).cloned()
    }

    /// Our Wasteland target: an opposing nonbasic that taps for mana. A fetch is never
    /// worth it (it would be cracked in response), so with only fetches out we hold.
    fn wasteland_target(&self, state: &SimState) -> Option<ObjId> {
        let us = if self.player_id == PlayerId::Us { PlayerId::Opp } else { PlayerId::Us };
        state.permanents_of(us)
            .filter(|p| state.def_of(p.id).map_or(false, |d| {
                d.is_land() && !d.is_basic() && !d.mana_abilities().is_empty()
            }))
            // Prefer the land tapping for the most colours (a dual over a utility land).
            .max_by_key(|p| state.def_of(p.id).map_or(0, |d| {
                d.mana_abilities().iter().map(|m| m.produces.len()).max().unwrap_or(0)
            }))
            .map(|p| p.id)
    }

    /// Fire a battlefield Wasteland at `wasteland_target`, gated by `use_prob`.
    fn activate_wasteland(&mut self, state: &SimState, legal: &[LegalAction]) -> Option<LegalAction> {
        let a = legal.iter()
            .find(|a| matches!(a, LegalAction::ActivateAbility { .. }) && self.is_named(state, a, WASTELAND))?
            .clone();
        let target = self.wasteland_target(state)?;
        if !self.roll() {
            self.dlog(format!("T{}: hate holds Wasteland (use_prob)", state.current_turn));
            return None;
        }
        let name = state.objects.get(&target).map_or("?", |c| c.catalog_key.as_str());
        self.dlog(format!("T{}: hate Wastelands {}", state.current_turn, name));
        Some(a)
    }

    /// NAP: counter the topmost opposing worth-countering spell (gated by `use_prob`).
    fn react_counter(&mut self, state: &SimState, legal: &[LegalAction]) -> LegalAction {
        let who = self.player_id;
        let me = state.player_id(who);
        for idx in (0..state.stack.len()).rev() {
            let id = state.stack[idx];
            if state.stack_item_owner(id) == me {
                continue;
            }
            if !state.stack_item_is_counterable(id) {
                continue;
            }
            if !self.worth_countering(state, id) {
                break;
            }
            if !self.roll() {
                self.dlog(format!("T{}: hate holds fire (use_prob)", state.current_turn));
                break;
            }
            if let Some(a) = find_counter_in_legal(state, who, id, legal, &mut self.rng, false) {
                let name = if let LegalAction::CastSpell { card_id, .. } = &a {
                    state.objects.get(card_id).map_or("?", |c| c.catalog_key.as_str()).to_string()
                } else {
                    "?".to_string()
                };
                self.dlog(format!("T{}: hate counters with {}", state.current_turn, name));
                return a;
            }
            break;
        }
        LegalAction::Pass
    }
}

impl Strategy for HateBot {
    fn drain_decisions(&mut self) -> Vec<String> {
        std::mem::take(&mut self.decisions)
    }
    fn player_id(&self) -> PlayerId {
        self.player_id
    }
    fn declare_attackers(&mut self, _state: &SimState) -> Vec<(ObjId, Option<ObjId>)> {
        Vec::new()
    }
    fn declare_blockers(&mut self, _state: &SimState) -> Vec<(ObjId, ObjId)> {
        Vec::new()
    }
    fn take_mulligan(&mut self, _state: &SimState, _mulls: u32) -> bool {
        false
    }
    fn plan_gap(&self, _state: &SimState) -> TargetGap {
        TargetGap::default()
    }
    fn card_fills(&self, _card_id: ObjId, _gap: &TargetGap, _state: &SimState) -> f64 {
        0.0
    }

    fn choose_action(&mut self, state: &SimState, ap: PlayerId, legal: &[LegalAction]) -> LegalAction {
        let who = self.player_id;
        if self.profile.kit == HateKit::Inert {
            return LegalAction::Pass;
        }
        // Our turn (opp is NAP): counter our payoff on a non-empty stack; with an empty
        // stack, a Wasteland we already hold on the battlefield fires at our land.
        if who != ap {
            if state.stack.is_empty() {
                return self.activate_wasteland(state, legal).unwrap_or(LegalAction::Pass);
            }
            if self.profile.kit.counters() {
                return self.react_counter(state, legal);
            }
            return LegalAction::Pass;
        }
        // Opp's own turn: deploy the kit, only in a main phase with an empty stack.
        let in_main = matches!(
            state.current_phase,
            Some(TurnPosition::Phase(PhaseKind::PreCombatMain))
                | Some(TurnPosition::Phase(PhaseKind::PostCombatMain))
        );
        if !in_main || !state.stack.is_empty() {
            return LegalAction::Pass;
        }
        // 1) Land drop: a mana land before a Wasteland, so the kit's spells come down first.
        let drops: Vec<&LegalAction> =
            legal.iter().filter(|a| matches!(a, LegalAction::LandDrop(_))).collect();
        if let Some(a) = drops.iter().find(|a| !self.is_named(state, a, WASTELAND)).or(drops.first()) {
            return (*a).clone();
        }
        // 2) The kit's creature.
        if let Some(a) = self.cast_named(state, legal, DORK) {
            return a;
        }
        // 3) Thoughtseize at us (gated by use_prob).
        if self.profile.kit.discards() && self.cast_named(state, legal, THOUGHTSEIZE).is_some() {
            if self.roll() {
                self.dlog(format!("T{}: hate casts Thoughtseize", state.current_turn));
                return self.cast_named(state, legal, THOUGHTSEIZE).unwrap();
            }
            self.dlog(format!("T{}: hate holds Thoughtseize (use_prob)", state.current_turn));
        }
        // 4) Wasteland (gated by use_prob).
        if let Some(a) = self.activate_wasteland(state, legal) {
            return a;
        }
        LegalAction::Pass
    }

    /// Wasteland's target is `wasteland_target` (never a fetch); everything else defaults.
    fn choose_targets(&mut self, state: &SimState, _card_id: ObjId,
                      legal: &[ObjId], spec: &TargetSpec) -> Vec<ObjId> {
        if let Some(t) = self.wasteland_target(state) {
            if legal.contains(&t) {
                return vec![t];
            }
        }
        pick_targets(spec, legal, state)
    }

    /// Force of Will / Daze pay their free alternative cost when the printed mana can't be
    /// paid (mirrors the pilot's `announce`); Thoughtseize (no alt cost) casts normally.
    fn announce(&mut self, state: &SimState, card_id: ObjId, options: &AnnounceOptions) -> AnnounceChoice {
        let who = self.player_id;
        let alt_cost_index = if options.available_alt_costs.is_empty() {
            None
        } else {
            let mana_payable = state.def_of(card_id).map_or(false, |d| {
                !d.mana_cost().is_empty()
                    && state.potential_mana(who).can_pay(&parse_mana_cost(d.mana_cost()))
            });
            if mana_payable { None } else { Some(0) }
        };
        AnnounceChoice { chosen_mode: 0, alt_cost_index, chosen_x: 0 }
    }

    /// Casting Thoughtseize (Discard kit) at the opponent: strip their most important card —
    /// the payoff first, then their protection. (Any effect over our OWN cards falls back to
    /// the default first-choice; our Force pitch is paid via `propose_announcement`, not here.)
    fn choose_for_effect(&mut self, _effect_id: ObjId, choices: &[ObjId], state: &SimState) -> Option<ObjId> {
        if choices.is_empty() {
            return None;
        }
        let me = self.player_id;
        if choices.iter().all(|&id| state.objects.get(&id).map_or(false, |o| o.owner != me)) {
            return choices.iter().copied().max_by_key(|&id| {
                opp_card_value(state.objects.get(&id).map_or("", |o| o.catalog_key.as_str()))
            });
        }
        choices.first().copied()
    }
}

/// How much the hate opponent wants to strip a given card of OURS with Thoughtseize —
/// the payoff first (deny the wincon), then our protection, then combo enablers.
fn opp_card_value(name: &str) -> u8 {
    match name {
        DOOMSDAY => 8,
        FANTASTICAR => 7,
        FORCE_OF_WILL => 6,
        "Force of Negation" | "Misdirection" => 5,
        DAZE => 4,
        THOUGHTSEIZE => 3,
        "Dark Ritual" | "Lotus Petal" | "Lion's Eye Diamond" => 2,
        _ => 1,
    }
}
