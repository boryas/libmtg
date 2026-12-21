//! Deterministic Doomsday plans. The goal "cast Doomsday on turn t" is regressed through
//! object-bound steps — each requirement names the step that meets it, each step adds
//! its own requirements — until every open requirement is a fact of the state (a card in
//! hand, a land in play, the turn structure). The steps, sorted by turn and by their
//! within-turn rank, are the executable sequence; nothing is reconstructed afterwards.
//!
//! No unknown card ever enters a plan: the only drawn card is a Doomsday known to be on
//! top (tutored there, or there already). The forward side is the feasibility bound
//! [`acquirable_by`] / [`mana_bound`] that rejects a turn before regression starts.

use std::collections::HashMap;

use libmtg_engine::{Color, ObjId, PlayerId, SimState};

use super::recipe::{self, Spent};

const DOOMSDAY: &str = "Doomsday";
/// Regression nodes per target turn before a plan is declared out of reach.
const NODE_BUDGET: u32 = 50_000;

/// A land a step refers to: an object, or the land a fetch will find (bound when the
/// fetch resolves).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Land {
    Obj(ObjId),
    Fetched(ObjId),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    PlayLand(ObjId),
    /// Crack a fetch for a land that makes every colour the plan taps it for.
    CrackFetch { fetch: ObjId, colors: [Option<Color>; 2] },
    /// Tap a mana source (a land, or a Petal already in play) for one mana; `None` is
    /// whatever it makes.
    Tap { land: Land, color: Option<Color> },
    /// Cast a Petal; its mana is a `Tap` step of its own.
    CastPetal { id: ObjId, color: Option<Color> },
    CastRitual(ObjId),
    CastLed(ObjId),
    CastTutor(ObjId),
    /// A free cycler drawing the known top; `sacrifice` is the land it eats.
    Cycle { id: ObjId, sacrifice: Option<Land> },
    CastCantrip(ObjId),
    /// With the draw effect on the stack: hand discarded, three mana floated.
    CrackLed { id: ObjId, color: Color },
    CastDoomsday,
    /// The goal card of [`Goal::InHand`].
    Cast(ObjId),
}

impl Step {
    /// Execution order within a turn; the pool persists through the main phase, so
    /// mana is made before anything that spends it and rituals before the looks that
    /// may follow them.
    fn rank(self) -> u8 {
        match self {
            Step::PlayLand(_) => 0,
            Step::CrackFetch { .. } => 1,
            Step::CastPetal { .. } | Step::CastLed(_) => 2,
            Step::Tap { .. } => 3,
            Step::CastRitual(_) => 4,
            Step::CastTutor(_) => 5,
            Step::Cycle { .. } | Step::CastCantrip(_) => 6,
            Step::CrackLed { .. } => 7,
            Step::CastDoomsday | Step::Cast(_) => 8,
        }
    }
}

/// The executable plan: `steps` in order, each stamped with its turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub turn: u32,
    pub steps: Vec<(u32, Step)>,
}

/// What the plan casts: Doomsday, reached by tutors and looks as well as from hand, or a
/// named card that must already be in hand (nothing in a plan draws an unknown card).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Goal<'n> {
    Doomsday,
    /// Doomsday with the rest of the hand kept: no Lion's Eye Diamond is cracked.
    DoomsdayHolding,
    InHand(&'n str),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Role {
    Doomsday,
    Ritual { generic: u32 },
    Petal,
    Tutor { pip: Color },
    Led,
    Cycler { sacrifices: bool },
    /// One blue pip plus `generic`.
    Cantrip { generic: u32 },
    Land(LandInfo),
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct LandInfo {
    pub(super) black: bool,
    pub(super) blue: bool,
    /// Makes mana of some kind (a generic pip's worth) — Cavern of Souls.
    pub(super) any: bool,
    pub(super) enters_tapped: bool,
    pub(super) fetch: bool,
}

impl LandInfo {
    fn makes(&self, c: Option<Color>) -> bool {
        match c {
            None => self.any,
            Some(Color::Black) => self.black,
            Some(Color::Blue) => self.blue,
            Some(_) => false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct InPlay {
    id: ObjId,
    info: LandInfo,
    tapped: bool,
    /// Sacrificed when tapped (a Petal on the table): one use, ever.
    oneshot: bool,
}

/// What the state says, read once.
struct Facts<'a> {
    /// Lands the plan may not play before a turn: see [`plan_goal_holding`].
    held: Vec<(ObjId, u32)>,
    state: &'a SimState,
    who: PlayerId,
    now: u32,
    land_drop_now: bool,
    floating: Vec<Option<Color>>,
    hand: Vec<(ObjId, Role)>,
    in_play: Vec<InPlay>,
    led_in_play: Option<ObjId>,
    /// Depth of Doomsday in the known top (0 = next draw).
    known_top_dd: Option<u32>,
    dd_in_library: bool,
}

/// A card's definition in any zone: the materialized one on the battlefield, else the catalog's.
fn card_def(state: &SimState, id: ObjId) -> Option<&libmtg_engine::CardDef> {
    state.def_of(id).or_else(|| state.objects.get(&id).and_then(|o| state.catalog.get(&o.catalog_key)))
}

fn land_info(state: &SimState, who: PlayerId, def: &libmtg_engine::CardDef) -> LandInfo {
    let fetch = recipe::is_fetch(def);
    if fetch {
        LandInfo {
            black: recipe::fetch_reaches_color(state, who, def, Color::Black),
            blue: recipe::fetch_reaches_color(state, who, def, Color::Blue),
            any: recipe::fetch_finds(state, who, def, |d| !d.mana_abilities().is_empty()),
            enters_tapped: false,
            fetch: true,
        }
    } else {
        LandInfo {
            black: recipe::produces_color(def, Color::Black),
            blue: recipe::produces_color(def, Color::Blue),
            any: !def.mana_abilities().is_empty(),
            enters_tapped: def.enters_tapped(),
            fetch: false,
        }
    }
}

pub(super) fn role_of(state: &SimState, who: PlayerId, id: ObjId) -> Role {
    let Some(def) = card_def(state, id) else { return Role::Other };
    let name = state.objects.get(&id).map_or("", |o| o.catalog_key.as_str());
    if name == DOOMSDAY {
        return Role::Doomsday;
    }
    if def.is_land() {
        return Role::Land(land_info(state, who, def));
    }
    let zero = def.mana_cost().trim() == "0";
    if zero && recipe::oneshot_produces_color(def, Color::Black) && recipe::oneshot_produces_color(def, Color::Blue) {
        return Role::Petal;
    }
    if zero && def.mana_abilities().iter().any(|ma| ma.timing == libmtg_engine::ActivationTiming::Instant && ma.costs.requires_sac_self()) {
        return Role::Led;
    }
    if recipe::is_black_ritual(def) {
        return Role::Ritual { generic: recipe::ritual_generic_cost(def) as u32 };
    }
    if def.has_free_cycling_draw() {
        return Role::Cycler { sacrifices: def.cycling_sacrifice_filter().is_some() };
    }
    if let Some(filter) = def.library_top_tutor() {
        let finds_dd = state.library_of(who).any(|c| c.catalog_key == DOOMSDAY && libmtg_engine::obj_matches(filter, c.id, state));
        if let (true, Some(pip)) = (finds_dd, recipe::single_colored_pip(def.mana_cost())) {
            return Role::Tutor { pip };
        }
        return Role::Other;
    }
    if def.dig_shape().is_some() && (def.is_instant() || def.is_sorcery()) {
        let cost = def.mana_cost();
        let blue = cost.chars().filter(|&c| c == 'U').count();
        let other_colored = cost.chars().filter(|c| matches!(c, 'W' | 'B' | 'R' | 'G')).count();
        let generic: u32 = cost.chars().filter_map(|c| c.to_digit(10)).sum();
        if blue == 1 && other_colored == 0 {
            return Role::Cantrip { generic };
        }
    }
    Role::Other
}

impl<'a> Facts<'a> {
    /// The first turn the plan may play land `id`.
    fn held_until(&self, id: ObjId) -> u32 {
        self.held.iter().find(|h| h.0 == id).map_or(self.now, |h| h.1.max(self.now))
    }

    fn read(state: &'a SimState, who: PlayerId, spent: Spent) -> Facts<'a> {
        let now = (state.current_turn as u32).max(1);
        let pool = &state.player(who).pool;
        let mut floating = Vec::new();
        for _ in 0..(pool.b.max(0) as u32 + spent.floating_black) {
            floating.push(Some(Color::Black));
        }
        for _ in 0..pool.u.max(0) {
            floating.push(Some(Color::Blue));
        }
        for _ in 0..((pool.total - pool.b - pool.u).max(0) as u32 + spent.floating_other) {
            floating.push(None);
        }
        // A role depends on the card and the library, so one evaluation per name.
        let mut roles: HashMap<String, Role> = HashMap::new();
        let mut role = |state: &SimState, id: ObjId| -> Role {
            let name = state.objects.get(&id).map_or("", |o| o.catalog_key.as_str()).to_string();
            *roles.entry(name).or_insert_with(|| role_of(state, who, id))
        };
        let hand: Vec<(ObjId, Role)> = state.hand_of(who).map(|c| c.id).collect::<Vec<_>>().into_iter().map(|id| (id, role(state, id))).collect();
        let mut in_play = Vec::new();
        let mut led_in_play = None;
        let perms: Vec<(ObjId, bool)> = state.permanents_of(who).map(|p| (p.id, p.bf().is_some_and(|bf| bf.tapped))).collect();
        for (id, tapped) in perms {
            match role(state, id) {
                Role::Land(info) => in_play.push(InPlay { id, info, tapped, oneshot: false }),
                Role::Petal => in_play.push(InPlay { id, info: LandInfo { black: true, blue: true, any: true, enters_tapped: false, fetch: false }, tapped, oneshot: true }),
                Role::Led => led_in_play = Some(id),
                _ => {}
            }
        }
        Facts {
            held: Vec::new(),
            state,
            who,
            now,
            land_drop_now: state.player(who).lands_played_this_turn < 1 && !spent.land_drop_used,
            floating,
            hand,
            in_play,
            led_in_play,
            known_top_dd: recipe::payoff_known_depth(state, who),
            dd_in_library: state.library_of(who).any(|c| c.catalog_key == DOOMSDAY),
        }
    }

    fn has(&self, pred: impl Fn(Role) -> bool) -> bool {
        self.hand.iter().any(|&(_, r)| pred(r))
    }

    /// Earliest turn Doomsday can be in hand, ignoring mana.
    fn acquirable_by(&self) -> Option<u32> {
        if self.has(|r| r == Role::Doomsday) {
            return Some(self.now);
        }
        let look_now = self.has(|r| matches!(r, Role::Cycler { .. } | Role::Cantrip { .. }));
        if let Some(d) = self.known_top_dd {
            return Some(if d == 0 && look_now { self.now } else { self.now + d + 1 });
        }
        if self.dd_in_library && self.has(|r| matches!(r, Role::Tutor { .. })) {
            return Some(if look_now { self.now } else { self.now + 1 });
        }
        None
    }

    /// An upper bound on black mana available on turn `t` (the one colour Doomsday needs).
    fn black_bound(&self, t: u32) -> u32 {
        let drops = t - self.now + u32::from(self.land_drop_now);
        let black_lands_in_hand = self.hand.iter().filter(|(_, r)| matches!(r, Role::Land(i) if i.black)).count() as u32;
        let mut n = self.in_play.iter().filter(|p| p.info.black).count() as u32 + black_lands_in_hand.min(drops) + self.floating.iter().filter(|c| matches!(c, Some(Color::Black))).count() as u32;
        for &(_, r) in &self.hand {
            n += match r {
                Role::Petal => 1,
                Role::Ritual { .. } => 2,
                Role::Led => 3,
                _ => 0,
            };
        }
        if self.led_in_play.is_some() {
            n += 3;
        }
        n
    }

    /// An upper bound on mana units available on turn `t`.
    fn mana_bound(&self, t: u32) -> u32 {
        let drops = t - self.now + u32::from(self.land_drop_now);
        let lands_in_hand = self.hand.iter().filter(|(_, r)| matches!(r, Role::Land(_))).count() as u32;
        let mut n = self.in_play.len() as u32 + lands_in_hand.min(drops) + self.floating.len() as u32;
        for &(_, r) in &self.hand {
            n += match r {
                Role::Petal => 1,
                Role::Ritual { .. } => 2,
                Role::Led => 3,
                _ => 0,
            };
        }
        if self.led_in_play.is_some() {
            n += 3;
        }
        n
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Req {
    /// Doomsday in hand when it is cast on turn `t`.
    Payoff(u32),
    /// Doomsday known on top of the library during turn `t`.
    OnTop(u32),
    /// One mana of the colour (`None`: any) in the pool on turn `t`; `for_dd` marks
    /// Doomsday's own cost, the only mana LED can pay.
    Mana(Option<Color>, u32, bool),
    /// A land to sacrifice on turn `t` for the cycle step at `steps[idx]`.
    Sac(u32, usize),
    /// Not a requirement: a mana surplus that becomes spendable once the requirements
    /// pushed after it are met (a ritual's output cannot pay its own seed).
    Credit(Option<Color>, u32),
}

struct Search<'f, 'a> {
    f: &'f Facts<'a>,
    steps: Vec<(u32, Step)>,
    used: Vec<ObjId>,
    tapped: Vec<(Land, u32)>,
    sacrificed: Vec<(Land, u32)>,
    /// Lands the plan adds to play: (land, turn in play, enters tapped).
    added: Vec<(Land, u32, bool)>,
    land_drops: Vec<u32>,
    /// Spare mana (colour, turn, consumed).
    credits: Vec<(Option<Color>, u32, bool)>,
    fetch_colors: Vec<(ObjId, [Option<Color>; 2])>,
    /// Turns whose known top the plan relies on: no fetch may be cracked then.
    no_fetch: Vec<u32>,
    /// Turns on which Doomsday arrives off a draw effect the plan casts.
    draw_on_stack: Vec<u32>,
    led_turn: Option<u32>,
    nodes: u32,
    /// Undo logs: credits consumed, steps edited in place (index, previous).
    credit_log: Vec<usize>,
    step_log: Vec<(usize, Step)>,
}

/// Everything [`Search::attempt`] restores on failure: vector lengths and the two
/// scalars; `fetch_colors` entries are edited in place, so they are copied.
struct Mark {
    steps: usize,
    used: usize,
    tapped: usize,
    sacrificed: usize,
    added: usize,
    land_drops: usize,
    credits: usize,
    fetch_colors: Vec<(ObjId, [Option<Color>; 2])>,
    no_fetch: usize,
    draw_on_stack: usize,
    led_turn: Option<u32>,
    credit_log: usize,
    step_log: usize,
}

impl<'f, 'a> Search<'f, 'a> {
    fn new(f: &'f Facts<'a>) -> Self {
        Search {
            f,
            steps: Vec::new(),
            used: Vec::new(),
            tapped: Vec::new(),
            sacrificed: Vec::new(),
            added: Vec::new(),
            land_drops: Vec::new(),
            credits: f.floating.iter().map(|&c| (c, f.now, false)).collect(),
            fetch_colors: Vec::new(),
            no_fetch: Vec::new(),
            draw_on_stack: Vec::new(),
            led_turn: None,
            nodes: 0,
            credit_log: Vec::new(),
            step_log: Vec::new(),
        }
    }

    fn mark(&self) -> Mark {
        Mark {
            steps: self.steps.len(),
            used: self.used.len(),
            tapped: self.tapped.len(),
            sacrificed: self.sacrificed.len(),
            added: self.added.len(),
            land_drops: self.land_drops.len(),
            credits: self.credits.len(),
            fetch_colors: self.fetch_colors.clone(),
            no_fetch: self.no_fetch.len(),
            draw_on_stack: self.draw_on_stack.len(),
            led_turn: self.led_turn,
            credit_log: self.credit_log.len(),
            step_log: self.step_log.len(),
        }
    }

    fn restore(&mut self, m: Mark) {
        while self.step_log.len() > m.step_log {
            let (i, prev) = self.step_log.pop().unwrap();
            self.steps[i].1 = prev;
        }
        while self.credit_log.len() > m.credit_log {
            let i = self.credit_log.pop().unwrap();
            self.credits[i].2 = false;
        }
        self.steps.truncate(m.steps);
        self.used.truncate(m.used);
        self.tapped.truncate(m.tapped);
        self.sacrificed.truncate(m.sacrificed);
        self.added.truncate(m.added);
        self.land_drops.truncate(m.land_drops);
        self.credits.truncate(m.credits);
        self.fetch_colors = m.fetch_colors;
        self.no_fetch.truncate(m.no_fetch);
        self.draw_on_stack.truncate(m.draw_on_stack);
        self.led_turn = m.led_turn;
    }

    /// Edit a step in place, logged for undo.
    fn edit_step(&mut self, i: usize, step: Step) {
        self.step_log.push((i, self.steps[i].1));
        self.steps[i].1 = step;
    }

    fn unused(&self, id: ObjId) -> bool {
        !self.used.contains(&id)
    }

    fn hand(&self, pred: impl Fn(Role) -> bool) -> Vec<(ObjId, Role)> {
        self.f.hand.iter().copied().filter(|&(id, r)| pred(r) && self.unused(id)).collect()
    }

    /// Try `apply`; keep it if the rest of the search succeeds, else undo it.
    fn attempt(&mut self, open: &[Req], apply: impl FnOnce(&mut Self, &mut Vec<Req>)) -> bool {
        let m = self.mark();
        let mut open2 = open.to_vec();
        apply(self, &mut open2);
        if self.solve(open2) {
            true
        } else {
            self.restore(m);
            false
        }
    }

    fn solve(&mut self, mut open: Vec<Req>) -> bool {
        let Some(req) = open.pop() else { return true };
        self.nodes += 1;
        if self.nodes > NODE_BUDGET {
            return false;
        }
        match req {
            Req::Payoff(t) => self.payoff(t, &open),
            Req::OnTop(t) => self.on_top(t, &open),
            Req::Mana(c, t, for_dd) => self.mana(c, t, for_dd, &open),
            Req::Sac(t, idx) => self.sac(t, idx, &open),
            Req::Credit(c, t) => {
                self.credits.push((c, t, false));
                self.solve(open)
            }
        }
    }

    fn payoff(&mut self, t: u32, open: &[Req]) -> bool {
        if self.f.has(|r| r == Role::Doomsday) && self.led_turn != Some(t) {
            if self.attempt(open, |_, _| {}) {
                return true;
            }
        }
        if t > self.f.now && self.attempt(open, |_, o| o.push(Req::OnTop(t - 1))) {
            return true;
        }
        // Doomsday deeper in the known top arrives by draw steps alone; no shuffle until then.
        if let Some(d) = self.f.known_top_dd.filter(|&d| d >= 1 && t >= self.f.now + d + 1) {
            let turns: Vec<u32> = (self.f.now..=self.f.now + d).collect();
            if !turns.iter().any(|&u| self.fetch_cracked_on(u)) && self.attempt(open, |s, _| s.no_fetch.extend(turns)) {
                return true;
            }
        }
        for (id, role) in self.hand(|r| matches!(r, Role::Cycler { .. } | Role::Cantrip { .. })) {
            let ok = self.attempt(open, |s, o| {
                s.used.push(id);
                s.draw_on_stack.push(t);
                match role {
                    Role::Cycler { sacrifices } => {
                        s.steps.push((t, Step::Cycle { id, sacrifice: None }));
                        if sacrifices {
                            o.push(Req::Sac(t, s.steps.len() - 1));
                        }
                    }
                    Role::Cantrip { generic } => {
                        s.steps.push((t, Step::CastCantrip(id)));
                        for _ in 0..generic {
                            o.push(Req::Mana(None, t, false));
                        }
                        o.push(Req::Mana(Some(Color::Blue), t, false));
                    }
                    _ => unreachable!(),
                }
                o.push(Req::OnTop(t));
            });
            if ok {
                return true;
            }
        }
        false
    }

    fn on_top(&mut self, t: u32, open: &[Req]) -> bool {
        if self.f.known_top_dd == Some(0) && t == self.f.now && !self.fetch_cracked_on(t) {
            if self.attempt(open, |s, _| s.no_fetch.push(t)) {
                return true;
            }
        }
        if !self.f.dd_in_library {
            return false;
        }
        for (id, role) in self.hand(|r| matches!(r, Role::Tutor { .. })) {
            let Role::Tutor { pip } = role else { unreachable!() };
            let ok = self.attempt(open, |s, o| {
                s.used.push(id);
                s.steps.push((t, Step::CastTutor(id)));
                o.push(Req::Mana(Some(pip), t, false));
            });
            if ok {
                return true;
            }
        }
        false
    }

    fn fetch_cracked_on(&self, t: u32) -> bool {
        self.steps.iter().any(|&(st, s)| st == t && matches!(s, Step::CrackFetch { .. }))
    }

    /// Lands and Petals the plan can tap on turn `t`, with the turn they came into play
    /// and whether they entered tapped.
    fn sources_at(&self, t: u32) -> Vec<(Land, LandInfo, u32, bool, bool)> {
        let mut out = Vec::new();
        for p in &self.f.in_play {
            if p.info.fetch || (p.oneshot && !self.unused(p.id)) {
                continue;
            }
            // A land tapped now is back next turn; a tapped Petal is gone.
            if p.tapped && (t == self.f.now || p.oneshot) {
                continue;
            }
            out.push((Land::Obj(p.id), p.info, self.f.now, false, p.oneshot));
        }
        for &(land, since, enters_tapped) in &self.added {
            out.push((land, self.added_info(land), since, enters_tapped, false));
        }
        out.retain(|&(land, _, since, enters_tapped, _)| {
            let online = if enters_tapped { since < t } else { since <= t };
            online && !self.tapped.contains(&(land, t)) && !self.sacrificed.iter().any(|&(l, st)| l == land && st < t)
        });
        out
    }

    fn added_info(&self, land: Land) -> LandInfo {
        match land {
            Land::Obj(id) => match self.f.hand.iter().find(|&&(h, _)| h == id).map(|&(_, r)| r) {
                Some(Role::Land(i)) => i,
                _ => LandInfo { black: false, blue: false, any: false, enters_tapped: false, fetch: false },
            },
            Land::Fetched(f) => {
                let def = card_def(self.f.state, f).expect("fetch def");
                let mut i = land_info(self.f.state, self.f.who, def);
                i.fetch = false;
                i
            }
        }
    }

    fn land_drop_free(&self, t: u32) -> bool {
        t >= self.f.now && !self.land_drops.contains(&t) && (t > self.f.now || self.f.land_drop_now)
    }

    /// A fetch's target must make every colour the plan taps it for.
    fn fetch_can_add(&self, fetch: ObjId, c: Option<Color>) -> Option<[Option<Color>; 2]> {
        let mut colors = self.fetch_colors.iter().find(|&&(f, _)| f == fetch).map_or([None, None], |&(_, cs)| cs);
        if let Some(col) = c {
            if !colors.contains(&Some(col)) {
                let slot = colors.iter().position(|x| x.is_none())?;
                colors[slot] = Some(col);
            }
        }
        let def = card_def(self.f.state, fetch)?;
        let want: Vec<Color> = colors.iter().flatten().copied().collect();
        // The target is tapped the turn it arrives, so it must enter untapped.
        let ok = recipe::fetch_finds(self.f.state, self.f.who, def, |d| {
            !d.enters_tapped() && !d.mana_abilities().is_empty() && want.iter().all(|&w| recipe::produces_color(d, w))
        });
        ok.then_some(colors)
    }

    fn set_fetch_colors(&mut self, fetch: ObjId, colors: [Option<Color>; 2]) {
        match self.fetch_colors.iter_mut().find(|(f, _)| *f == fetch) {
            Some(e) => e.1 = colors,
            None => self.fetch_colors.push((fetch, colors)),
        }
        for i in 0..self.steps.len() {
            if let Step::CrackFetch { fetch: f, .. } = self.steps[i].1 {
                if f == fetch {
                    self.edit_step(i, Step::CrackFetch { fetch, colors });
                }
            }
        }
    }

    fn mana(&mut self, c: Option<Color>, t: u32, for_dd: bool, open: &[Req]) -> bool {
        // Spare mana already floating on that turn.
        if let Some(i) = self.credits.iter().position(|&(cc, ct, used)| !used && ct == t && (c.is_none() || cc == c)) {
            if self.attempt(open, |s, _| {
                s.credits[i].2 = true;
                s.credit_log.push(i);
            }) {
                return true;
            }
        }
        // Tap a source already in play, or one the plan has added.
        for (land, info, _, _, oneshot) in self.sources_at(t) {
            if !info.makes(c) {
                continue;
            }
            if let Land::Fetched(f) = land {
                if self.fetch_can_add(f, c).is_none() {
                    continue;
                }
            }
            let ok = self.attempt(open, |s, _| {
                if let Land::Fetched(f) = land {
                    let cs = s.fetch_can_add(f, c).expect("checked");
                    s.set_fetch_colors(f, cs);
                }
                s.tapped.push((land, t));
                if oneshot {
                    if let Land::Obj(id) = land {
                        s.used.push(id);
                    }
                }
                s.steps.push((t, Step::Tap { land, color: c.or(tap_color(info)) }));
            });
            if ok {
                return true;
            }
        }
        // Play a land from hand (then tap it, or crack it and tap what it finds).
        for (id, role) in self.hand(|r| matches!(r, Role::Land(_))) {
            let Role::Land(info) = role else { unreachable!() };
            if !info.makes(c) {
                continue;
            }
            let from = self.f.held_until(id);
            let turns: Vec<u32> = if info.enters_tapped { (from..t).collect() } else { (from..=t).collect() };
            for pt in turns {
                if !self.land_drop_free(pt) || (info.fetch && self.no_fetch.contains(&pt)) {
                    continue;
                }
                let fetch_colors = if info.fetch { self.fetch_can_add(id, c) } else { None };
                if info.fetch && fetch_colors.is_none() {
                    continue;
                }
                let ok = self.attempt(open, |s, _| {
                    s.used.push(id);
                    s.land_drops.push(pt);
                    s.steps.push((pt, Step::PlayLand(id)));
                    if info.fetch {
                        let cs = fetch_colors.expect("checked");
                        s.fetch_colors.push((id, cs));
                        s.steps.push((pt, Step::CrackFetch { fetch: id, colors: cs }));
                        s.added.push((Land::Fetched(id), pt, false));
                        s.tapped.push((Land::Fetched(id), t));
                        s.steps.push((t, Step::Tap { land: Land::Fetched(id), color: c.or(Some(Color::Black)) }));
                    } else {
                        s.added.push((Land::Obj(id), pt, info.enters_tapped));
                        s.tapped.push((Land::Obj(id), t));
                        s.steps.push((t, Step::Tap { land: Land::Obj(id), color: c.or(tap_color(info)) }));
                    }
                });
                if ok {
                    return true;
                }
            }
        }
        // Crack a fetch already in play.
        let fetches: Vec<ObjId> = self.f.in_play.iter().filter(|p| p.info.fetch && !p.tapped && p.info.makes(c) && self.unused(p.id)).map(|p| p.id).collect();
        for id in fetches {
            for ct in self.f.now..=t {
                if self.no_fetch.contains(&ct) {
                    continue;
                }
                let Some(cs) = self.fetch_can_add(id, c) else { continue };
                let ok = self.attempt(open, |s, _| {
                    s.used.push(id);
                    s.fetch_colors.push((id, cs));
                    s.steps.push((ct, Step::CrackFetch { fetch: id, colors: cs }));
                    s.added.push((Land::Fetched(id), ct, false));
                    s.tapped.push((Land::Fetched(id), t));
                    s.steps.push((t, Step::Tap { land: Land::Fetched(id), color: c.or(Some(Color::Black)) }));
                });
                if ok {
                    return true;
                }
            }
        }
        // Lotus Petal from hand.
        for (id, _) in self.hand(|r| r == Role::Petal) {
            let ok = self.attempt(open, |s, _| {
                s.used.push(id);
                s.steps.push((t, Step::CastPetal { id, color: c.or(Some(Color::Black)) }));
                s.steps.push((t, Step::Tap { land: Land::Obj(id), color: c.or(Some(Color::Black)) }));
            });
            if ok {
                return true;
            }
        }
        // A ritual: its seed and generic pips become requirements, its surplus credits.
        if matches!(c, None | Some(Color::Black)) {
            for (id, role) in self.hand(|r| matches!(r, Role::Ritual { .. })) {
                let Role::Ritual { generic } = role else { unreachable!() };
                let ok = self.attempt(open, |s, o| {
                    s.used.push(id);
                    s.steps.push((t, Step::CastRitual(id)));
                    // The surplus is credited once the seed is paid (see `Req::Credit`).
                    o.push(Req::Credit(Some(Color::Black), t));
                    o.push(Req::Credit(Some(Color::Black), t));
                    for _ in 0..generic {
                        o.push(Req::Mana(None, t, false));
                    }
                    o.push(Req::Mana(Some(Color::Black), t, false));
                });
                if ok {
                    return true;
                }
            }
        }
        // LED, cracked with the draw effect on the stack: only Doomsday's own cost, and
        // only when Doomsday arrives off that draw (the hand is gone afterwards).
        if for_dd && self.led_turn.is_none() && self.draw_on_stack.contains(&t) && matches!(c, None | Some(Color::Black)) {
            let mut leds: Vec<(ObjId, bool)> = self.hand(|r| r == Role::Led).into_iter().map(|(id, _)| (id, true)).collect();
            if let Some(id) = self.f.led_in_play.filter(|&id| self.unused(id)) {
                leds.push((id, false));
            }
            for (id, from_hand) in leds {
                let ok = self.attempt(open, |s, _| {
                    s.used.push(id);
                    s.led_turn = Some(t);
                    if from_hand {
                        s.steps.push((t, Step::CastLed(id)));
                    }
                    s.steps.push((t, Step::CrackLed { id, color: Color::Black }));
                    s.credits.push((Some(Color::Black), t, false));
                    s.credits.push((Some(Color::Black), t, false));
                });
                if ok {
                    return true;
                }
            }
        }
        false
    }

    fn sac(&mut self, t: u32, idx: usize, open: &[Req]) -> bool {
        let mut candidates: Vec<Land> = Vec::new();
        for p in &self.f.in_play {
            if !p.oneshot && !p.info.fetch {
                candidates.push(Land::Obj(p.id));
            }
        }
        for &(land, since, _) in &self.added {
            if since <= t {
                candidates.push(land);
            }
        }
        for land in candidates {
            if self.sacrificed.iter().any(|&(l, _)| l == land) || self.tapped.iter().any(|&(l, tt)| l == land && tt > t) {
                continue;
            }
            let ok = self.attempt(open, |s, _| {
                s.sacrificed.push((land, t));
                if let Step::Cycle { id, .. } = s.steps[idx].1 {
                    s.edit_step(idx, Step::Cycle { id, sacrifice: Some(land) });
                }
            });
            if ok {
                return true;
            }
        }
        // A land from hand, played for the purpose (it can still be tapped first).
        for (id, role) in self.hand(|r| matches!(r, Role::Land(_))) {
            let Role::Land(info) = role else { unreachable!() };
            for pt in self.f.held_until(id)..=t {
                if !self.land_drop_free(pt) || (info.fetch && self.no_fetch.contains(&pt)) {
                    continue;
                }
                let ok = self.attempt(open, |s, _| {
                    s.used.push(id);
                    s.land_drops.push(pt);
                    s.steps.push((pt, Step::PlayLand(id)));
                    let land = if info.fetch {
                        let cs = s.fetch_can_add(id, None).unwrap_or([None, None]);
                        s.fetch_colors.push((id, cs));
                        s.steps.push((pt, Step::CrackFetch { fetch: id, colors: cs }));
                        s.added.push((Land::Fetched(id), pt, false));
                        Land::Fetched(id)
                    } else {
                        s.added.push((Land::Obj(id), pt, info.enters_tapped));
                        Land::Obj(id)
                    };
                    s.sacrificed.push((land, t));
                    if let Step::Cycle { id, .. } = s.steps[idx].1 {
                        s.edit_step(idx, Step::Cycle { id, sacrifice: Some(land) });
                    }
                });
                if ok {
                    return true;
                }
            }
        }
        false
    }
}

fn tap_color(info: LandInfo) -> Option<Color> {
    if info.black {
        Some(Color::Black)
    } else if info.blue {
        Some(Color::Blue)
    } else {
        None
    }
}

/// The earliest plan casting `goal` by `max_turn`, after `spent` (see
/// [`recipe::Spent`]) has been charged to this turn.
pub fn plan_goal(state: &SimState, who: PlayerId, spent: Spent, max_turn: u32, goal: Goal) -> Option<Plan> {
    plan_goal_holding(state, who, spent, max_turn, goal, &[])
}

/// [`plan_goal`] where each land of `held` is not played before its turn.
pub fn plan_goal_holding(state: &SimState, who: PlayerId, spent: Spent, max_turn: u32, goal: Goal, held: &[(ObjId, u32)]) -> Option<Plan> {
    let mut f = Facts::read(state, who, spent);
    f.held = held.to_vec();
    if goal == Goal::DoomsdayHolding {
        f.hand.iter_mut().filter(|(_, r)| *r == Role::Led).for_each(|(_, r)| *r = Role::Other);
        f.led_in_play = None;
    }
    if std::env::var_os("PLAN_DEBUG").is_some() {
        let hand: Vec<String> = f.hand.iter().map(|&(id, r)| format!("{}={:?}", state.objects.get(&id).map_or("?", |o| o.catalog_key.as_str()), r)).collect();
        eprintln!("facts: now={} drop={} floating={:?} in_play={} known_top={:?} dd_lib={} acquirable={:?} bound(now)={} hand=[{}]", f.now, f.land_drop_now, f.floating, f.in_play.len(), f.known_top_dd, f.dd_in_library, f.acquirable_by(), f.mana_bound(f.now), hand.join(", "));
    }
    // The goal step and the mana it needs: (black pips, other pips, open requirements).
    let (first, card, pips): (u32, Option<ObjId>, Vec<Option<Color>>) = match goal {
        Goal::Doomsday | Goal::DoomsdayHolding => (f.acquirable_by()?, None, vec![Some(Color::Black); 3]),
        Goal::InHand(name) => {
            let id = state.hand_of(who).find(|c| c.catalog_key == name)?.id;
            let cost = card_def(state, id)?.mana_cost();
            let mut pips = Vec::new();
            for ch in cost.chars() {
                match ch {
                    'B' => pips.push(Some(Color::Black)),
                    'U' => pips.push(Some(Color::Blue)),
                    'W' => pips.push(Some(Color::White)),
                    'R' => pips.push(Some(Color::Red)),
                    'G' => pips.push(Some(Color::Green)),
                    d if d.is_ascii_digit() => pips.extend(std::iter::repeat(None).take(d.to_digit(10).unwrap() as usize)),
                    _ => {}
                }
            }
            (f.now, Some(id), pips)
        }
    };
    let black = pips.iter().filter(|c| **c == Some(Color::Black)).count() as u32;
    for t in first.max(f.now)..=max_turn {
        if f.mana_bound(t) < pips.len() as u32 || f.black_bound(t) < black {
            continue;
        }
        let mut s = Search::new(&f);
        let mut open = Vec::new();
        match card {
            None => {
                s.steps.push((t, Step::CastDoomsday));
                open.extend(pips.iter().map(|&c| Req::Mana(c, t, true)));
                open.push(Req::Payoff(t));
            }
            Some(id) => {
                s.used.push(id);
                s.steps.push((t, Step::Cast(id)));
                open.extend(pips.iter().map(|&c| Req::Mana(c, t, false)));
            }
        }
        if s.solve(open) {
            let mut steps = s.steps;
            steps.sort_by_key(|&(turn, step)| (turn, step.rank()));
            return Some(Plan { turn: t, steps });
        }
    }
    None
}

/// [`plan_goal`] for Doomsday.
pub fn plan_spent(state: &SimState, who: PlayerId, spent: Spent, max_turn: u32) -> Option<Plan> {
    plan_goal(state, who, spent, max_turn, Goal::Doomsday)
}

/// The earliest plan casting Doomsday by `max_turn` from the state as it stands.
pub fn plan(state: &SimState, who: PlayerId, max_turn: u32) -> Option<Plan> {
    plan_spent(state, who, Spent::default(), max_turn)
}

/// The plan for `goal` from an opening `hand` of `deck` (library = deck minus hand), rendered.
pub fn plan_for_hand(deck: &[(String, i32, String)], hand: &[String], max_turn: u32, goal: Goal) -> String {
    let catalog = libmtg_engine::build_catalog();
    let library = super::oracle::library_for(deck, hand);
    let mut state = SimState::new(libmtg_engine::PlayerState::new("us"), libmtg_engine::PlayerState::new("opp"));
    for n in hand.iter().chain(library.iter()) {
        if let Some(d) = catalog.get(n) {
            state.catalog.entry(n.clone()).or_insert_with(|| d.clone());
        }
    }
    for n in hand {
        state.place_card(PlayerId::Us, n, libmtg_engine::Zone::Hand { known: false });
    }
    for n in &library {
        state.place_card(PlayerId::Us, n, libmtg_engine::Zone::Library);
    }
    match plan_goal(&state, PlayerId::Us, Spent::default(), max_turn, goal) {
        Some(p) => format!("T{} plan:\n{}", p.turn, p.render(&state)),
        None => "no plan".to_string(),
    }
}

impl Plan {
    /// The hand cards the plan consumes: a keep holding them (and anything else) is
    /// guaranteed. Doomsday counts when it is in hand and no step draws it.
    pub fn hand_cards(&self, state: &SimState, who: PlayerId) -> Vec<ObjId> {
        let in_hand = |id: ObjId| state.hand_of(who).any(|c| c.id == id);
        let mut used: Vec<ObjId> = Vec::new();
        let mut push = |id: ObjId| {
            if in_hand(id) && !used.contains(&id) {
                used.push(id);
            }
        };
        let mut draws = false;
        for &(_, step) in &self.steps {
            match step {
                Step::PlayLand(id) | Step::CastPetal { id, .. } | Step::CastRitual(id) | Step::CastLed(id) | Step::CastCantrip(id) | Step::CrackLed { id, .. } | Step::Cast(id) => push(id),
                Step::CastTutor(id) => {
                    draws = true;
                    push(id);
                }
                Step::Cycle { id, .. } => {
                    draws = true;
                    push(id);
                }
                Step::Tap { land: Land::Obj(id), .. } => push(id),
                Step::Tap { .. } | Step::CrackFetch { .. } | Step::CastDoomsday => {}
            }
        }
        if !draws {
            if let Some(dd) = state.hand_of(who).find(|c| c.catalog_key == DOOMSDAY).map(|c| c.id) {
                push(dd);
            }
        }
        used
    }

    /// One line per step, card names in place of ids.
    pub fn render(&self, state: &SimState) -> String {
        let name = |id: ObjId| state.objects.get(&id).map_or("?", |o| o.catalog_key.as_str()).to_string();
        let land = |l: Land| match l {
            Land::Obj(id) => name(id),
            Land::Fetched(f) => format!("<{} target>", name(f)),
        };
        let col = |c: Option<Color>| c.map_or("any".to_string(), |c| format!("{c:?}"));
        self.steps
            .iter()
            .map(|&(t, s)| {
                let body = match s {
                    Step::PlayLand(id) => format!("play {}", name(id)),
                    Step::CrackFetch { fetch, colors } => format!("crack {} for {}", name(fetch), colors.iter().flatten().map(|c| format!("{c:?}")).collect::<Vec<_>>().join("+")),
                    Step::Tap { land: l, color } => format!("tap {} for {}", land(l), col(color)),
                    Step::CastPetal { id, color } => format!("cast {} ({})", name(id), col(color)),
                    Step::CastRitual(id) | Step::CastLed(id) | Step::CastTutor(id) | Step::CastCantrip(id) | Step::Cast(id) => format!("cast {}", name(id)),
                    Step::Cycle { id, sacrifice } => format!("cycle {}{}", name(id), sacrifice.map_or(String::new(), |l| format!(" sacrificing {}", land(l)))),
                    Step::CrackLed { id, color } => format!("crack {} for {:?} (draw on the stack)", name(id), color),
                    Step::CastDoomsday => "cast Doomsday".to_string(),
                };
                format!("T{t}: {body}")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}
