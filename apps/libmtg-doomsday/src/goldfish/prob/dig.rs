//! The value of one named line of play: the moves are given, the cards they reveal are
//! expanded as in [`Prob`], and only what a look itself asks (Ponder's order or shuffle,
//! Brainstorm's put-back) is still chosen for the best. Once the moves run out the
//! remaining draw steps are taken and the planner casts Doomsday if it can.

use std::collections::HashMap;

use libmtg_engine::{CardDef, Color, ObjId, PlayerId, PlayerState, SimState, Zone};
use serde::{Deserialize, Serialize};

use super::{Pay, Prob};
use crate::goldfish::oracle::library_for;
use crate::goldfish::plan::{self, Goal};
use crate::goldfish::recipe;

/// What counts as getting there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Hit {
    /// Doomsday is castable by the cutoff.
    Cast,
    /// [`Hit::Cast`] with protection usable that turn, or a discard spell cast on the way.
    Protected,
    /// [`Hit::Cast`] without cracking Lion's Eye Diamond or putting back any of these
    /// cards: protection the opening hand already has.
    Holding(Vec<String>),
    /// One of these cards has been drawn.
    Find(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", tag = "do", content = "card")]
pub enum Step {
    Land(String),
    Crack(String),
    /// Cast or cycle a look, or cast a discard spell. A card no longer in hand (put back
    /// by a Brainstorm) or that cannot be paid for is passed over.
    Cast(String),
    Pass,
}

pub struct Question<'a> {
    pub catalog: &'a HashMap<String, CardDef>,
    pub deck: &'a [(String, i32, String)],
    pub hand: &'a [String],
    pub cutoff: u32,
    pub on_play: bool,
    pub hit: Hit,
}

#[derive(Debug, Clone, Serialize)]
pub struct Answer {
    pub p: f64,
    /// The search stopped at its budget and `p` is a lower bound.
    pub at_least: bool,
}

/// A card that dies in the library: neither mana, look, protection nor blue.
const INERT: &str = "Orcish Bowmasters";

impl Question<'_> {
    /// Protection that works from the opening hand whatever the line draws or casts: Daze
    /// with an Island to bounce, or a pitch card and a blue card no line spends.
    pub fn secured(&self) -> Option<Vec<String>> {
        let p = self.prob(&library_for(self.deck, self.hand));
        let part = |id: ObjId| p.def(id).and_then(|d| recipe::defence_class(p.name(id), d));
        let find = |want: &str, not: Option<ObjId>| p.hand.iter().copied().find(|&id| Some(id) != not && part(id) == Some(want) && !p.facts(id).look());
        let name = |id: ObjId| p.name(id).to_string();
        if let Some(daze) = find("daze", None).filter(|_| recipe::island_access_count(&p.state, PlayerId::Us) > 0) {
            return Some(vec![name(daze)]);
        }
        let pitch = find("pitch", None)?;
        let fodder = find("blue", Some(pitch)).or_else(|| find("daze", None)).or_else(|| find("pitch", Some(pitch)))?;
        Some(vec![name(pitch), name(fodder)])
    }

    fn prob(&self, library: &[String]) -> Prob {
        Prob::for_hit(self.catalog, self.hand, library, self.cutoff, self.hit.clone())
    }

    fn strips(&self, name: &str) -> bool {
        recipe::defence_class(name, &self.catalog[name]) == Some("strip")
    }

    /// Scores lines of this hand, with the library's copies of `ignore` counted as blanks.
    pub fn scorer(&self, ignore: &[String]) -> Scorer {
        let library: Vec<String> = library_for(self.deck, self.hand)
            .into_iter()
            .map(|c| if ignore.contains(&c) { INERT.to_string() } else { c })
            .collect();
        let hit = match self.secured() {
            Some(held) if self.hit == Hit::Protected => Hit::Holding(held),
            _ => self.hit.clone(),
        };
        Scorer { prob: Prob::for_hit(self.catalog, self.hand, &library, self.cutoff, hit), on_play: self.on_play }
    }

    /// Per step, why it cannot be done when every card drawn is a blank.
    pub fn problems(&self, line: &[Step]) -> Vec<Option<String>> {
        let mut p = self.prob(&library_for(self.deck, self.hand));
        p.line = Some(Vec::new());
        p.try_line(line)
    }

    /// Library cards that, drawn alone, complete the hand before any look is taken.
    pub fn outs(&self) -> Vec<(String, u32)> {
        let library = library_for(self.deck, self.hand);
        let mut st = SimState::new(PlayerState::new("us"), PlayerState::new("opp"));
        for n in self.hand.iter().chain(&library) {
            st.catalog.entry(n.clone()).or_insert_with(|| self.catalog[n].clone());
        }
        for n in self.hand {
            st.place_card(PlayerId::Us, n, Zone::Hand { known: false });
        }
        let mut seen: Vec<(String, ObjId, u32)> = Vec::new();
        for n in &library {
            let id = st.place_card(PlayerId::Us, n, Zone::Library);
            match seen.iter_mut().find(|(s, _, _)| s == n) {
                Some(e) => e.2 += 1,
                None => seen.push((n.clone(), id, 1)),
            }
        }
        st.current_turn = 1;
        seen.into_iter()
            .filter(|&(_, id, _)| {
                st.rezone(id, Zone::Hand { known: false });
                let hit = satisfied(&st, &self.hit, self.cutoff);
                st.rezone(id, Zone::Library);
                hit
            })
            .map(|(n, _, k)| (n, k))
            .collect()
    }

    /// The plan if the hand already has one, rendered.
    pub fn guaranteed(&self) -> Option<String> {
        let library = library_for(self.deck, self.hand);
        let p = self.prob(&library);
        if !satisfied(&p.state, &self.hit, self.cutoff) {
            return None;
        }
        plan::plan(&p.state, PlayerId::Us, self.cutoff).map(|pl| pl.render(&p.state))
    }

    /// Cards a line can look with or strip with, and lands, in hand.
    pub fn playable(&self) -> Vec<(String, &'static str)> {
        let p = self.prob(&library_for(self.deck, self.hand));
        let mut out: Vec<(String, &'static str)> = Vec::new();
        for (&id, n) in p.hand.iter().zip(self.hand) {
            let f = p.facts(id);
            let kind = if f.is_land && f.any_mana {
                if f.fetch { "fetch" } else { "land" }
            } else if f.free_cycle {
                "cycle"
            } else if f.look() || p.is_strip(id) {
                "cast"
            } else {
                continue;
            };
            out.push((n.clone(), kind));
        }
        out
    }

    /// Lines worth scoring: each land on turn 1, the looks in every order split over the
    /// turns, a second land first when turn 2 casts something. A line that another one
    /// merely extends is left out: the extra look is only taken once the hand has failed.
    /// The lines that look most on turn 1 come first.
    pub fn lines(&self) -> Vec<Vec<Step>> {
        let playable = self.playable();
        let mut lands: Vec<(String, &str)> = Vec::new();
        let mut looks: Vec<String> = Vec::new();
        let strips_help = self.hit == Hit::Protected && self.secured().is_none();
        for (n, kind) in playable {
            match kind {
                "land" | "fetch" => {
                    if !lands.iter().any(|(l, _)| *l == n) || self.hand.iter().filter(|h| **h == n).count() > lands.iter().filter(|(l, _)| *l == n).count() {
                        lands.push((n, kind));
                    }
                }
                _ => {
                    if !self.strips(&n) || strips_help {
                        looks.push(n);
                    }
                }
            }
        }
        let play = |l: &(String, &str)| {
            let mut v = vec![Step::Land(l.0.clone())];
            if l.1 == "fetch" {
                v.push(Step::Crack(l.0.clone()));
            }
            v
        };
        let mut raw: Vec<Vec<Step>> = Vec::new();
        let firsts: Vec<Option<usize>> = if lands.is_empty() { vec![None] } else { (0..lands.len()).map(Some).collect() };
        for &first in &firsts {
            for order in orders(&looks) {
                for split in 0..=order.len() {
                    if self.cutoff == 1 && split < order.len() {
                        continue;
                    }
                    // A discard spell on the last turn is the planner's to fit in.
                    let last = if self.cutoff == 1 { &order[..] } else { &order[split..] };
                    if last.iter().any(|n| self.strips(n)) {
                        continue;
                    }
                    let head: Vec<Step> = first.map_or(Vec::new(), |i| play(&lands[i]));
                    let (now, later) = order.split_at(split);
                    let mut line = head;
                    line.extend(now.iter().cloned().map(Step::Cast));
                    if later.is_empty() {
                        raw.push(line);
                        continue;
                    }
                    line.push(Step::Pass);
                    let seconds = (0..lands.len()).filter(|&i| Some(i) != first);
                    for second in std::iter::once(None).chain(seconds.map(Some)) {
                        let mut l = line.clone();
                        l.extend(second.map_or(Vec::new(), |i| play(&lands[i])));
                        l.extend(later.iter().cloned().map(Step::Cast));
                        raw.push(l);
                    }
                }
            }
        }
        let mut probe = self.prob(&library_for(self.deck, self.hand));
        probe.line = Some(Vec::new());
        let mut lines: Vec<Vec<Step>> = Vec::new();
        for l in raw {
            if !lines.contains(&l) && probe.try_line(&l).iter().all(Option::is_none) {
                lines.push(l);
            }
        }
        let all = lines.clone();
        lines.retain(|l| !all.iter().any(|m| m.len() > l.len() && m.starts_with(l)));
        let early = |l: &Vec<Step>| l.iter().take_while(|s| **s != Step::Pass).filter(|s| matches!(s, Step::Cast(_))).count();
        lines.sort_by_key(|l| (std::cmp::Reverse(early(l)), l.len()));
        lines
    }
}

/// One hand's evaluator, kept between lines: what the planner says of a position does not
/// depend on the line that reached it.
pub struct Scorer {
    prob: Prob,
    on_play: bool,
}

impl Scorer {
    /// P(hit) of `line`, giving up past `budget` positions (0: never).
    pub fn score(&mut self, line: &[Step], budget: u64) -> Answer {
        let p = &mut self.prob;
        p.memo.clear();
        p.nodes = 0;
        p.det_checks = 0;
        p.budget = budget;
        p.over_budget = false;
        p.line = Some(line.to_vec());
        let v = p.p_cast(self.on_play);
        Answer { p: v, at_least: p.over_budget }
    }
}

/// Every order of every sub-multiset of `cards`, the empty one included.
fn orders(cards: &[String]) -> Vec<Vec<String>> {
    let mut out = vec![Vec::new()];
    for (i, c) in cards.iter().enumerate() {
        if cards[..i].contains(c) {
            continue;
        }
        let mut rest = cards.to_vec();
        rest.remove(i);
        for mut o in orders(&rest) {
            o.insert(0, c.clone());
            out.push(o);
        }
    }
    out
}

fn satisfied(state: &SimState, hit: &Hit, cutoff: u32) -> bool {
    match hit {
        Hit::Protected => recipe::deterministic_protected_cast(state, PlayerId::Us, cutoff).is_some(),
        _ => recipe::deterministic_cast_turn(state, PlayerId::Us, cutoff).is_some(),
    }
}

impl Prob {
    pub(super) fn leaf_hits(&self) -> bool {
        let goal = match &self.hit {
            Hit::Find(_) => return self.hand.iter().any(|id| self.wanted.contains(id)),
            Hit::Protected if !self.stripped => {
                return recipe::deterministic_protected_cast_spent(&self.state, self.who, self.spent, self.cutoff).is_some();
            }
            Hit::Holding(_) => Goal::DoomsdayHolding,
            _ => Goal::Doomsday,
        };
        plan::plan_goal(&self.state, self.who, self.spent, self.cutoff, goal).is_some()
    }

    /// Ways to pay a look. On a line the lands are played by its own steps, and a Petal
    /// pays only when no land can.
    pub(super) fn payments(&self, cost: &str) -> Vec<Vec<Pay>> {
        let mut ways = self.pay_options(cost);
        if self.line.is_some() {
            ways.retain(|w| !w.iter().any(|p| matches!(p, Pay::PlayTap(_) | Pay::PlayCrackTap { .. })));
            let petals = |w: &Vec<Pay>| w.iter().filter(|p| matches!(p, Pay::Petal(_))).count();
            let fewest = ways.iter().map(petals).min().unwrap_or(0);
            ways.retain(|w| petals(w) == fewest);
        }
        ways
    }

    fn held(&self, name: &str) -> Option<ObjId> {
        self.hand.iter().copied().find(|&id| self.name(id) == name && !self.wanted.contains(&id))
    }

    fn fetch_in_play(&self, name: &str) -> Option<ObjId> {
        self.lands_in_play().into_iter().find(|&id| self.name(id) == name && self.facts(id).fetch)
    }

    fn colors_found(&self) -> Vec<Color> {
        let mut seen = Vec::new();
        [Color::Black, Color::Blue]
            .into_iter()
            .filter(|&c| self.fetch_target(c).is_some_and(|id| {
                let class = self.class(id);
                let new = !seen.contains(&class);
                seen.push(class);
                new
            }))
            .collect()
    }

    /// Sources for a discard spell's {B}.
    fn black_payments(&self) -> Vec<Pay> {
        let mut out = Vec::new();
        if self.spent.floating_black > 0 {
            out.push(Pay::Float { black: true });
        }
        for id in self.lands_in_play().into_iter().filter(|&id| !self.tapped(id) && self.facts(id).black) {
            if !self.facts(id).fetch {
                out.push(Pay::Tap(id));
            } else if self.fetch_target(Color::Black).is_some() {
                out.push(Pay::CrackTap { fetch: id, color: Color::Black });
            }
        }
        if out.is_empty() {
            out.extend(self.hand.iter().copied().filter(|&id| self.facts(id).petal).map(Pay::Petal));
        }
        out
    }

    fn is_strip(&self, id: ObjId) -> bool {
        self.def(id).is_some_and(|d| recipe::defence_class(self.name(id), d) == Some("strip"))
    }

    /// The line takes no card after this look, so what it leaves on top does not matter.
    /// (A top card the planner could use is Doomsday under a Personal Tutor, which is a
    /// step of the line itself.)
    pub(super) fn no_more_draws(&self) -> bool {
        self.turn == self.cutoff && self.line.as_ref().is_some_and(|l| !l[self.at.min(l.len())..].iter().any(|s| matches!(s, Step::Cast(_))))
    }

    /// The value from step `at` on.
    pub(super) fn follow(&mut self) -> f64 {
        let at = self.at;
        let step = self.line.as_ref().and_then(|l| l.get(at)).cloned();
        let Some(step) = step else {
            return if self.turn < self.cutoff { self.pass_value() } else { 0.0 };
        };
        self.at += 1;
        let v = self.take(&step);
        self.at = at;
        v
    }

    fn take(&mut self, step: &Step) -> f64 {
        match step {
            Step::Pass if self.turn < self.cutoff => return self.pass_value(),
            Step::Pass => {}
            Step::Land(n) => {
                if let Some(id) = self.held(n).filter(|_| !self.spent.land_drop_used) {
                    self.play_land(id);
                    let v = self.value();
                    self.unplay_land(id);
                    return v;
                }
            }
            Step::Crack(n) => {
                if let Some(fetch) = self.fetch_in_play(n) {
                    let mut best = 0.0f64;
                    for color in self.colors_found() {
                        if let Some((target, shuffled)) = self.crack(fetch, color) {
                            best = best.max(self.value());
                            self.uncrack(fetch, target, shuffled);
                        }
                    }
                    return best;
                }
            }
            Step::Cast(n) => {
                if let Some(id) = self.held(n) {
                    if self.is_strip(id) {
                        let ways = self.black_payments();
                        if !ways.is_empty() {
                            let saved = std::mem::replace(&mut self.stripped, true);
                            let mut best = 0.0f64;
                            for pay in ways {
                                best = best.max(self.with_payment(&[pay], |p| {
                                    p.to_graveyard(id);
                                    let v = p.value();
                                    p.to_hand(id);
                                    v
                                }));
                            }
                            self.stripped = saved;
                            return best;
                        }
                    } else {
                        let f = self.facts(id).clone();
                        if f.free_cycle || !self.payments(&f.mana_cost).is_empty() {
                            return self.look_value(id, &f);
                        }
                    }
                }
            }
        }
        self.value()
    }

    /// Walk `line` drawing nothing: per step, what stops it. Of the ways to pay, the one
    /// that leaves the fewest steps stopped.
    fn try_line(&mut self, line: &[Step]) -> Vec<Option<String>> {
        let Some((step, rest)) = line.split_first() else { return Vec::new() };
        let with = |why: Option<&str>, mut tail: Vec<Option<String>>| {
            tail.insert(0, why.map(str::to_string));
            tail
        };
        let stuck = |o: &Vec<Option<String>>| o.iter().flatten().count();
        match step {
            Step::Pass => {
                if self.turn >= self.cutoff {
                    let tail = self.try_line(rest);
                    return with(Some("that is past your turn limit"), tail);
                }
                let lands: Vec<ObjId> = self.lands_in_play().into_iter().filter(|&id| self.tapped(id)).collect();
                lands.iter().for_each(|&id| { self.state.set_tapped(id, false); });
                let saved = std::mem::take(&mut self.spent);
                self.turn += 1;
                let tail = self.try_line(rest);
                self.turn -= 1;
                self.spent = saved;
                lands.iter().for_each(|&id| { self.state.set_tapped(id, true); });
                with(None, tail)
            }
            Step::Land(n) => {
                let Some(id) = self.held(n) else {
                    let tail = self.try_line(rest);
                    return with(Some("it is not in hand"), tail);
                };
                if self.spent.land_drop_used {
                    let tail = self.try_line(rest);
                    return with(Some("a land was already played this turn"), tail);
                }
                self.play_land(id);
                let tail = self.try_line(rest);
                self.unplay_land(id);
                with(None, tail)
            }
            Step::Crack(n) => {
                let mut best: Option<Vec<Option<String>>> = None;
                if let Some(fetch) = self.fetch_in_play(n) {
                    for color in self.colors_found() {
                        if let Some((target, shuffled)) = self.crack(fetch, color) {
                            let tail = self.try_line(rest);
                            self.uncrack(fetch, target, shuffled);
                            if best.as_ref().map_or(true, |b| stuck(&tail) < stuck(b)) {
                                best = Some(tail);
                            }
                        }
                    }
                }
                match best {
                    Some(tail) => with(None, tail),
                    None => {
                        let tail = self.try_line(rest);
                        with(Some("it is not in play"), tail)
                    }
                }
            }
            Step::Cast(n) => {
                let Some(id) = self.held(n) else {
                    let tail = self.try_line(rest);
                    return with(Some("it is not in hand"), tail);
                };
                let f = self.facts(id).clone();
                let strip = self.is_strip(id);
                let ways: Vec<Vec<Pay>> = if strip {
                    self.black_payments().into_iter().map(|p| vec![p]).collect()
                } else if f.sac_cycle {
                    if self.lands_in_play().is_empty() { vec![] } else { vec![vec![]] }
                } else if f.free_cycle {
                    vec![vec![]]
                } else {
                    self.payments(&f.mana_cost)
                };
                let mut best: Option<Vec<Option<String>>> = None;
                for pays in ways {
                    let tail = self.with_payment(&pays, |p| {
                        p.to_graveyard(id);
                        let sacrificed = f.sac_cycle.then(|| {
                            let lands = p.lands_in_play();
                            let land = lands.iter().copied().find(|&l| p.tapped(l)).unwrap_or(lands[0]);
                            let tapped = p.tapped(land);
                            p.state.rezone(land, Zone::Graveyard);
                            (land, tapped)
                        });
                        let tail = p.try_line(rest);
                        if let Some((land, tapped)) = sacrificed {
                            p.state.rezone_onto_battlefield(land, tapped);
                        }
                        p.to_hand(id);
                        tail
                    });
                    if best.as_ref().map_or(true, |b| stuck(&tail) < stuck(b)) {
                        best = Some(tail);
                    }
                }
                match best {
                    Some(tail) => with(None, tail),
                    None => {
                        let why = if strip { "no black mana is left for it" } else if f.sac_cycle { "there is no land to sacrifice" } else { "there is no mana left for it" };
                        let tail = self.try_line(rest);
                        with(Some(why), tail)
                    }
                }
            }
        }
    }
}

/// Per target, the fewest single-card outs with which `line` finds one at least that
/// often, counting the library's nonland cards as the outs; `None` past `max`.
pub fn outs_needed<const N: usize>(q: &Question, line: &[Step], targets: [f64; N], max: usize) -> [Option<usize>; N] {
    let library = library_for(q.deck, q.hand);
    let blanks: Vec<usize> = (0..library.len()).filter(|&i| !q.catalog[&library[i]].is_land()).collect();
    let find = |k: usize| {
        let mut lib = library.clone();
        for c in lib.iter_mut() {
            if !q.catalog[c.as_str()].is_land() {
                *c = INERT.to_string();
            }
        }
        blanks.iter().take(k).for_each(|&i| lib[i] = "Doomsday".to_string());
        let mut p = Prob::for_hit(q.catalog, q.hand, &lib, q.cutoff, Hit::Find(vec!["Doomsday".to_string()]));
        p.line = Some(line.to_vec());
        p.p_cast(q.on_play)
    };
    let max = max.min(blanks.len());
    let mut needed = [None; N];
    for k in 0..=max {
        let p = find(k);
        for (n, t) in needed.iter_mut().zip(targets) {
            if n.is_none() && p >= t {
                *n = Some(k);
            }
        }
        if needed.iter().all(Option::is_some) {
            break;
        }
    }
    needed
}

#[cfg(test)]
mod tests {
    use super::*;
    use libmtg_engine::build_catalog;

    const HAND: [&str; 7] = ["Doomsday", "Underground Sea", "Polluted Delta", "Force of Will", "Ponder", "Murktide Regent", "Thoughtseize"];

    fn deck() -> Vec<(String, i32, String)> {
        [
            ("Doomsday", 4), ("Dark Ritual", 4), ("Lotus Petal", 2), ("Underground Sea", 4), ("Polluted Delta", 4),
            ("Force of Will", 4), ("Ponder", 4), ("Murktide Regent", 4), ("Thoughtseize", 4), ("Orcish Bowmasters", 26),
        ]
        .map(|(n, k)| (n.to_string(), k, "main".to_string()))
        .to_vec()
    }

    fn line(steps: &[(&str, &str)]) -> Vec<Step> {
        steps
            .iter()
            .map(|&(what, card)| match what {
                "land" => Step::Land(card.to_string()),
                "crack" => Step::Crack(card.to_string()),
                "cast" => Step::Cast(card.to_string()),
                _ => Step::Pass,
            })
            .collect()
    }

    fn ask<R>(hit: Hit, f: impl FnOnce(&Question) -> R) -> R {
        let (catalog, deck, hand) = (build_catalog(), deck(), HAND.map(String::from));
        f(&Question { catalog: &catalog, deck: &deck, hand: &hand, cutoff: 2, on_play: true, hit })
    }

    /// P(none of `outs` among `seen` cards of `library`).
    fn miss(library: u32, outs: u32, seen: u32) -> f64 {
        (0..seen).map(|i| f64::from(library - outs - i) / f64::from(library - i)).product()
    }

    /// Ponder misses with three cards, then with the shuffled draw and turn 2's draw.
    #[test]
    fn ponder_for_a_ritual_is_the_hypergeometric() {
        let l = line(&[("land", "Polluted Delta"), ("crack", "Polluted Delta"), ("cast", "Ponder")]);
        let exact = 1.0 - miss(52, 6, 3) * miss(52, 6, 2);
        for hit in [Hit::Cast, Hit::Protected] {
            let p = ask(hit, |q| q.scorer(&[]).score(&l, 0)).p;
            assert!((p - exact).abs() < 1e-9, "{p} {exact}");
        }
        let rituals = 1.0 - miss(52, 4, 3) * miss(52, 4, 2);
        let p = ask(Hit::Cast, |q| q.scorer(&["Lotus Petal".to_string()]).score(&l, 0)).p;
        assert!((p - rituals).abs() < 1e-9, "{p} {rituals}");
        assert_eq!(ask(Hit::Cast, |q| outs_needed(q, &l, [exact - 1e-9, exact + 1e-9], 30)), [Some(6), Some(7)]);
    }

    /// Ponder on turn 2 leaves one land untapped: enough for a Ritual, not for a Petal.
    #[test]
    fn mana_spent_digging_is_gone() {
        let l = line(&[
            ("land", "Polluted Delta"), ("crack", "Polluted Delta"), ("pass", ""),
            ("land", "Underground Sea"), ("cast", "Ponder"),
        ]);
        let p = ask(Hit::Cast, |q| q.scorer(&[]).score(&l, 0)).p;
        let drawn = 6.0 / 52.0;
        let exact = drawn + (1.0 - drawn) * (1.0 - miss(51, 4, 3) * miss(51, 4, 1));

        assert!((p - exact).abs() < 1e-9, "{p} {exact}");
    }

    #[test]
    fn a_step_that_cannot_be_taken_says_why() {
        let l = line(&[("cast", "Ponder"), ("land", "Underground Sea"), ("land", "Polluted Delta")]);
        let problems = ask(Hit::Cast, |q| q.problems(&l));
        assert_eq!(problems.iter().map(Option::is_some).collect::<Vec<_>>(), [true, false, true], "{problems:?}");
    }
}
