//! The value of one named line of play: the moves are given, the cards they reveal are
//! expanded as in [`Prob`], and only what a look itself asks (Ponder's order or shuffle,
//! Brainstorm's put-back) is still chosen for the best. Once the moves run out the
//! remaining draw steps are taken and the planner casts Doomsday if it can.

use std::collections::HashMap;

use libmtg_engine::{CardDef, Color, DigShape, ObjId, PlayerId, PlayerState, SimState, Zone};
use serde::{Deserialize, Serialize};

use super::{Class, Facts, Pay, Prob, Shuffled};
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
    /// At the opponent's end step, crack this fetch for a land that enters tapped and
    /// surveils 1. Only as a turn's last step, with a turn to follow.
    Surveil(String),
    Pass,
}

/// Where the probability of a line goes, gathered while it is explained.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Mark {
    /// The hand became a hit after `step` (`None`: a draw step) of `turn`, having drawn
    /// these of the single-card outs; `finish` is [`Prob::finish`] from there.
    Hit { turn: u32, step: Option<usize>, found: Vec<String>, finish: Finish, ending: Ending },
    /// The line ran out short of the hit.
    End(Ending),
    /// A choice the line leaves open was made this way at `step`.
    Chose { step: usize, what: &'static str },
}

type Shares = Vec<(usize, f64)>;

/// Shares of probability by [`Mark`]. `open` holds the options of each choice under
/// way: the best value so far with its shares, and the shares gathered before it.
#[derive(Default)]
pub(super) struct Tally {
    marks: Vec<Mark>,
    shares: Option<Shares>,
    open: Vec<(f64, Shares, Shares)>,
    by_position: HashMap<u64, (f64, Shares)>,
    singles: Vec<String>,
    /// Classes of the single-card outs drawn in some hit.
    hits: Vec<Class>,
}

fn add(shares: &mut Shares, mark: usize, p: f64) {
    match shares.iter_mut().find(|(m, _)| *m == mark) {
        Some(e) => e.1 += p,
        None => shares.push((mark, p)),
    }
}

/// How a position plays out with no more luck: the standards of [`Prob::meets`] it is
/// certain of, the drawn cards its play uses, and that play (for the hit where it is
/// one, else for the strongest standard met).
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Ending {
    meets: [bool; 4],
    used: Vec<String>,
    /// The `used` cards with the turn and step each was drawn at; where no standard is
    /// met, every drawn card that was told apart from a blank.
    drew: Vec<Drawn>,
    finish: Finish,
    via: Vec<String>,
    cast_at: Option<(u32, Option<usize>)>,
    /// A line that ended short drew a look: it casts none it draws.
    holding: bool,
}

/// One way a line ends, among all of them: `p` sums to 1 over a line's continuations.
#[derive(Debug, Clone, Serialize)]
pub struct Continuation {
    /// Where the hit became certain (`step` as in [`Stage`]); `None` if it never did.
    pub hit: Option<(u32, Option<usize>)>,
    /// By `hand_table::RULES`: Doomsday certain by turn 1, by turn 2, and each protected.
    pub meets: [bool; 4],
    /// Drawn cards the play cannot do without: with any one of them gone it fails.
    pub used: Vec<String>,
    /// `used` with the turn and step (as in [`Stage`]) each card was drawn at. For a
    /// continuation that meets nothing: every drawn card that could have mattered.
    pub drew: Vec<Drawn>,
    pub finish: Finish,
    /// The looks drawn and cast on the way.
    pub via: Vec<String>,
    /// Where the first of `via` was cast: the turn and step (as in [`Stage`]) it followed.
    pub cast_at: Option<(u32, Option<usize>)>,
    /// The line ended short of the hit holding a look it drew and did not cast.
    pub holding: bool,
    pub p: f64,
}

/// A drawn card: the turn and step (as in [`Stage`]) it came at, its name, and the drawn
/// look, cast on the way, that found it.
pub type Drawn = (u32, Option<usize>, String, Option<String>);

/// A play that needs no more luck: what is done on which turn, mana taps left out. Turn 0
/// holds what has no turn of its own (protection kept, a discard spell fitted in).
pub type Finish = Vec<(u32, String)>;

/// A hand one card short casts up to this many of the looks it draws.
pub const DRAWN_LOOKS: usize = 1;

#[derive(Debug, Clone, Serialize)]
pub struct Stage {
    pub turn: u32,
    /// Index into the line; `None` is the turn's draw step.
    pub step: Option<usize>,
    pub p: f64,
    /// The single-card outs drawn by then, as [`Explanation::found`].
    pub found: Vec<(Vec<String>, f64)>,
    /// How the hands completed here are played out, most likely first.
    pub finishes: Vec<(Finish, f64)>,
}

/// A line's probability split by when the hand was completed, by the single-card outs
/// drawn by then (none: a combination of other cards), and by the choices made.
#[derive(Debug, Clone, Serialize)]
pub struct Explanation {
    pub p: f64,
    pub library: usize,
    pub stages: Vec<Stage>,
    pub found: Vec<(Vec<String>, f64)>,
    /// The cards behind `found`, with their copies in the library.
    pub hits: Vec<(String, usize)>,
    pub choices: Vec<(usize, &'static str, f64)>,
    /// Every way the line ends, likeliest first.
    pub continuations: Vec<Continuation>,
    /// The line has too many branches to tell cards apart by every standard: endings
    /// short of the hit are one continuation that meets none.
    pub coarse: bool,
    /// The line's sights if every one misses; `None` when a tutor makes them moot.
    pub looks: Option<Vec<Look>>,
}

/// One sight of unseen library cards.
#[derive(Debug, Clone, Serialize)]
pub struct Look {
    /// The line's step that takes it; `None` for a draw the line does not name.
    pub step: Option<usize>,
    /// The turn it is drawn on or, for a look, taken.
    pub turn: u32,
    /// `draw` for the turn, a card's `look`, Ponder's `shuffle` and draw, or `surveil`.
    pub what: &'static str,
    pub seen: usize,
    /// Library cards not yet known to be misses.
    pub unseen: usize,
    /// Cards that alone complete the hand if found here, with their copies.
    pub outs: Vec<(String, usize)>,
}

struct Note {
    problem: Option<String>,
    looks: Vec<Look>,
}

/// On a walk where every card seen is a miss: known misses on top of the library, and
/// cards that have left it.
#[derive(Clone, Copy, Default)]
struct Top {
    covered: usize,
    taken: usize,
}

pub struct Question<'a> {
    pub catalog: &'a HashMap<String, CardDef>,
    pub deck: &'a [(String, i32, String)],
    pub hand: &'a [String],
    /// Cards of a mulliganed hand put on the bottom of the library.
    pub bottom: &'a [String],
    pub cutoff: u32,
    pub on_play: bool,
    pub hit: Hit,
    /// A cycler that sacrifices a land is cycled to dig, not only to finish.
    pub land_looks: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Answer {
    pub p: f64,
    /// The search stopped at its budget and `p` is a lower bound.
    pub at_least: bool,
    /// Positions the search valued.
    pub positions: u64,
}

/// [`Question::lines`] offers no more than this many.
const MAX_LINES: usize = 60;

/// A card that dies in the library: neither mana, look, protection nor blue.
pub(super) const INERT: &str = "Orcish Bowmasters";

impl Question<'_> {
    /// Protection that works from the opening hand whatever the line draws or casts: Daze
    /// with an Island to bounce, or a pitch card and a blue card no line spends.
    pub fn secured(&self) -> Option<Vec<String>> {
        let p = self.prob(&self.library());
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
        Prob::for_hit(self.catalog, self.hand, library, self.bottom, self.cutoff, self.hit.clone(), false)
    }

    /// The library above the bottomed cards.
    fn library(&self) -> Vec<String> {
        let mut library = library_for(self.deck, self.hand);
        for b in self.bottom {
            if let Some(i) = library.iter().position(|c| c == b) {
                library.swap_remove(i);
            }
        }
        library
    }

    fn strips(&self, name: &str) -> bool {
        recipe::defence_class(name, &self.catalog[name]) == Some("strip")
    }

    /// Scores lines of this hand, with the library's copies of `ignore` counted as blanks.
    pub fn scorer(&self, ignore: &[String]) -> Scorer {
        let library: Vec<String> = self.library()
            .into_iter()
            .map(|c| if ignore.contains(&c) { INERT.to_string() } else { c })
            .collect();
        let hit = match self.secured() {
            Some(held) if self.hit == Hit::Protected => Hit::Holding(held),
            _ => self.hit.clone(),
        };
        let bottom: Vec<String> = self.bottom.iter().map(|c| if ignore.contains(c) { INERT.to_string() } else { c.clone() }).collect();
        let prob = |outcomes| Prob::for_hit(self.catalog, self.hand, &library, &bottom, self.cutoff, hit.clone(), outcomes);
        let short = !self.outs().is_empty();
        let build = |singles_only, drawn_cap| {
            let mut scorer = Scorer { prob: prob(false), detail: prob(true), on_play: self.on_play, wide: None }.drawing(singles_only, drawn_cap);
            (scorer.prob.land_looks, scorer.detail.land_looks) = (self.land_looks, self.land_looks);
            scorer
        };
        let mut scorer = build(short, if short { DRAWN_LOOKS } else { 0 });
        scorer.wide = short.then(|| Box::new(build(false, 0)));
        scorer
    }

    /// Per step, why it cannot be done when every card drawn is a blank.
    pub fn problems(&self, line: &[Step]) -> Vec<Option<String>> {
        let mut p = self.prob(&self.library());
        p.line = Some(Vec::new());
        p.try_line(line, Top::default()).into_iter().take(line.len()).map(|n| n.problem).collect()
    }

    /// Library cards that, drawn alone, complete the hand before any look is taken.
    pub fn outs(&self) -> Vec<(String, u32)> {
        let library = self.library();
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
        let library = self.library();
        let p = self.prob(&library);
        if !satisfied(&p.state, &self.hit, self.cutoff) {
            return None;
        }
        plan::plan(&p.state, PlayerId::Us, self.cutoff).map(|pl| pl.render(&p.state))
    }

    /// Cards a line can look with or strip with, and lands, in hand.
    pub fn playable(&self) -> Vec<(String, &'static str)> {
        let p = self.prob(&self.library());
        let mut out: Vec<(String, &'static str)> = Vec::new();
        for (&id, n) in p.hand.iter().zip(self.hand) {
            let f = p.facts(id);
            let kind = if f.is_land && f.any_mana {
                if f.fetch { "fetch" } else { "land" }
            } else if f.free_cycle {
                "cycle"
            } else if f.tutor {
                "tutor"
            } else if f.look() || p.is_strip(id) {
                "cast"
            } else {
                continue;
            };
            out.push((n.clone(), kind));
        }
        out
    }

    /// A land in the library that [`Step::Surveil`] can find.
    pub fn surveil_land(&self) -> Option<String> {
        let p = self.prob(&self.library());
        p.surveil_land().map(|id| p.name(id).to_string())
    }

    /// Lines worth scoring: each land on turn 1, the looks in every order split over the
    /// turns, a second land first when turn 2 casts something, a turn-1 fetch cracked at
    /// once or kept for [`Step::Surveil`]. A line that another one
    /// merely extends is left out: the extra look is only taken once the hand has failed.
    /// The lines that look most on turn 1 come first.
    pub fn lines(&self) -> Vec<Vec<Step>> {
        let playable = self.playable();
        let tutors: Vec<String> = playable.iter().filter(|(_, kind)| *kind == "tutor").map(|(n, _)| n.clone()).collect();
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
                    let costs_land = self.catalog.get(&n).is_some_and(|d| d.cycling_sacrifice_filter().is_some());
                    if (!self.strips(&n) || strips_help) && (self.land_looks || !costs_land) {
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
                    // The card a tutor puts on top is drawn by the next look or draw step:
                    // as the last turn's last look it finds nothing, and is better held.
                    if last.last().is_some_and(|n| tutors.contains(n)) {
                        continue;
                    }
                    let (now, later) = order.split_at(split);
                    let late_fetch = first.filter(|&i| lands[i].1 == "fetch" && self.cutoff > 1);
                    for late in [false, true] {
                        let mut line: Vec<Step> = match (late, first, late_fetch) {
                            (false, Some(i), _) => play(&lands[i]),
                            (false, None, _) => Vec::new(),
                            (true, _, Some(i)) => vec![Step::Land(lands[i].0.clone())],
                            (true, _, None) => continue,
                        };
                        line.extend(now.iter().cloned().map(Step::Cast));
                        if late {
                            line.push(Step::Surveil(lands[late_fetch.expect("late")].0.clone()));
                        } else if later.is_empty() {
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
        }
        let mut probe = self.prob(&self.library());
        probe.line = Some(Vec::new());
        let mut lines: Vec<Vec<Step>> = Vec::new();
        for l in raw {
            if !lines.contains(&l) && probe.try_line(&l, Top::default()).iter().all(|n| n.problem.is_none()) {
                lines.push(l);
            }
        }
        let all = lines.clone();
        // A line with more looks replaces its prefix, unless the extra is a tutor: holding
        // one until Doomsday is certain is a line of its own.
        let blind = |s: &Step| matches!(s, Step::Cast(n) if tutors.contains(n));
        lines.retain(|l| !all.iter().any(|m| m.len() > l.len() && m.starts_with(l) && !m[l.len()..].iter().any(blind)));
        let early = |l: &Vec<Step>| l.iter().take_while(|s| **s != Step::Pass).filter(|s| matches!(s, Step::Cast(_))).count();
        lines.sort_by_key(|l| (std::cmp::Reverse(early(l)), l.len()));
        lines.truncate(MAX_LINES);
        lines
    }
}

/// One hand's evaluator, kept between lines: what the planner says of a position does not
/// depend on the line that reached it.
pub struct Scorer {
    prob: Prob,
    /// `prob` with [`Prob::outcomes`]: slower, and what [`Scorer::explain`] runs on.
    detail: Prob,
    on_play: bool,
    /// Set where the hand is one card short: the same hand with finishes of several drawn
    /// cards counted and no drawn look cast. Both are lower bounds, and a line is worth
    /// the larger.
    wide: Option<Box<Scorer>>,
}

impl Scorer {
    /// Sets [`Prob::singles_only`] and how many drawn looks may be cast, and drops
    /// [`Scorer::wide`]; [`Question::scorer`] picks both by whether the hand is one card short.
    pub fn drawing(mut self, singles_only: bool, drawn_cap: usize) -> Scorer {
        self.wide = None;
        for p in [&mut self.prob, &mut self.detail] {
            (p.singles_only, p.drawn_cap) = (singles_only, drawn_cap);
        }
        self
    }

    /// P(hit) of `line`, giving up past `budget` positions (0: never) in either search.
    pub fn score(&mut self, line: &[Step], budget: u64) -> Answer {
        let own = self.score_own(line, budget);
        match &mut self.wide {
            Some(wide) => {
                let other = wide.score_own(line, budget);
                Answer { p: own.p.max(other.p), at_least: own.at_least || other.at_least, positions: own.positions + other.positions }
            }
            None => own,
        }
    }

    fn score_own(&mut self, line: &[Step], budget: u64) -> Answer {
        let p = &mut self.prob;
        p.memo.clear();
        p.nodes = 0;
        p.det_checks = 0;
        p.budget = budget;
        p.over_budget = false;
        p.line = Some(line.to_vec());
        let v = p.p_cast(self.on_play);
        Answer { p: v, at_least: p.over_budget, positions: p.nodes }
    }

    /// What `line` sees when every look misses; `None` when it casts a tutor.
    pub fn looks(&mut self, line: &[Step]) -> Option<Vec<Look>> {
        let p = &mut self.prob;
        p.line = Some(Vec::new());
        let mut top = Top::default();
        let mut looks: Vec<Look> = if self.on_play { Vec::new() } else { p.see(&mut top, "draw", 1, 1, 0).into_iter().collect() };
        for (i, note) in p.try_line(line, top).into_iter().enumerate() {
            looks.extend(note.looks.into_iter().map(|l| Look { step: (i < line.len()).then_some(i), ..l }));
        }
        looks.iter().all(|l| l.what != "tutor").then_some(looks)
    }

    /// [`Scorer::score`] with no budget, split up. `singles` are the single-card outs.
    /// Past `budget` positions (0: never) the split is [`Explanation::coarse`].
    pub fn explain(&mut self, line: &[Step], singles: &[String], budget: u64) -> Explanation {
        let own = self.score_own(line, budget).p;
        if let Some(wide) = &mut self.wide {
            if wide.score_own(line, budget).p > own {
                return wide.explain(line, singles, budget);
            }
        }
        let fine = self.explain_on(line, singles, budget, false);
        if !self.detail.over_budget {
            return fine;
        }
        std::mem::swap(&mut self.prob, &mut self.detail);
        let coarse = self.explain_on(line, singles, 0, true);
        std::mem::swap(&mut self.prob, &mut self.detail);
        coarse
    }

    fn explain_on(&mut self, line: &[Step], singles: &[String], budget: u64, coarse: bool) -> Explanation {
        let p = &mut self.detail;
        p.memo.clear();
        p.nodes = 0;
        p.det_checks = 0;
        p.over_budget = false;
        p.budget = budget;
        p.dated = !coarse;
        p.came.clear();
        p.merged.clear();
        p.line = Some(line.to_vec());
        p.tally = Some(Tally { shares: Some(Vec::new()), singles: singles.to_vec(), ..Tally::default() });
        p.weight = 1.0;
        let library = p.lib_size();
        let v = p.p_cast(self.on_play);
        let tally = p.tally.take().expect("set above");
        let looks = self.looks(line);
        let p = &self.detail;
        let mut asked = [false; 4];
        if p.cutoff <= 2 && !matches!(p.hit, Hit::Find(_)) {
            let guarded = matches!(p.hit, Hit::Protected | Hit::Holding(_));
            asked[1] = true;
            asked[0] = p.cutoff == 1;
            asked[3] = guarded;
            asked[2] = guarded && p.cutoff == 1;
        }
        let mut hits: Vec<(String, usize)> = Vec::new();
        for (&id, class) in p.class_of.iter().filter(|(id, _)| !p.opening.contains(id)) {
            if tally.hits.contains(class) {
                match hits.iter_mut().find(|h| h.0 == p.name(id)) {
                    Some(h) => h.1 += 1,
                    None => hits.push((p.name(id).to_string(), 1)),
                }
            }
        }
        hits.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let mut out = Explanation { p: v, library, stages: Vec::new(), found: Vec::new(), hits, choices: Vec::new(), continuations: Vec::new(), coarse, looks };
        for (mark, share) in tally.shares.unwrap_or_default() {
            match &tally.marks[mark] {
                Mark::Hit { turn, step, found, finish, ending } => {
                    // Merged draws leave only what the hit itself implies.
                    let implied = Ending { meets: asked, ..ending.clone() };
                    continues(&mut out.continuations, Some((*turn, *step)), if coarse { &implied } else { ending }, share);
                    let at = out.stages.iter().position(|s| s.turn == *turn && s.step == *step).unwrap_or_else(|| {
                        out.stages.push(Stage { turn: *turn, step: *step, p: 0.0, found: Vec::new(), finishes: Vec::new() });
                        out.stages.len() - 1
                    });
                    let stage = &mut out.stages[at];
                    stage.p += share;
                    match stage.finishes.iter_mut().find(|(f, _)| f == finish) {
                        Some(f) => f.1 += share,
                        None => stage.finishes.push((finish.clone(), share)),
                    }
                    match stage.found.iter_mut().find(|(f, _)| f == found) {
                        Some(f) => f.1 += share,
                        None => stage.found.push((found.clone(), share)),
                    }
                    match out.found.iter_mut().find(|(f, _)| f == found) {
                        Some(f) => f.1 += share,
                        None => out.found.push((found.clone(), share)),
                    }
                }
                Mark::End(ending) if coarse => continues(&mut out.continuations, None, &Ending::default(), share),
                Mark::End(ending) => continues(&mut out.continuations, None, ending, share),
                Mark::Chose { step, what } => out.choices.push((*step, what, share)),
            }
        }
        out.continuations.sort_by(|a, b| b.p.total_cmp(&a.p));
        out.stages.sort_by_key(|s| (s.turn, s.step.map_or(0, |i| i + 1)));
        for s in &mut out.stages {
            s.finishes.sort_by(|a, b| b.1.total_cmp(&a.1));
            s.found.sort_by(|a, b| b.1.total_cmp(&a.1));
        }
        out.found.sort_by(|a, b| b.1.total_cmp(&a.1));
        out.choices.sort_by(|a, b| a.0.cmp(&b.0).then(b.2.total_cmp(&a.2)));
        out
    }
}

fn continues(all: &mut Vec<Continuation>, hit: Option<(u32, Option<usize>)>, ending: &Ending, p: f64) {
    match all.iter_mut().find(|c| c.hit == hit && c.meets == ending.meets && c.used == ending.used && c.drew == ending.drew && c.finish == ending.finish && c.via == ending.via && c.cast_at == ending.cast_at && c.holding == ending.holding) {
        Some(c) => c.p += p,
        None => all.push(Continuation { hit, meets: ending.meets, used: ending.used.clone(), drew: ending.drew.clone(), finish: ending.finish.clone(), via: ending.via.clone(), cast_at: ending.cast_at, holding: ending.holding, p }),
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

    /// The card as a finish names it: a drawn card stands for every card of its class.
    fn said(&self, id: ObjId) -> String {
        if self.opening.contains(&id) {
            return self.name(id).to_string();
        }
        let class = self.class(id);
        let mut names: Vec<&str> = self.class_of.iter().filter(|&(_, &c)| c == class).map(|(&other, _)| self.printed(other)).collect();
        names.sort();
        names.dedup();
        match names.len() {
            1 => names[0].to_string(),
            _ if self.cf(class).fetch => "a fetch".to_string(),
            2 => names.join(" or "),
            _ => "a land".to_string(),
        }
    }

    /// The planner's play from a position [`Prob::leaf_hits`] accepts.
    pub(super) fn finish(&self) -> Finish {
        self.finish_used().0
    }

    fn finish_used(&self) -> (Finish, Vec<String>) {
        let (goal, kept) = match &self.hit {
            Hit::Find(_) => return Default::default(),
            Hit::Protected if !self.stripped => match self.guard(self.cutoff) {
                Some(guard) => guard,
                None => return Default::default(),
            },
            Hit::Holding(_) => (Goal::DoomsdayHolding, None),
            _ => (Goal::Doomsday, None),
        };
        self.play(goal, self.cutoff, kept)
    }

    /// How a protected Doomsday by turn `by` is protected: the planner's goal for it and
    /// the words for the protection.
    fn guard(&self, by: u32) -> Option<(Goal<'static>, Option<&'static str>)> {
        match recipe::deterministic_protected_cast_spent(&self.state, self.who, self.spent, by) {
            Some((_, held)) if held.daze => Some((Goal::DoomsdayHolding, Some("holding Daze"))),
            Some((_, held)) if held.force => Some((Goal::DoomsdayHolding, Some("holding a pitch counter"))),
            Some(_) => Some((Goal::Doomsday, Some("with a discard spell first"))),
            None => None,
        }
    }

    /// The planner's play for `goal` by turn `by`, and the drawn cards it uses.
    fn play(&self, goal: Goal, by: u32, kept: Option<&'static str>) -> (Finish, Vec<String>) {
        let Some(mut plan) = plan::plan_goal(&self.state, self.who, self.spent, by, goal) else { return Default::default() };
        // Of the plays as fast, the one shown plays each drawn land as late as it can, so
        // that lands which do the same job come out as the same play.
        let drawn: Vec<(ObjId, u32)> = plan.steps.iter().filter_map(|&(turn, step)| match step {
            plan::Step::PlayLand(id) if !self.opening.contains(&id) => Some((id, turn)),
            _ => None,
        }).collect();
        let mut held: Vec<(ObjId, u32)> = Vec::new();
        for (id, turn) in drawn {
            for later in (turn + 1..=plan.turn).rev() {
                held.push((id, later));
                match plan::plan_goal_holding(&self.state, self.who, self.spent, by, goal, &held) {
                    Some(p) if p.turn == plan.turn => {
                        plan = p;
                        break;
                    }
                    _ => {
                        held.pop();
                    }
                }
            }
        }
        let mut out: Finish = plan
            .steps
            .iter()
            .filter_map(|&(turn, step)| {
                let what = match step {
                    plan::Step::Tap { .. } => return None,
                    plan::Step::PlayLand(id) => format!("play {}", self.said(id)),
                    plan::Step::CrackFetch { fetch, .. } => format!("crack {}", self.said(fetch)),
                    plan::Step::Cycle { id, .. } => format!("cycle {}", self.said(id)),
                    plan::Step::CrackLed { id, .. } => format!("crack {} in response", self.said(id)),
                    plan::Step::CastPetal { id, .. } | plan::Step::CastRitual(id) | plan::Step::CastLed(id) | plan::Step::CastTutor(id) | plan::Step::CastCantrip(id) | plan::Step::Cast(id) => self.said(id),
                    plan::Step::CastDoomsday => "Doomsday".to_string(),
                };
                Some((turn, what))
            })
            .collect();
        out.extend(kept.map(|k| (0, k.to_string())));
        let mut used: Vec<String> = plan.hand_cards(&self.state, self.who).into_iter().filter(|id| !self.opening.contains(id)).map(|id| self.said(id)).collect();
        used.sort();
        (out, used)
    }

    /// The [`Ending`] of the position; `hit` says the line stopped here on the hit.
    fn ending(&mut self, hit: bool) -> Ending {
        let mut meets = [0, 1, 2, 3].map(|s| self.meets(s));
        if hit && self.cutoff <= 2 && !matches!(self.hit, Hit::Find(_)) {
            let guarded = matches!(self.hit, Hit::Protected | Hit::Holding(_));
            meets[(self.cutoff as usize - 1) + if guarded { 2 } else { 0 }] = true;
        }
        // Protected is also unprotected, and turn 1 is also turn 2.
        meets[0] |= meets[2];
        meets[3] |= meets[2];
        meets[1] |= meets[0] || meets[3];
        let best = [2, 0, 3, 1].into_iter().find(|&s| meets[s]);
        let certain = |p: &mut Prob| if hit { p.casts_by_cutoff() } else { best.is_some_and(|s| p.meets(s as u8)) };
        // Drawn cards the outcome can spare are set aside, so the play shown is the
        // one that needs only the rest.
        let drawn: Vec<ObjId> = self.hand.iter().copied().filter(|id| !self.opening.contains(id)).collect();
        let (came, merged, found) = (self.came.clone(), self.merged.clone(), self.found.clone());
        // A card drawn as a blank is spare whatever it is.
        let mut spare: Vec<ObjId> = drawn.iter().copied().filter(|&id| self.is_blanked(id)).collect();
        spare.iter().for_each(|&id| self.leave_hand(id, Zone::Library));
        if certain(self) {
            for &id in drawn.iter().filter(|id| !spare.contains(id)).collect::<Vec<_>>() {
                self.leave_hand(id, Zone::Library);
                if certain(self) {
                    spare.push(id);
                } else {
                    self.to_hand(id);
                }
            }
        } else {
            spare.drain(..).for_each(|id| self.to_hand(id));
        }
        let (finish, _) = if hit {
            self.finish_used()
        } else {
            match best {
                None => Default::default(),
                Some(s) => {
                    let by = 1 + (s % 2) as u32;
                    let (goal, kept) = if s >= 2 && !self.stripped { self.guard(by).unwrap_or((Goal::Doomsday, None)) } else { (Goal::Doomsday, None) };
                    self.play(goal, by, kept)
                }
            }
        };
        let names = |p: &Prob, ids: &mut dyn Iterator<Item = ObjId>| {
            let mut names: Vec<String> = ids.map(|id| p.said(id)).collect();
            names.sort();
            names
        };
        let cast: Vec<ObjId> = self.cast_drawn.iter().map(|c| c.0).collect();
        let used = if hit || best.is_some() { names(self, &mut drawn.iter().chain(&cast).copied().filter(|id| !spare.contains(id))) } else { Vec::new() };
        let told = |id: &ObjId| if hit || best.is_some() { !spare.contains(id) } else { !merged.contains(id) };
        let mut drew: Vec<Drawn> = drawn.iter().chain(&cast).filter(|id| told(id)).filter_map(|id| came.get(id).map(|&(turn, step)| (turn, step, self.said(*id), found.get(id).map(|&l| self.said(l))))).collect();
        drew.sort();
        spare.iter().for_each(|&id| self.to_hand(id));
        (self.came, self.merged, self.found) = (came, merged, found);
        let holding = !hit && drawn.iter().any(|&id| self.facts(id).look());
        let mut finish = finish;
        if !finish.is_empty() {
            let casts: Finish = self.cast_drawn.iter().map(|&(id, turn)| (turn, if self.facts(id).free_cycle { format!("cycle {}", self.said(id)) } else { self.said(id) })).collect();
            finish.splice(0..0, casts);
        }
        let via = names(self, &mut cast.iter().copied());
        Ending { meets, used, drew, finish, via, cast_at: self.cast_here.first().copied(), holding }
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
        // Before the line's next step, a look drawn along the way may be cast instead.
        let mut drawn: Vec<ObjId> = Vec::new();
        if self.cast_drawn.len() < self.drawn_cap {
            for id in self.live_looks() {
                let f = self.facts(id);
                let payable = if f.sac_cycle { self.land_looks && !self.lands_in_play().is_empty() } else { f.free_cycle || !self.payments(&f.mana_cost).is_empty() };
                if payable && !self.looks.contains(&id) && !drawn.iter().any(|&d| self.class(d) == self.class(id)) && self.worth_casting(id) {
                    drawn.push(id);
                }
            }
        }
        if drawn.is_empty() {
            return self.next_step(step);
        }
        let choice = self.choose();
        self.option();
        let mut best = self.next_step(step.clone());
        self.option_valued(best, None);
        for id in drawn {
            let f = self.facts(id).clone();
            self.option();
            self.cast_drawn.push((id, self.turn));
            self.cast_here.push(self.here());
            let v = self.look_value(id, &f);
            self.cast_here.pop();
            self.cast_drawn.pop();
            self.option_valued(v, None);
            best = best.max(v);
        }
        self.chosen(choice);
        best
    }

    fn next_step(&mut self, step: Option<Step>) -> f64 {
        let at = self.at;
        let Some(step) = step else {
            if self.turn < self.cutoff {
                return self.pass_value();
            }
            if self.tally.is_some() {
                let ending = self.ending(false);
                self.mark(Mark::End(ending));
            }
            return 0.0;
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
                    let choice = self.choose();
                    for color in self.colors_found() {
                        if let Some((target, shuffled)) = self.crack(fetch, color) {
                            self.option();
                            let v = self.value();
                            self.option_valued(v, None);
                            best = best.max(v);
                            self.uncrack(fetch, target, shuffled);
                        }
                    }
                    self.chosen(choice);
                    return best;
                }
            }
            Step::Surveil(n) => {
                if self.surveil_problem(n, self.line.as_ref().and_then(|l| l.get(self.at))).is_none() {
                    let (fetch, land) = (self.fetch_in_play(n).expect("checked"), self.surveil_land().expect("checked"));
                    return self.surveil_value(fetch, land);
                }
            }
            Step::Cast(n) => {
                if let Some(id) = self.held(n) {
                    if self.is_strip(id) {
                        let ways = self.black_payments();
                        if !ways.is_empty() {
                            let saved = std::mem::replace(&mut self.stripped, true);
                            let mut best = 0.0f64;
                            let choice = self.choose();
                            for pay in ways {
                                self.option();
                                let v = self.with_payment(&[pay], |p| {
                                    p.to_graveyard(id);
                                    let v = p.value();
                                    p.to_hand(id);
                                    v
                                });
                                self.option_valued(v, None);
                                best = best.max(v);
                            }
                            self.chosen(choice);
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

    fn surveil_land(&self) -> Option<ObjId> {
        self.searchable().into_iter().find(|&id| self.facts(id).is_land && self.facts(id).etb_surveil == 1)
    }

    /// Why [`Step::Surveil`] of fetch `n` cannot be taken before step `next`. A line that
    /// ends on it passes the turn.
    fn surveil_problem(&self, n: &str, next: Option<&Step>) -> Option<&'static str> {
        if self.fetch_in_play(n).is_none() {
            Some("it is not in play")
        } else if self.surveil_land().is_none() {
            Some("no surveil land is left in the library")
        } else if self.turn >= self.cutoff {
            Some("your last turn is over by then")
        } else if next.is_some_and(|s| *s != Step::Pass) {
            Some("it has to be the last thing that turn")
        } else {
            None
        }
    }

    fn surveil_fetch(&mut self, fetch: ObjId, land: ObjId) -> Shuffled {
        self.state.rezone(fetch, Zone::Graveyard);
        let shuffled = self.shuffle();
        self.remove_from_lib(land);
        self.state.rezone_onto_battlefield(land, true);
        shuffled
    }

    fn undo_surveil_fetch(&mut self, fetch: ObjId, land: ObjId, shuffled: Shuffled) {
        self.state.rezone(land, Zone::Library);
        self.push_class(land);
        self.unshuffle(shuffled);
        self.state.rezone_onto_battlefield(fetch, false);
    }

    fn surveil_value(&mut self, fetch: ObjId, land: ObjId) -> f64 {
        let shuffled = self.surveil_fetch(fetch, land);
        let mut acc = 0.0;
        self.with_seen(1, 0, &mut |o: &mut Prob, seen: &[ObjId]| {
            let card = seen[0];
            let choice = o.choose();
            o.option();
            let saved = std::mem::replace(&mut o.top, vec![card]);
            let keep = o.value();
            o.top = saved;
            o.option_valued(keep, Some("left the card on top"));
            o.option();
            o.state.rezone(card, Zone::Graveyard);
            let bin = o.value();
            o.state.rezone(card, Zone::Library);
            o.option_valued(bin, Some("put the card in the graveyard"));
            o.chosen(choice);
            keep.max(bin)
        }, &mut |p, v| acc += p * v);
        self.undo_surveil_fetch(fetch, land, shuffled);
        acc
    }

    // ── Explaining ──────────────────────────────────────────────────────────────

    fn mark(&mut self, mark: Mark) {
        let weight = self.weight;
        let t = self.tally.as_mut().expect("explaining");
        let i = t.marks.iter().position(|m| *m == mark).unwrap_or_else(|| {
            t.marks.push(mark);
            t.marks.len() - 1
        });
        add(t.shares.as_mut().expect("inside an option"), i, weight);
    }

    /// The turn, and the step of the line just done (`None` after the turn's draw).
    pub(super) fn here(&self) -> (u32, Option<usize>) {
        let line = self.line.as_deref().unwrap_or(&[]);
        let passes = line[..self.at.min(line.len())].iter().filter(|s| **s == Step::Pass).count() as u32;
        let step = match self.at.checked_sub(1).map(|i| &line[i]) {
            Some(s) if *s != Step::Pass && self.turn - 1 <= passes => Some(self.at - 1),
            _ => None,
        };
        (self.turn, step)
    }

    /// [`Prob::value`] of an unsolved-or-solved position, its shares added to the tally
    /// at the current weight.
    pub(super) fn value_tallied(&mut self, key: u64) -> f64 {
        if self.over_budget || (self.budget > 0 && self.nodes + super::PLAN_WEIGHT * self.det_checks > self.budget) {
            self.over_budget = true;
            return 0.0;
        }
        let known = self.tally.as_ref().and_then(|t| t.by_position.get(&key).cloned());
        let (v, shares) = known.unwrap_or_else(|| {
            let outer = self.tally.as_mut().expect("explaining").shares.replace(Vec::new());
            let weight = std::mem::replace(&mut self.weight, 1.0);
            let v = if self.casts_by_cutoff() {
                let (_, step) = self.here();
                let singles = &self.tally.as_ref().expect("explaining").singles;
                let mut found: Vec<String> = Vec::new();
                let mut classes: Vec<Class> = Vec::new();
                for &id in self.hand.iter().filter(|id| !self.opening.contains(id)) {
                    let class = self.class(id);
                    let single = self.class_of.iter().any(|(&other, &c)| c == class && singles.iter().any(|s| s == self.printed(other)));
                    if single && !classes.contains(&class) {
                        classes.push(class);
                        found.push(self.said(id));
                    }
                }
                found.sort();
                let hits = &mut self.tally.as_mut().expect("explaining").hits;
                classes.into_iter().for_each(|c| if !hits.contains(&c) { hits.push(c) });
                let ending = self.ending(true);
                self.mark(Mark::Hit { turn: self.turn, step, found, finish: ending.finish.clone(), ending });
                1.0
            } else if self.line.is_some() {
                self.follow()
            } else {
                0.0
            };
            self.weight = weight;
            let t = self.tally.as_mut().expect("explaining");
            let shares = std::mem::replace(&mut t.shares, outer).expect("set above");
            t.by_position.insert(key, (v, shares.clone()));
            (v, shares)
        });
        let weight = self.weight;
        if let Some(mine) = self.tally.as_mut().and_then(|t| t.shares.as_mut()) {
            shares.iter().for_each(|&(m, p)| add(mine, m, weight * p));
        }
        v
    }

    /// Opens a choice among options. Each option is bracketed by [`Prob::option`] and
    /// [`Prob::option_valued`]; [`Prob::chosen`] keeps the shares of the best one.
    pub(super) fn choose(&mut self) -> bool {
        let Some(t) = self.tally.as_mut() else { return false };
        let Some(outer) = t.shares.take() else { return false };
        t.open.push((-1.0, Vec::new(), outer));
        true
    }

    pub(super) fn option(&mut self) {
        if let Some(t) = self.tally.as_mut().filter(|t| !t.open.is_empty() && t.shares.is_none()) {
            t.shares = Some(Vec::new());
        }
    }

    pub(super) fn option_valued(&mut self, v: f64, what: Option<&'static str>) {
        if self.tally.as_ref().map_or(true, |t| t.open.is_empty() || t.shares.is_none()) {
            return;
        }
        if let Some(what) = what {
            self.mark(Mark::Chose { step: self.at.saturating_sub(1), what });
        }
        let t = self.tally.as_mut().expect("checked");
        let shares = t.shares.take().expect("checked");
        // Of options worth the same, the one certain of more standards, then sooner.
        let rank = |shares: &Shares| {
            shares.iter().fold((0.0, 0.0), |(met, early), &(m, p)| match &t.marks[m] {
                Mark::Hit { turn, step, ending, .. } => (met + p * ending.meets.iter().filter(|&&b| b).count() as f64, early - p * (1000 * turn + step.map_or(0, |i| 1 + i as u32)) as f64),
                Mark::End(ending) => (met + p * ending.meets.iter().filter(|&&b| b).count() as f64, early - p * 1e6),
                Mark::Chose { .. } => (met, early),
            })
        };
        let best = t.open.last().expect("checked");
        let better = v > best.0 + 1e-12 || (v > best.0 - 1e-12 && rank(&shares) > rank(&best.1));
        if better {
            let best = t.open.last_mut().expect("checked");
            (best.0, best.1) = (v, shares);
        }
    }

    pub(super) fn chosen(&mut self, opened: bool) {
        if !opened {
            return;
        }
        let t = self.tally.as_mut().expect("opened");
        let (_, best, mut outer) = t.open.pop().expect("opened");
        best.iter().for_each(|&(m, p)| add(&mut outer, m, p));
        t.shares = Some(outer);
    }

    /// Run `f` as of the next turn's untap, before its draw.
    fn next_turn<R>(&mut self, f: impl FnOnce(&mut Prob) -> R) -> R {
        let lands: Vec<ObjId> = self.lands_in_play().into_iter().filter(|&id| self.tapped(id)).collect();
        lands.iter().for_each(|&id| { self.state.set_tapped(id, false); });
        let saved = std::mem::take(&mut self.spent);
        self.turn += 1;
        let r = f(self);
        self.turn -= 1;
        self.spent = saved;
        lands.iter().for_each(|&id| { self.state.set_tapped(id, true); });
        r
    }

    /// Library cards that complete the hand if it held one more of them now.
    fn live_outs(&mut self) -> Vec<(String, usize)> {
        let now = std::mem::replace(&mut self.state.current_turn, self.turn as u8);
        let mut outs = Vec::new();
        for c in 1..self.lib.len() {
            if self.lib[c].is_empty() {
                continue;
            }
            let id = self.draw_class(c as Class);
            let hit = self.casts_by_cutoff();
            self.undraw(id);
            for &id in hit.then_some(&self.lib[c]).into_iter().flatten() {
                let name = self.printed(id);
                match outs.iter_mut().find(|o: &&mut (String, usize)| o.0 == name) {
                    Some(o) => o.1 += 1,
                    None => outs.push((name.to_string(), 1)),
                }
            }
        }
        self.state.current_turn = now;
        outs
    }

    /// See the top `cards`; `removed` of them leave the library and `put_back` cards
    /// known to be misses go on top. `None` when all of them were already known.
    fn see(&mut self, top: &mut Top, what: &'static str, cards: usize, removed: usize, put_back: usize) -> Option<Look> {
        let known = top.covered.min(cards);
        let unseen = self.lib_size().saturating_sub(top.taken + top.covered);
        top.covered = top.covered - known + put_back;
        top.taken += removed;
        (cards > known).then(|| Look { step: None, turn: self.turn, what, seen: cards - known, unseen, outs: self.live_outs() })
    }

    /// The sights a look card takes when every card it shows is a miss.
    fn sights(&mut self, f: &Facts, top: &mut Top) -> Vec<Look> {
        let n = |k: u32| k as usize;
        let looks = match f.dig {
            _ if f.tutor => vec![Some(Look { step: None, turn: self.turn, what: "tutor", seen: 0, unseen: 0, outs: Vec::new() })],
            Some(DigShape::DrawPutBack { draw, put_back }) => vec![self.see(top, "look", n(draw), n(draw - put_back), n(put_back))],
            Some(DigShape::LookMayShuffleDraw { look }) => {
                let first = self.see(top, "look", n(look), 0, 0);
                top.covered = 0;
                vec![first, self.see(top, "shuffle", 1, 1, 0)]
            }
            Some(DigShape::SurveilDraw { n: k }) | Some(DigShape::ScryDraw { n: k }) => vec![self.see(top, "look", n(k) + 1, n(k) + 1, 0)],
            Some(DigShape::DigTake { n: k, .. }) => vec![self.see(top, "look", n(k), n(k), 0)],
            None => vec![self.see(top, "look", 1, 1, 0)],
        };
        looks.into_iter().flatten().collect()
    }

    /// The draws for the turns after this one, to the cutoff.
    fn later_draws(&mut self, mut top: Top) -> Vec<Look> {
        if self.turn >= self.cutoff {
            return Vec::new();
        }
        self.next_turn(|p| {
            p.frame();
            let mut looks: Vec<Look> = p.see(&mut top, "draw", 1, 1, 0).into_iter().collect();
            looks.extend(p.later_draws(top));
            looks
        })
    }

    /// [`Prob::try_line`] for the positions it passes through.
    pub(super) fn walk(&mut self, line: &[Step]) {
        self.try_line(line, Top::default());
    }

    /// Walk `line` drawing nothing: per step, what stops it, then one more entry for
    /// the turns after the line. Of the ways to pay, the one that leaves the fewest
    /// steps stopped.
    fn try_line(&mut self, line: &[Step], mut top: Top) -> Vec<Note> {
        self.frame();
        let Some((step, rest)) = line.split_first() else { return vec![Note { problem: None, looks: self.later_draws(top) }] };
        let seeing = |looks: Vec<Look>, mut tail: Vec<Note>| {
            tail.insert(0, Note { problem: None, looks });
            tail
        };
        let with = |why: Option<&str>, mut tail: Vec<Note>| {
            tail.insert(0, Note { problem: why.map(str::to_string), looks: Vec::new() });
            tail
        };
        let stuck = |o: &Vec<Note>| o.iter().filter(|n| n.problem.is_some()).count();
        match step {
            Step::Pass => {
                if self.turn >= self.cutoff {
                    let tail = self.try_line(rest, top);
                    return with(Some("that is past your turn limit"), tail);
                }
                let (looks, tail) = self.next_turn(|p| {
                    let looks: Vec<Look> = p.see(&mut top, "draw", 1, 1, 0).into_iter().collect();
                    (looks, p.try_line(rest, top))
                });
                seeing(looks, tail)
            }
            Step::Land(n) => {
                let Some(id) = self.held(n) else {
                    let tail = self.try_line(rest, top);
                    return with(Some("it is not in hand"), tail);
                };
                if self.spent.land_drop_used {
                    let tail = self.try_line(rest, top);
                    return with(Some("a land was already played this turn"), tail);
                }
                self.play_land(id);
                let tail = self.try_line(rest, top);
                self.unplay_land(id);
                with(None, tail)
            }
            Step::Crack(n) => {
                let mut best: Option<Vec<Note>> = None;
                if let Some(fetch) = self.fetch_in_play(n) {
                    for color in self.colors_found() {
                        if let Some((target, shuffled)) = self.crack(fetch, color) {
                            let tail = self.try_line(rest, Top { covered: 0, ..top });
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
                        let tail = self.try_line(rest, top);
                        with(Some("it is not in play"), tail)
                    }
                }
            }
            Step::Surveil(n) => {
                if let Some(why) = self.surveil_problem(n, rest.first()) {
                    let tail = self.try_line(rest, top);
                    return with(Some(why), tail);
                }
                let (fetch, land) = (self.fetch_in_play(n).expect("checked"), self.surveil_land().expect("checked"));
                let shuffled = self.surveil_fetch(fetch, land);
                top.covered = 0;
                let looks: Vec<Look> = self.next_turn(|p| p.see(&mut top, "surveil", 1, 1, 0)).into_iter().collect();
                let tail = self.try_line(rest, top);
                self.undo_surveil_fetch(fetch, land, shuffled);
                seeing(looks, tail)
            }
            Step::Cast(n) => {
                let Some(id) = self.held(n) else {
                    let tail = self.try_line(rest, top);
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
                let mut best: Option<Vec<Note>> = None;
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
                        let mut top = top;
                        let stripped = p.stripped;
                        p.stripped |= strip;
                        let looks = if strip { Vec::new() } else { p.sights(&f, &mut top) };
                        let tail = seeing(looks, p.try_line(rest, top));
                        p.stripped = stripped;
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
                    Some(tail) => tail,
                    None => {
                        let why = if strip { "no black mana is left for it" } else if f.sac_cycle { "there is no land to sacrifice" } else { "there is no mana left for it" };
                        let tail = self.try_line(rest, top);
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
    let library = q.library();
    let blanks: Vec<usize> = (0..library.len()).filter(|&i| !q.catalog[&library[i]].is_land()).collect();
    let find = |k: usize| {
        let mut lib = library.clone();
        for c in lib.iter_mut() {
            if !q.catalog[c.as_str()].is_land() {
                *c = INERT.to_string();
            }
        }
        blanks.iter().take(k).for_each(|&i| lib[i] = "Doomsday".to_string());
        let bottom: Vec<String> = q.bottom.iter().map(|c| if q.catalog[c.as_str()].is_land() { c.clone() } else { INERT.to_string() }).collect();
        let mut p = Prob::for_hit(q.catalog, q.hand, &lib, &bottom, q.cutoff, Hit::Find(vec!["Doomsday".to_string()]), false);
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
            ("Force of Will", 4), ("Ponder", 4), ("Murktide Regent", 4), ("Thoughtseize", 4), ("Orcish Bowmasters", 25),
            ("Undercity Sewers", 1),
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
                "surveil" => Step::Surveil(card.to_string()),
                _ => Step::Pass,
            })
            .collect()
    }

    fn ask<R>(hit: Hit, f: impl FnOnce(&Question) -> R) -> R {
        let (catalog, deck, hand) = (build_catalog(), deck(), HAND.map(String::from));
        f(&Question { catalog: &catalog, deck: &deck, hand: &hand, bottom: &[], cutoff: 2, on_play: true, hit, land_looks: true })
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
            let p = ask(hit, |q| q.scorer(&[]).drawing(false, 0).score(&l, 0)).p;
            assert!((p - exact).abs() < 1e-9, "{p} {exact}");
        }
        let rituals = 1.0 - miss(52, 4, 3) * miss(52, 4, 2);
        let p = ask(Hit::Cast, |q| q.scorer(&["Lotus Petal".to_string()]).drawing(false, 0).score(&l, 0)).p;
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
        let p = ask(Hit::Cast, |q| q.scorer(&[]).drawing(false, 0).score(&l, 0)).p;
        let drawn = 6.0 / 52.0;
        let exact = drawn + (1.0 - drawn) * (1.0 - miss(51, 4, 3) * miss(51, 4, 1));

        assert!((p - exact).abs() < 1e-9, "{p} {exact}");
    }

    /// The surveil keeps an out or bins a miss, so turn 2 draws a second card.
    #[test]
    fn a_surveil_land_at_end_of_turn_is_a_look() {
        let l = line(&[("land", "Polluted Delta"), ("surveil", "Polluted Delta"), ("pass", ""), ("land", "Underground Sea")]);
        let p = ask(Hit::Cast, |q| q.scorer(&[]).drawing(false, 0).score(&l, 0)).p;
        let exact = 1.0 - miss(52, 6, 2);
        assert!((p - exact).abs() < 1e-9, "{p} {exact}");
        let ends = line(&[("land", "Polluted Delta"), ("surveil", "Polluted Delta")]);
        assert_eq!(ask(Hit::Cast, |q| q.problems(&ends)), vec![None, None]);
        let passed = line(&[("land", "Polluted Delta"), ("surveil", "Polluted Delta"), ("pass", "")]);
        assert_eq!(ask(Hit::Cast, |q| q.scorer(&[]).score(&ends, 0).p), ask(Hit::Cast, |q| q.scorer(&[]).score(&passed, 0).p));
        let mid_turn = line(&[("land", "Polluted Delta"), ("surveil", "Polluted Delta"), ("cast", "Ponder")]);
        assert_eq!(ask(Hit::Cast, |q| q.problems(&mid_turn))[1].as_deref(), Some("it has to be the last thing that turn"));
        let then_ponder = [l, line(&[("cast", "Ponder")])].concat();
        assert!(ask(Hit::Cast, |q| q.lines()).contains(&then_ponder));
    }

    /// With one-card outs only, the product of the looks' misses is the line's number.
    #[test]
    fn the_looks_of_a_line_multiply_to_its_miss() {
        let est = |l: &[Step]| {
            let e = ask(Hit::Cast, |q| q.scorer(&[]).drawing(false, 0).explain(l, &[], 0));
            let looks = e.looks.expect("no tutor");
            let outs = |l: &Look| l.outs.iter().map(|o| o.1 as u32).sum::<u32>();
            (e.p, 1.0 - looks.iter().map(|l| miss(l.unseen as u32, outs(l), l.seen as u32)).product::<f64>(), looks)
        };
        let (p, e, looks) = est(&line(&[("land", "Polluted Delta"), ("crack", "Polluted Delta"), ("cast", "Ponder")]));
        assert!((p - e).abs() < 1e-9, "{p} {e}");
        assert_eq!(looks.iter().map(|l| (l.step, l.what, l.seen, l.unseen)).collect::<Vec<_>>(), [(Some(2), "look", 3, 52), (Some(2), "shuffle", 1, 52), (None, "draw", 1, 51)]);
        let (p, e, looks) = est(&line(&[("land", "Polluted Delta"), ("surveil", "Polluted Delta"), ("pass", ""), ("land", "Underground Sea")]));
        assert!((p - e).abs() < 1e-9, "{p} {e}");
        assert_eq!(looks.iter().map(|l| (l.what, l.unseen)).collect::<Vec<_>>(), [("surveil", 52), ("draw", 51)]);
        // Ponder on turn 2 taps a land: a Petal found by it is too late.
        let (_, _, looks) = est(&line(&[("land", "Polluted Delta"), ("crack", "Polluted Delta"), ("pass", ""), ("land", "Underground Sea"), ("cast", "Ponder")]));
        assert_eq!(looks.iter().map(|l| l.outs.len()).collect::<Vec<_>>(), [2, 1, 1]);
        assert_eq!(looks[0].turn, 2);
    }

    /// A bottomed Ritual is no out until a fetch shuffles it back in.
    #[test]
    fn a_bottomed_card_is_drawn_only_after_a_shuffle() {
        let (catalog, deck) = (build_catalog(), deck());
        let hand = ["Doomsday", "Underground Sea", "Polluted Delta", "Force of Will", "Murktide Regent", "Thoughtseize"].map(String::from);
        let bottom = ["Dark Ritual".to_string()];
        let q = Question { catalog: &catalog, deck: &deck, hand: &hand, bottom: &bottom, cutoff: 2, on_play: true, hit: Hit::Cast, land_looks: true };
        let still = line(&[("land", "Underground Sea"), ("pass", ""), ("land", "Polluted Delta")]);
        let p = q.scorer(&[]).drawing(false, 0).score(&still, 0).p;
        assert!((p - 5.0 / 53.0).abs() < 1e-9, "{p}");
        let shuffled = line(&[("land", "Polluted Delta"), ("crack", "Polluted Delta"), ("pass", ""), ("land", "Underground Sea")]);
        let p = q.scorer(&[]).drawing(false, 0).score(&shuffled, 0).p;
        assert!((p - 6.0 / 53.0).abs() < 1e-9, "{p}");
        assert_eq!(q.outs().iter().map(|o| o.1).sum::<u32>(), 5);
    }

    #[test]
    fn a_tutor_can_be_held_and_is_never_the_last_look() {
        let catalog = build_catalog();
        let mut deck = deck();
        deck.extend([("Personal Tutor", 2), ("Street Wraith", 3), ("Island", 1)].map(|(n, k)| (n.to_string(), k, "main".to_string())));
        let hand = ["Street Wraith", "Personal Tutor", "Island", "Lotus Petal", "Lotus Petal", "Thoughtseize"].map(String::from);
        let q = Question { catalog: &catalog, deck: &deck, hand: &hand, bottom: &[], cutoff: 2, on_play: true, hit: Hit::Cast, land_looks: true };
        let lines = q.lines();
        let held = line(&[("land", "Island"), ("cast", "Street Wraith")]);
        assert!(lines.contains(&held), "{lines:?}");
        assert!(lines.iter().all(|l| l.last() != Some(&Step::Cast("Personal Tutor".to_string())) || !l.contains(&Step::Pass)), "{lines:?}");
        let mut scorer = q.scorer(&[]).drawing(false, 0);
        let dead_last = line(&[("land", "Island"), ("cast", "Street Wraith"), ("pass", ""), ("cast", "Personal Tutor")]);
        assert_eq!(scorer.score(&held, 0).p, scorer.score(&dead_last, 0).p);
        let e = scorer.explain(&held, &[], 0);
        let after_wraith = e.stages.iter().find(|s| s.step == Some(1)).expect("the Wraith finds mana");
        let (finish, _) = &after_wraith.finishes[0];
        assert!(finish.contains(&(1, "Personal Tutor".to_string())) && finish.contains(&(2, "Doomsday".to_string())), "{finish:?}");
        for s in &e.stages {
            assert!((s.finishes.iter().map(|f| f.1).sum::<f64>() - s.p).abs() < 1e-12);
            assert!((s.found.iter().map(|f| f.1).sum::<f64>() - s.p).abs() < 1e-12);
        }
        let e = scorer.explain(&held, &["Underground Sea".to_string(), "Polluted Delta".to_string(), "Dark Ritual".to_string()], 0);
        let on_wraith: Vec<&str> = e.stages.iter().find(|s| s.step == Some(1)).expect("as above").found.iter().flat_map(|(f, _)| f.iter().map(String::as_str)).collect();
        assert!(on_wraith.contains(&"Polluted Delta") && on_wraith.contains(&"Dark Ritual"), "{on_wraith:?}");
        assert!(e.hits.contains(&("Dark Ritual".to_string(), 4)), "{:?}", e.hits);
    }

    /// Per line of `hand`: the score and the explanation's total with cards merged, against
    /// the score with none merged.
    fn merging_changes_no_line(hand: &[&str], hit: Hit, on_play: bool) {
        let catalog = build_catalog();
        let mut deck = deck();
        deck.extend([("Personal Tutor", 2), ("Street Wraith", 3), ("Island", 1), ("Lion's Eye Diamond", 1), ("Brainstorm", 4)].map(|(n, k)| (n.to_string(), k, "main".to_string())));
        deck.retain(|d| d.0 != "Orcish Bowmasters");
        deck.push(("Orcish Bowmasters".to_string(), 12, "main".to_string()));
        let hand: Vec<String> = hand.iter().map(|c| c.to_string()).collect();
        let q = Question { catalog: &catalog, deck: &deck, hand: &hand, bottom: &[], cutoff: 2, on_play, hit, land_looks: true };
        let (mut merged, mut each) = (q.scorer(&[]).drawing(false, 0), q.scorer(&[]).drawing(false, 0));
        each.prob.exhaustive = true;
        for l in q.lines().iter().take(8) {
            let (a, b) = (merged.score(l, 0).p, each.score(l, 0).p);
            assert!((a - b).abs() < 1e-12, "{l:?} merged {a} each {b}");
            assert!((merged.explain(l, &[], 0).p - b).abs() < 1e-12, "{l:?}");
        }
    }

    const TUTOR: [&str; 6] = ["Street Wraith", "Personal Tutor", "Island", "Lotus Petal", "Lotus Petal", "Thoughtseize"];

    #[test]
    fn merging_cards_that_cannot_matter_changes_no_line() {
        merging_changes_no_line(&TUTOR, Hit::Cast, true);
    }

    #[test]
    #[ignore = "ten seconds: run after changing what is merged at a draw (Prob::relevant_here and below)"]
    fn merging_changes_no_line_protected_or_on_the_draw() {
        merging_changes_no_line(&TUTOR, Hit::Protected, true);
        merging_changes_no_line(&HAND, Hit::Cast, true);
        merging_changes_no_line(&HAND, Hit::Cast, false);
    }

    #[test]
    fn a_hand_one_card_short_casts_the_looks_it_draws() {
        let (catalog, mut deck, hand) = (build_catalog(), deck(), HAND.map(String::from));
        deck.extend([("Street Wraith", 3), ("Brainstorm", 4), ("Lion's Eye Diamond", 1), ("Personal Tutor", 2)].map(|(n, k)| (n.to_string(), k, "main".to_string())));
        deck.retain(|d| d.0 != "Orcish Bowmasters");
        deck.push(("Orcish Bowmasters".to_string(), 15, "main".to_string()));
        for on_play in [true, false] {
            let q = Question { catalog: &catalog, deck: &deck, hand: &hand, bottom: &[], cutoff: 2, on_play, hit: Hit::Cast, land_looks: true };
            for l in q.lines().iter().take(4) {
                let exact = q.scorer(&[]).drawing(false, 0).score(l, 0).p;
                let singles = q.scorer(&[]).drawing(true, 0).score(l, 0).p;
                let drawn = q.scorer(&[]).score(l, 0).p;
                // Two-card completions are all that singles leave out.
                assert!(singles <= exact + 1e-12 && exact - singles < 0.005, "{l:?} {singles} {exact}");
                assert!(drawn > singles, "{l:?} {drawn} {singles}");
                let e = q.scorer(&[]).explain(l, &[], 0);
                assert!(e.p >= drawn - 1e-12 && e.p - drawn < 0.005, "{l:?} {} {drawn}", e.p);
                assert!((e.continuations.iter().map(|c| c.p).sum::<f64>() - 1.0).abs() < 1e-9, "{l:?}");
                assert!((e.continuations.iter().filter(|c| c.hit.is_some()).map(|c| c.p).sum::<f64>() - e.p).abs() < 1e-9, "{l:?}");
            }
        }
    }

    fn turbo() -> Vec<(String, i32, String)> {
        [
            ("Cavern of Souls", 1), ("Island", 1), ("Marsh Flats", 1), ("Misty Rainforest", 1), ("Polluted Delta", 4), ("Scalding Tarn", 2), ("Swamp", 1),
            ("Undercity Sewers", 1), ("Underground Sea", 4), ("Street Wraith", 3), ("Thassa's Oracle", 2), ("Brainstorm", 4), ("Consider", 1), ("Dark Ritual", 4),
            ("Daze", 3), ("Doomsday", 4), ("Duress", 1), ("Edge of Autumn", 2), ("Flow State", 4), ("Force of Will", 4), ("Personal Tutor", 2), ("Ponder", 4),
            ("Thoughtseize", 3), ("Lion's Eye Diamond", 1), ("Lotus Petal", 2),
        ].map(|(n, k)| (n.to_string(), k, "main".to_string())).to_vec()
    }

    /// The one card that completes this hand alone is a Tutor, two copies; Doomsday with
    /// a Ritual is likelier, and a search that counts single cards only never sees it.
    #[test]
    fn a_hand_one_card_short_is_worth_its_finishes_of_two_drawn_cards() {
        let (catalog, deck) = (build_catalog(), turbo());
        let hand = ["Ponder", "Flow State", "Lotus Petal", "Lion's Eye Diamond", "Polluted Delta", "Force of Will", "Daze"].map(String::from);
        let q = Question { catalog: &catalog, deck: &deck, hand: &hand, bottom: &[], cutoff: 2, on_play: true, hit: Hit::Cast, land_looks: false };
        assert!(!q.outs().is_empty());
        let l = line(&[("land", "Polluted Delta"), ("crack", "Polluted Delta"), ("cast", "Ponder"), ("pass", ""), ("cast", "Flow State")]);
        let focused = q.scorer(&[]).drawing(true, DRAWN_LOOKS).score(&l, 0).p;
        let wide = q.scorer(&[]).drawing(false, 0).score(&l, 0).p;
        assert!(wide > focused + 0.1, "{wide} {focused}");
        assert_eq!(q.scorer(&[]).score(&l, 0).p, wide);
        assert!((q.scorer(&[]).explain(&l, &[], 0).p - wide).abs() < 1e-12);
    }

    /// Paying for a drawn look by cracking a fetchland can take the library's last land of a kind.
    #[test]
    fn a_drawn_look_paid_for_with_a_fetchland_is_weighed_against_the_library_left() {
        let (catalog, deck) = (build_catalog(), turbo());
        let hand = ["Dark Ritual", "Lion's Eye Diamond", "Polluted Delta", "Polluted Delta", "Ponder", "Underground Sea", "Underground Sea"].map(String::from);
        let q = Question { catalog: &catalog, deck: &deck, hand: &hand, bottom: &[], cutoff: 2, on_play: true, hit: Hit::Cast, land_looks: false };
        let mut scorer = q.scorer(&[]);
        let best = q.lines().iter().map(|l| scorer.score(l, 0).p).fold(0.0, f64::max);
        assert!(best > 0.4, "{best}");
    }

    /// With protection asked for and hardly a blank in the list, the cards merged at a draw
    /// are mostly counters and discard. Drawn as themselves they would protect every hit.
    #[test]
    fn a_merged_card_is_drawn_as_a_blank() {
        let catalog = build_catalog();
        let deck = turbo();
        let hand = ["Misty Rainforest", "Polluted Delta", "Swamp", "Doomsday", "Personal Tutor", "Ponder", "Thoughtseize"].map(String::from);
        let q = Question { catalog: &catalog, deck: &deck, hand: &hand, bottom: &[], cutoff: 2, on_play: true, hit: Hit::Protected, land_looks: true };
        // Ponder with the turn's only land, so a Petal it finds leaves nothing for Thoughtseize.
        let l = line(&[("land", "Polluted Delta"), ("crack", "Polluted Delta"), ("cast", "Ponder")]);
        let exact = q.scorer(&[]).drawing(false, 0).score(&l, 0).p;
        let singles = q.scorer(&[]).drawing(true, 0).score(&l, 0).p;
        assert!(singles <= exact + 1e-12, "{singles} {exact}");
        let e = q.scorer(&[]).drawing(true, DRAWN_LOOKS).explain(&l, &[], 0);
        assert!(e.continuations.iter().all(|c| !c.used.iter().chain(c.drew.iter().map(|d| &d.2)).chain(c.finish.iter().map(|f| &f.1)).any(|n| n.contains(INERT))));
        // What a drawn look found is told from what the turn's draw gave.
        let brainstorm = e.continuations.iter().find(|c| c.via == ["Brainstorm"] && c.used.len() == 3).expect("Brainstorm drawn and cast");
        assert!(brainstorm.drew.iter().all(|d| (d.2 == "Brainstorm") == d.3.is_none()), "{:?}", brainstorm.drew);
        // Without land_looks, Edge of Autumn is cycled in a finish but never to dig.
        assert!(e.continuations.iter().any(|c| c.via == ["Edge of Autumn"]));
        let kept = Question { land_looks: false, ..q };
        let k = kept.scorer(&[]).drawing(true, DRAWN_LOOKS).explain(&l, &[], 0);
        assert!(k.p < e.p && k.continuations.iter().all(|c| c.via != ["Edge of Autumn"]));
        assert!(k.continuations.iter().any(|c| c.finish.iter().any(|f| f.1 == "cycle Edge of Autumn")));
        // One Ritual is enough with both lands untapped, so a play that has one needs nothing else it drew.
        for c in e.continuations.iter().filter(|c| c.hit.is_some() && c.via.is_empty() && c.used.iter().any(|n| n == "Dark Ritual")) {
            assert_eq!(c.used, ["Dark Ritual"], "{:?}", c.finish);
        }
    }

    #[test]
    fn the_continuations_of_a_line_are_all_its_endings() {
        for hit in [Hit::Cast, Hit::Protected] {
            let lines = ask(hit.clone(), |q| q.lines());
            for l in lines.iter().take(6) {
                let (p, e) = ask(hit.clone(), |q| (q.scorer(&[]).drawing(false, 0).score(l, 0).p, q.scorer(&[]).drawing(false, 0).explain(l, &[], 0)));
                assert!((e.p - p).abs() < 1e-12, "{l:?}");
                assert!((e.continuations.iter().map(|c| c.p).sum::<f64>() - 1.0).abs() < 1e-9, "{l:?}");
                assert!((e.continuations.iter().filter(|c| c.hit.is_some()).map(|c| c.p).sum::<f64>() - p).abs() < 1e-9, "{l:?}");
                let goal = if hit == Hit::Cast { 1 } else { 3 };
                assert!(e.continuations.iter().all(|c| c.hit.is_none() || c.meets[goal]), "{l:?}");
                for c in e.continuations.iter().filter(|c| c.hit.is_some()) {
                    let mut drew: Vec<&String> = c.drew.iter().map(|d| &d.2).collect();
                    drew.sort();
                    assert!(!e.coarse);
                    assert_eq!(drew, c.used.iter().collect::<Vec<_>>(), "{l:?}");
                    let (turn, step) = c.hit.unwrap();
                    assert!(c.drew.iter().all(|d| d.0 < turn || (d.0 == turn && (d.1.is_none() || step.is_some_and(|s| d.1 <= Some(s))))), "{l:?} {c:?}");
                }
            }
        }
        // Asked for turn 1, a Ritual off the Ponder is short of it and certain for turn 2.
        let (catalog, deck, hand) = (build_catalog(), deck(), HAND.map(String::from));
        let q = Question { catalog: &catalog, deck: &deck, hand: &hand, bottom: &[], cutoff: 1, on_play: true, hit: Hit::Cast, land_looks: true };
        let ponder = line(&[("land", "Underground Sea"), ("cast", "Ponder")]);
        let e = q.scorer(&[]).drawing(false, 0).explain(&ponder, &[], 0);
        let ritual = e.continuations.iter().find(|c| c.used == ["Dark Ritual"]).expect("a Ritual found");
        assert_eq!((ritual.hit, ritual.meets[0], ritual.meets[1]), (None, false, true));
        assert!(ritual.finish.contains(&(2, "Doomsday".to_string())), "{:?}", ritual.finish);
    }

    #[test]
    fn an_explanation_accounts_for_the_whole_probability() {
        let singles = ["Dark Ritual".to_string(), "Lotus Petal".to_string()];
        let lines = ask(Hit::Cast, |q| q.lines());
        for l in &lines {
            let (p, e) = ask(Hit::Cast, |q| (q.scorer(&[]).drawing(false, 0).score(l, 0).p, q.scorer(&[]).drawing(false, 0).explain(l, &singles, 0)));
            let by_stage: f64 = e.stages.iter().map(|s| s.p).sum();
            let by_card: f64 = e.found.iter().map(|f| f.1).sum();
            assert!((e.p - p).abs() < 1e-9 && (by_stage - p).abs() < 1e-9 && (by_card - p).abs() < 1e-9, "{l:?} {p} {e:?}");
        }
        let ponder = line(&[("land", "Polluted Delta"), ("crack", "Polluted Delta"), ("cast", "Ponder")]);
        let e = ask(Hit::Cast, |q| q.scorer(&[]).drawing(false, 0).explain(&ponder, &singles, 0));
        let seen = 1.0 - miss(52, 6, 3);
        let shares: Vec<(u32, Option<usize>, f64)> = e.stages.iter().map(|s| (s.turn, s.step, s.p)).collect();
        // A miss is shuffled away; the shuffled draw is Ponder's, the next is turn 2's.
        let want = [(1, Some(2), seen + (1.0 - seen) * 6.0 / 52.0), (2, None, (1.0 - seen) * 46.0 / 52.0 * 6.0 / 51.0)];
        assert_eq!(shares.len(), 2, "{shares:?}");
        for (got, want) in shares.iter().zip(want) {
            assert!(got.0 == want.0 && got.1 == want.1 && (got.2 - want.2).abs() < 1e-9, "{shares:?}");
        }
        assert!(e.choices.iter().any(|&(step, what, p)| step == 2 && what == "shuffled and drew" && (p - (1.0 - seen)).abs() < 1e-9), "{:?}", e.choices);
    }

    #[test]
    fn a_step_that_cannot_be_taken_says_why() {
        let l = line(&[("cast", "Ponder"), ("land", "Underground Sea"), ("land", "Polluted Delta")]);
        let problems = ask(Hit::Cast, |q| q.problems(&l));
        assert_eq!(problems.iter().map(Option::is_some).collect::<Vec<_>>(), [true, false, true], "{problems:?}");
    }
}
