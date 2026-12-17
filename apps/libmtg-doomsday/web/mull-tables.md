---
title: The mulligan tables — guaranteed hands, keep values, Serum Powder
---

This is the reference page for the mulligan numbers: every ladder recomputed with the current machinery, for the tempo list, the turbo list and a Serum Powder list, with the two things the [earlier page](../mull-ladder-11-09-26/) could not do — put a value on a hand that is *not* guaranteed, and model Serum Powder. The short version: keep guaranteed hands, mulligan the rest, and read every number below as about two points low if you also keep the rare speculative four.

::: howto
**How the numbers are made**

- **Planner.** "Guaranteed by turn T" means the planner finds a sequence of plays from the cards in hand that casts Doomsday by turn T with no draws. It works backwards from "Doomsday on the stack with BBB paid" through the land drops, fetches, Petals, rituals, a Personal Tutor staging Doomsday for a draw it also arranges, a cycler or cantrip drawing a known top, and LED cracked under a draw. The goldfish pilot executes exactly that sequence; a step the engine refuses is counted, and the count is zero on these lists.
- **Ladder.** A London mulligan to *s* cards keeps any *s* of the seven, so "a guaranteed keep exists at *s*" means some *s*-card subset has a plan. 200,000 fresh sevens per rule; the chance of reaching a guaranteed hand before the forced 3 is `1 − Π_s (1 − P(qualify at s))`, and `V(s)` — the chance of getting there from *s* cards — is the same product started at *s*.
- **Keep value.** The exact question at *s* cards is whether this hand is worth more than mulliganing on. For that, a hand's probability of casting by the cutoff is computed exactly over its own looks — each cantrip, cycler or tutor with every way of paying it, land drops, fetch shuffles, the turn boundary — with the planner deciding every leaf, and the optimal rule is "keep iff the best *s*-card keep beats V(s−1)". A cantrip drawn during the game is never cast, which makes these a slight underestimate of the full game (0.2 points at turn 1, measured against the full search). Sampling error about ±1.5 points at 800 sevens.
- **Speed.** P(cast on each turn) is the goldfish pilot, 10,000 games, keeping only guaranteed-by-T2 hands down to 3 and playing the forced threes out. The pilot does not use Serum Powder.
- **Lists.** `tempo-ew` — the Eternal Weekend tempo list (2 Street Wraith, 2 Edge of Autumn, no Tutor); `tempo-fon` — the same with 2 Force of Negation for 2 Tamiyo; `turbo` — 3 Personal Tutor, 4 Doomsday, 3 Petal, LED, 2 Edge, 3 Wraith; `powder` — 4 Personal Tutor, 4 Serum Powder, 2 Cabal Ritual, 4 Petal, 3 Wraith, 2 Unmask; `powder-duds` — the Powder list with its four Tutors replaced by Tamiyo.
:::

## 1 — Is "keep only guaranteed hands" the right rule?

Before the ladders, the question they rest on. The optimal keep rule (keep when the hand's exact probability beats mulliganing) against the guaranteed-only rule, on the same sampled sevens:

| | V(7) optimal | V(7) guaranteed-only | gain | where the speculative keeps are |
|---|---:|---:|---:|---|
| tempo, cast by T1, play (1,646 sevens) | 50.8% | 50.2% | +0.6 | 8% of deals are a four worth > 14% |
| turbo, cast by T2, play (800) | 76.2% | 74.7% | +1.5 | 15% of deals are a four worth > 46% |
| turbo, cast by T2, draw (800) | 80.3% | 79.5% | +0.8 | 12% of deals are a four worth > 52% |

At seven and six cards the bar for a speculative keep is V(6) or V(5) — 44–69% depending on the list — and only one non-guaranteed seven in a few hundred clears it (a `Sea Sea Ponder Brainstorm Doomsday` is 63% by T2 on the play; not enough). The speculative keeps that exist are fours: Doomsday + Ritual + a free look at ~29%, Doomsday + Petal + Petal + Brainstorm at 36%, against a mulligan to three worth 14–35%.

> **Takeaway:** guaranteed-or-mulligan is within two points of optimal at every size on every list measured. The ladders below are that rule; add about two points for the optimal one, nearly all of it at four cards.

## 2 — Guaranteed-hand ladders

**tempo-ew** — P(qualify at s) / V(s), V(s) = chance of reaching a guaranteed hand from s cards:

| cards | T1 | T2 | T1 or two-piece | T2 or two-piece | T1 protected | T2 protected |
|---|---:|---:|---:|---:|---:|---:|
| 7 | 12.0% / 47.2% | 14.5% / 53.1% | 14.8% / 54.9% | 16.9% / 59.3% | 5.0% / 15.6% | 7.6% / 23.8% |
| 6 | 12.0% / 40.0% | 14.5% / 45.2% | 14.8% / 47.1% | 16.9% / 51.0% | 5.0% / 11.1% | 7.6% / 17.6% |
| 5 | 12.0% / 31.8% | 14.5% / 35.9% | 14.8% / 37.9% | 16.9% / 41.0% | 4.9% / 6.5% | 7.2% / 10.9% |
| 4 | 12.0% / 22.5% | 14.5% / 25.0% | 14.8% / 27.2% | 16.9% / 29.0% | 1.7% / 1.7% | 4.0% / 4.0% |
| 3 | 11.9% / 11.9% | 12.2% / 12.2% | 14.6% / 14.6% | 14.6% / 14.6% | 0.0% / 0.0% | 0.0% / 0.0% |

- Qualifying sevens by line — T1: T1 100.0%  T2 0.0%  T3 0.0%; T2: T1 82.9%  T2 17.1%  T3 0.0%.

**tempo-fon** — P(qualify at s) / V(s), V(s) = chance of reaching a guaranteed hand from s cards:

| cards | T1 | T2 | T1 or two-piece | T2 or two-piece | T1 protected | T2 protected |
|---|---:|---:|---:|---:|---:|---:|
| 7 | 12.0% / 47.2% | 14.5% / 53.1% | 14.8% / 54.9% | 16.9% / 59.3% | 6.0% / 18.3% | 8.6% / 26.3% |
| 6 | 12.0% / 40.0% | 14.5% / 45.2% | 14.8% / 47.1% | 16.9% / 51.0% | 6.0% / 13.1% | 8.6% / 19.3% |
| 5 | 12.0% / 31.8% | 14.5% / 35.9% | 14.8% / 37.9% | 16.9% / 41.0% | 6.0% / 7.5% | 8.1% / 11.7% |
| 4 | 12.0% / 22.5% | 14.5% / 25.0% | 14.8% / 27.2% | 16.9% / 29.0% | 1.7% / 1.7% | 4.0% / 4.0% |
| 3 | 11.9% / 11.9% | 12.2% / 12.2% | 14.6% / 14.6% | 14.6% / 14.6% | 0.0% / 0.0% | 0.0% / 0.0% |

- Qualifying sevens by line — T1: T1 100.0%  T2 0.0%  T3 0.0%; T2: T1 82.9%  T2 17.1%  T3 0.0%.

**turbo** — P(qualify at s) / V(s), V(s) = chance of reaching a guaranteed hand from s cards:

| cards | T1 | T2 | T1 or two-piece | T2 or two-piece | T1 protected | T2 protected |
|---|---:|---:|---:|---:|---:|---:|
| 7 | 14.4% / 52.3% | 25.0% / 74.0% | 16.7% / 58.5% | 27.1% / 77.3% | 6.3% / 19.4% | 13.5% / 38.3% |
| 6 | 14.4% / 44.4% | 25.0% / 65.4% | 16.7% / 50.2% | 27.1% / 68.9% | 6.3% / 13.9% | 13.5% / 28.7% |
| 5 | 14.3% / 35.0% | 25.0% / 53.8% | 16.7% / 40.2% | 27.1% / 57.4% | 5.9% / 8.2% | 12.2% / 17.5% |
| 4 | 13.6% / 24.2% | 24.6% / 38.4% | 16.0% / 28.2% | 26.6% / 41.6% | 2.4% / 2.4% | 6.1% / 6.1% |
| 3 | 12.2% / 12.2% | 18.3% / 18.3% | 14.6% / 14.6% | 20.4% / 20.4% | 0.0% / 0.0% | 0.0% / 0.0% |

- Qualifying sevens by line — T1: T1 100.0%  T2 0.0%  T3 0.0%; T2: T1 57.4%  T2 42.6%  T3 0.0%.

**powder** — P(qualify at s) / V(s), V(s) = chance of reaching a guaranteed hand from s cards:

| cards | T1 | T2 | T1 or two-piece | T2 or two-piece | T1 protected | T2 protected |
|---|---:|---:|---:|---:|---:|---:|
| 7 | 16.7% / 57.3% | 33.4% / 84.2% | 22.8% / 71.2% | 37.4% / 88.8% | 6.9% / 21.2% | 15.8% / 42.7% |
| 6 | 16.7% / 48.7% | 33.4% / 76.3% | 22.8% / 62.7% | 37.4% / 82.1% | 6.9% / 15.4% | 15.8% / 31.9% |
| 5 | 16.6% / 38.5% | 33.4% / 64.3% | 22.7% / 51.7% | 37.4% / 71.3% | 6.3% / 9.1% | 13.8% / 19.1% |
| 4 | 15.8% / 26.2% | 33.1% / 46.4% | 21.9% / 37.5% | 37.1% / 54.2% | 3.0% / 3.0% | 6.2% / 6.2% |
| 3 | 12.4% / 12.4% | 19.9% / 19.9% | 20.0% / 20.0% | 27.2% / 27.2% | 0.0% / 0.0% | 0.0% / 0.0% |

- Qualifying sevens by line — T1: T1 100.0%  T2 0.0%  T3 0.0%; T2: T1 50.0%  T2 50.0%  T3 0.0%.

**powder-duds** — P(qualify at s) / V(s), V(s) = chance of reaching a guaranteed hand from s cards:

| cards | T1 | T2 | T1 or two-piece | T2 or two-piece | T1 protected | T2 protected |
|---|---:|---:|---:|---:|---:|---:|
| 7 | 14.8% / 53.9% | 20.1% / 64.5% | 20.9% / 68.7% | 24.1% / 73.5% | 6.4% / 20.2% | 9.5% / 27.9% |
| 6 | 14.8% / 45.8% | 20.1% / 55.5% | 20.9% / 60.5% | 24.1% / 65.1% | 6.4% / 14.7% | 9.5% / 20.4% |
| 5 | 14.8% / 36.4% | 20.1% / 44.3% | 20.9% / 50.0% | 24.1% / 53.9% | 6.1% / 8.9% | 8.4% / 12.0% |
| 4 | 14.8% / 25.4% | 20.1% / 30.3% | 20.9% / 36.8% | 24.1% / 39.3% | 3.0% / 3.0% | 3.9% / 3.9% |
| 3 | 12.4% / 12.4% | 12.7% / 12.7% | 20.0% / 20.0% | 20.0% / 20.0% | 0.0% / 0.0% | 0.0% / 0.0% |

- Qualifying sevens by line — T1: T1 100.0%  T2 0.0%  T3 0.0%; T2: T1 73.6%  T2 26.4%  T3 0.0%.


- **V(s)** is the guaranteed-only keep value — the chance of reaching a guaranteed hand when you are about to be dealt *s* cards: `V(s) = q(s) + (1 − q(s))·V(s−1)`, V(3) = q(3). A non-guaranteed *s*-card hand is worth keeping only if its own probability beats V(s−1).
- The two-piece rule also keeps Doomsday + Dark Ritual with no black source. The protected rules (a usable Daze, a Force with a pitch card, or a strip the line can pay for, see the [earlier page](../mull-ladder-11-09-26/) for the definitions) are the one column still computed with the previous solver's line model rather than the planner.
- Where these differ from the earlier page it is the planner seeing lines the old solver could not: the turbo list's LED lines (Tutor, LED, cycle, crack LED under the draw: +1 point of T1 reach), and the Island-before-Swamp Tutor hands.

> **Takeaway:** reach-by-3 for a guaranteed turn-2 Doomsday is 53% on the tempo list, 74% on the turbo list and 84% on the Powder list (91% with Powder); for turn 1 it is 47%, 52% and 57% (66% with Powder). Asking for protection as well cuts the turn-1 number to a third (16%, 19%, 21%) and the turn-2 number in half (24%, 38%, 43%).


## 3 — Speed: when does Doomsday actually resolve?

The pilot under "keep only guaranteed-by-T2, down to 3", with the forced threes played out; P(cast on that turn), cumulative in brackets.

| list | side | T1 | T2 | T3 | T4 | by T4 |
|---|---|---:|---:|---:|---:|---:|
| tempo-ew | play | 44.1% | 12.5% (56.6%) | 8.5% (65.1%) | 7.1% | 72.3% |
| tempo-ew | draw | 47.6% | 13.1% (60.7%) | 11.7% (72.4%) | 6.5% | 78.8% |
| turbo | play | 42.3% | 33.5% (75.8%) | 5.9% (81.7%) | 5.1% | 86.9% |
| turbo | draw | 48.0% | 32.1% (80.1%) | 7.1% (87.2%) | 4.2% | 91.3% |
| powder | play | 41.1% | 43.5% (84.6%) | 4.1% (88.7%) | 3.4% | 92.1% |
| powder | draw | 45.6% | 41.8% (87.4%) | 4.3% (91.7%) | 2.5% | 94.2% |

- The turn-1 column is the T1 ladder's reach (44–48%) less the few forced threes that cast on turn 1 anyway, plus the on-the-draw card; the turn-2 column is where the lists separate: a second turn is worth 12 points to the tempo list and 42 to the Powder list, whose kept hands are half Tutor lines.
- Turns 3 and 4 are the forced threes and the rare guaranteed hand that slipped (the pilot casts 100% of the kept guaranteed hands by their turn; the counter of refused plan steps is zero in these runs).
- The pilot does not use Serum Powder; the Powder list's speed with Powder is the ladder's +6 points at turn 2 and +9 at turn 1 on top of these, concentrated in the turn-1 column.

> **Takeaway:** against a turn-3 clock, keeping guaranteed-by-T2 hands lands Doomsday by turn 2 in 57% of games on the play with the tempo list, 76% with the turbo list and 85% (≈91% with Powder) with the Powder list; on the draw, 61%, 80% and 87%.


## 4 — Serum Powder

The mulligan process with Powder, as the rules order it: after *k* mulligans you draw seven, put *k* cards on the bottom first — here the ones most worth keeping in the deck (an Oracle, Doomsday, rituals, Petal, Tutor, Sea), never the Powder — then exile the remaining 7 − *k* and draw that many from the unseen library. The exiled cards stay out for the game; the bottomed ones return on a later mulligan; a powdered hand is kept as dealt or mulliganed. Powdering the last Oracle is never done. At a seven that does not qualify, powdering and mulliganing are compared by their continuation values, each estimated from 100 sampled hands of its own library. 20,000 deals per start size.

**Guaranteed by turn 2** — P(reach a guaranteed hand) from each starting size:

| start | powder list, with Powder | without | lift | duds for Tutors, with Powder | without | lift |
|---|---:|---:|---:|---:|---:|---:|
| 7 | **90.7%** | 84.4% | +6.2 | 73.9% | 64.3% | +9.6 |
| 6 | 82.7% | 76.6% | +6.2 | 62.7% | 56.4% | +6.3 |
| 5 | 70.0% | 64.7% | +5.4 | 49.0% | 44.8% | +4.1 |
| 4 | 48.3% | 46.8% | +1.5 | 31.9% | 30.6% | +1.3 |
| 3 | 19.8% | 20.1% | 0 | 12.3% | 12.7% | 0 |

**Guaranteed by turn 1:**

| start | powder list, with Powder | without | lift | duds for Tutors, with Powder | without | lift |
|---|---:|---:|---:|---:|---:|---:|
| 7 | **65.8%** | 57.2% | +8.6 | 62.5% | 53.7% | +8.8 |
| 6 | 55.2% | 48.6% | +6.6 | 53.1% | 45.7% | +7.4 |
| 5 | 42.2% | 38.4% | +3.8 | 40.2% | 36.3% | +3.9 |
| 4 | 27.2% | 26.1% | +1.1 | 26.3% | 25.2% | +1.1 |
| 3 | 12.8% | 12.4% | 0 | 12.4% | 12.4% | 0 |

- From seven, with Powder, the process stops at 7: 45%, 6: 23%, 5: 12%, 4: 7%, forced 3: 3% (T2 rule). Powders per deal: 0.62 (T2) and 0.87 (T1); of the non-guaranteed sevens holding a Powder, roughly a quarter decline it because the mulligan reads better — a seven at *k* = 0 with two or three Doomsdays or rituals in it, where nothing can be bottomed — and about 1% are blocked by the last-Oracle rule.
- Powder is worth 6 points of reach at T2 and 9 at T1, fading toward the floor: a 4-card powdered hand with no subset choice rarely beats mulliganing to a chosen three of seven.
- The Tutors are the bigger card by far at T2 (+20 points of reach without Powder, +17 with) and almost irrelevant at T1 (+3.5): a turn-1 Tutor line needs the Tutor, a blue source, a same-turn draw and the Doomsday mana all at once.

::: hands
Two sequences from the simulation, the second showing the k = 1 bottoming:

```
7 [Ritual Sea Sea Brainstorm Sewers Powder LED]
  powder? exile all 7: P(powder) 83.9% vs P(mull) 78.3% → POWDER
powdered 7 [Daze FoW Doomsday Sea PT Wraith PT]         one land: no line → mulligan → 6
6 [Delta Cavern Petal Powder Edge Doomsday Unmask]
  powder? bottom [Doomsday], exile the other six: 81.1% vs 59.5% → POWDER
powdered 6 [Powder FoW Strand Ritual Doomsday Petal] → KEEP (Strand→Sea, Ritual, Doomsday on turn 1)
```
:::

> **Takeaway:** on the Powder list, mulliganing to a guaranteed turn-2 Doomsday succeeds 91 games in 100 (84 without Powder); to a guaranteed turn 1, 66 (57 without).
