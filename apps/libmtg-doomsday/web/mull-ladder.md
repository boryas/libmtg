---
title: How deep is the well? Mulliganing to a fast Doomsday
---

Against a deck that kills or locks you by turn 3, Doomsday's game plan narrows to one question: can I mulligan into a hand that casts Doomsday on turn 1 or 2, and how often will that be there? This article measures that for the Eternal Weekend tempo list (4 cyclers: 2 Street Wraith, 2 Edge of Autumn), for the same list with 2 Force of Negation in place of 2 Tamiyo, and for a 3-Tutor turbo list. Mulligans are allowed all the way down to 3 cards.

Three keep rules, in increasing order of ambition:

1. **Deterministic** — keep a hand that casts Doomsday by turn T with no draws at all (T = 1 or 2).
2. **Deterministic or two-piece** — also keep Doomsday + Dark Ritual with no black source, gambling on drawing a land or Petal.
3. **Deterministic and protected** — the guaranteed line must come with a usable Daze, a Force with a pitch card, or a Thoughtseize/Duress the line can also pay for.

::: howto
**How to read these numbers**

- **The ladder.** A London mulligan to *s* cards lets you keep any *s* of the seven you see, so "a qualifying hand exists at size *s*" means some *s*-card subset passes the rule. For each rule the solver tests 200,000 fresh sevens at every size from 7 down to 3; `P(qualify at s)` is the chance a fresh seven contains a qualifying *s*-card keep. Each mulligan is a fresh shuffle, so the chance of reaching a qualifying hand before being forced to keep 3 is `1 − Π_s (1 − P(qualify at s))`, and `P(stop at s)` is the share of games that end up keeping exactly *s* cards.
- **Deterministic** means the solver proves the line with the cards in hand (land-drop timing, taplands, Petal and Ritual as one-shots, Personal Tutor staging Doomsday for the next draw). No draws, so play/draw does not matter to the ladder.
- **The stochastic half** — what a kept hand then does with its real draws and cantrips — is measured by the goldfish pilot, 5000 games per cell, cutoff turn 2, on the play and on the draw separately. Sampling error at 5000 games is about ±0.7 points.
- The lists are `tempo-ew` (the EW list), `tempo-ew-fon` (−2 Tamiyo +2 Force of Negation), and `turbo-v5` (3 Personal Tutor, 1 Cabal Ritual, 3 Street Wraith, 2 Theorist's Proxy). Edge of Autumn and Theorist's Proxy are blanks to the engine; LED is never cracked. All three are small lower-bound biases on the stochastic numbers and do not touch the ladders.
:::

::: vocab
**Vocabulary.**

- **Deterministic T1 / T2:** Doomsday resolves on that turn using only the cards in hand. T1 lines: Doomsday + Dark Ritual + a black source (Underground Sea, Swamp, a fetch, or a Petal); Doomsday + land + two Petals; land + Petal + Cabal Ritual; and the tutor line that draws its own card — land → Personal Tutor → cycle Street Wraith (or Petal → Ponder/Brainstorm/Consider) → Petal → Ritual → Doomsday. T2 adds Doomsday + two lands + Petal, a tapland (Undercity Sewers) played on turn 1, and the ordinary tutor line: Personal Tutor off a blue source on turn 1, draw Doomsday on turn 2, cast it with Sea + Ritual or three mana.
- **Two-piece:** Doomsday and a Dark Ritual in hand with no black source; the land or Petal has to be drawn.
- **Protected** (any one suffices): **Daze** with Island access — an Island-typed land or a fetch that finds one; the line's own Underground Sea counts (tap it for the cast, bounce it to Daze). **Force** of Will/Negation with a blue nonland card to pitch that the line does not spend (a tutor line's Personal Tutor is spent). **Strip:** Thoughtseize or Duress with a spare black mana the line can pay no later than the Doomsday turn — four black on the cast turn (land or Petal → Ritual → Thoughtseize → Ritual → Doomsday is a protected T1), or a black land tapped for it on an earlier turn. A strip can push the Doomsday back a turn (Thoughtseize turn 1, Doomsday turn 2) and is counted at the first turn it fits.
:::


## Question 1 — How often can the tempo list mulligan into a deterministic Doomsday?

`P(qualify)` is the chance a fresh seven holds a qualifying keep of that size; `P(stop)` is the share of games that keep at that size under "mulligan until you find one".

| Tempo EW | T1: P(qualify) | T1: P(stop) | T2: P(qualify) | T2: P(stop) |
|---|---:|---:|---:|---:|
| 7 cards | 12.1% | 12.1% | 14.6% | 14.6% |
| 6 cards | 12.1% | 10.6% | 14.6% | 12.4% |
| 5 cards | 12.1% | 9.3% | 14.6% | 10.6% |
| 4 cards | 12.1% | 8.2% | 14.6% | 9.1% |
| 3 cards | 11.9% | 7.1% | 12.2% | 6.5% |
| **reach before the forced 3** | | **47.3%** | | **53.2%** |

- About one seven in eight (12.1%) is a turn-1 Doomsday with no help from the draw. Five looks at it (7, 6, 5, 4, 3) compound to **47%**. The hand size barely matters because the lines are 3 cards (Doomsday, Ritual, source); only the 4-card Doomsday + land + Petal + Petal line drops out at 3.
- Asking for turn 2 instead of turn 1 adds surprisingly little: 14.6% of sevens, **53%** down the ladder. On this list a deterministic T2 that is not already a T1 is almost always Doomsday + two lands + Petal (17% of the T2 keeps). There is no Personal Tutor to make turn 2 a different kind of turn.
- The closed form checks out: 1 − 0.879⁴ × 0.881 = 47.3%.

Realized by the goldfish pilot under these mulligans (cutoff T2, keep any 3):

| Tempo EW | T1 play | T2 play | T1 draw | T2 draw |
|---|---:|---:|---:|---:|
| keep deterministic T1 | 46.4% | 50.9% | 49.3% | 56.2% |
| keep deterministic T2 | 45.2% | 57.5% | 49.2% | 62.6% |
| *Realistic mulligan (reference)* | *18.2%* | *37.8%* | *23.6%* | *43.6%* |

The realized T1 rate matches the ladder (46–47%); the extra points by T2 are the forced 3-card keeps getting there anyway (the pilot still plays them out).

> **Takeaway:** Mulliganing the tempo list to 3 for a guaranteed Doomsday finds one about half the time: 47% for turn 1, 53% for turn 2. The other half of your games you are keeping three random cards.


## Question 2 — Is the two-piece keep worth it?

A seven with Doomsday + Dark Ritual and no black source needs one of 15 cards (13 black lands, 2 Petals) to show up. Replaying 500 such hands (each 20 games) with the real pilot — cantrips and Street Wraith cycles included:

| Doomsday + Ritual, no source | P(cast by T1) on the draw | P(cast by T2) on the play | P(cast by T2) on the draw |
|---|---:|---:|---:|
| Tempo EW | 44% | 48% | 66% |
| Tempo EW (FoN) | 44% | 47% | 66% |
| Turbo | 32% | 52% | 69% |

The single natural draw is 28% (15/53); the rest is Street Wraith cycles and, once a land is found, cantrips off it. Turbo's turn-1 number is lower because its two-piece hands include Cabal Ritual, which needs two mana.

Adding the two-piece keep to the ladder raises the reach rate (tempo T1: 47.3% → 55.0%; T2: 53.2% → 59.3%) but barely moves the realized speed:

| Tempo EW | T1 play | T2 play | T1 draw | T2 draw |
|---|---:|---:|---:|---:|
| deterministic T1 | 46.4% | 50.9% | 49.3% | 56.2% |
| deterministic T1 **or** two-piece | 45.6% | 52.0% | 49.0% | 57.3% |
| deterministic T2 | 45.2% | 57.5% | 49.2% | 62.6% |
| deterministic T2 **or** two-piece | 42.3% | 55.4% | 47.5% | 61.3% |

> **Takeaway:** Keeping Doomsday + Ritual and hoping is roughly break-even on speed: a ~48% shot at turn 2 on the play is about what the next mulligan is worth (the ladder reach from one size down plus the forced-3 luck). On the draw it is a small gain (66%); against a turn-1 deterministic bar it is neutral; against a turn-2 bar it is slightly worse, because it displaces mulligans that would have found a real T2.


## Question 3 — A fast *and* protected Doomsday

Same ladder, but the deterministic line must also hold a usable Daze, Force, or strip.

| Tempo EW, protected | T1: P(qualify) | T1: P(stop) | T2: P(qualify) | T2: P(stop) |
|---|---:|---:|---:|---:|
| 7 cards | 4.9% | 4.9% | 7.6% | 7.6% |
| 6 cards | 4.9% | 4.7% | 7.6% | 7.0% |
| 5 cards | 4.9% | 4.4% | 7.2% | 6.2% |
| 4 cards | 1.7% | 1.5% | 4.0% | 3.2% |
| 3 cards | 0.0% | 0.0% | 0.0% | 0.0% |
| **reach before the forced 3** | | **15.5%** | | **24.0%** |

- Protection costs about 60% of the deterministic hands: 12.1% → 4.9% at seven for turn 1, 14.6% → 7.6% for turn 2. A protected line is at least 4 cards (Doomsday, Ritual, source, Daze) and a Force line is 5, so the ladder dies at 4 and 3 cards.
- What the protection is, among protected sevens (overlapping): T1 keeps — Force 64%, Daze 35%, strip 11%; T2 keeps — Force 49%, Daze 27%, strip 32%. Allowing turn 2 is what lets Thoughtseize in (turn-1 strip, turn-2 Doomsday).

::: hands
| Hand (tempo EW) | Line | Protected? |
|---|---|---|
| Sea, Consider, Unearth, Delta, Doomsday, Petal, Delta | T2: Sea + Delta + Petal | no — mull |
| Tamiyo, Ritual, Doomsday, Sea, Ritual, Ponder, Thoughtseize | T1 | strip: Ritual into Ritual makes five black, Thoughtseize and Doomsday both on T1 |
| Flats, FoW, Doomsday, Ritual, FoW, Daze, Delta | T1 | Daze + Force |
| Sewers, Petal, Doomsday, FoW, Tamiyo, Daze, Petal | T2: Sewers T1, Petal + Petal T2 | Daze + Force (pitch Tamiyo) |
| Ritual, Petal, Daze, Doomsday, Swamp, Brainstorm, FoW | T1 | Force (pitch Brainstorm or Daze); no Island for Daze |
| Ritual, Thoughtseize, Petal, Doomsday, Thoughtseize, Delta, Delta | T1 | strip: Sea → Ritual, Petal → Thoughtseize, BBBB on T1 |
| Doomsday, Flow State, Wraith, Ritual, FoW, Sewers, Flow State | T2 | Force |
:::

Realized (cutoff T2, keep any 3): tempo keep-protected-T2 casts by turn 2 in 36.0% of games on the play / 42.7% on the draw — the 24% protected ladder plus what the forced threes manage.

> **Takeaway:** "Fast and protected" is a one-in-four proposition even mulliganing to 3: 15% for turn 1, 24% for turn 2. Three quarters of the time the choice is between a naked fast hand and a slow one.


## Question 4 — Two Force of Negation for two Tamiyo

Tamiyo is a blue card (a Force pitch) but not protection; Force of Negation is both. Everything without protection in the rule is identical by construction (the two cards are equally blank to the mana solver), so only the protected ladder moves:

| Protected ladder | T1 reach | T2 reach | T1 at seven | T2 at seven |
|---|---:|---:|---:|---:|
| Tempo EW | 15.5% | 24.0% | 4.9% | 7.6% |
| Tempo EW, −2 Tamiyo +2 FoN | 18.2% | 26.4% | 6.0% | 8.7% |

Realized protected-T2 keeps by turn 2: 37.3% play / 43.8% draw (vs 36.0 / 42.7). Among the protected sevens, Force carries 73% of the T1 keeps (was 64%).

> **Takeaway:** The swap buys about +2.7 points of "fast and protected" reach for turn 1 and +2.4 for turn 2 — a sixth more protected fast hands — at zero cost to raw speed. Whether that beats Tamiyo's value in the games where you are not racing is the question this metric does not ask.


## Question 5 — The turbo list

3 Personal Tutor, 4 Dark Ritual + 1 Cabal Ritual, 2 Petal, 3 Street Wraith, no Tamiyo or Murktide.

| Turbo | T1: P(qualify) | T1: P(stop) | T2: P(qualify) | T2: P(stop) |
|---|---:|---:|---:|---:|
| 7 cards | 12.6% | 12.6% | 23.8% | 23.8% |
| 6 cards | 12.6% | 11.0% | 23.8% | 18.1% |
| 5 cards | 12.5% | 9.6% | 23.8% | 13.8% |
| 4 cards | 12.4% | 8.1% | 23.8% | 10.5% |
| 3 cards | 11.8% | 6.9% | 17.9% | 6.1% |
| **reach before the forced 3** | | **48.4%** | | **72.3%** |

| Turbo, all rules | reach, T1 | reach, T2 |
|---|---:|---:|
| deterministic | 48.4% | 72.3% |
| deterministic or two-piece | 62.0% | 78.6% |
| deterministic and protected | 15.6% | 33.7% |

Realized (cutoff T2, keep any 3):

| Turbo | T1 play | T2 play | T1 draw | T2 draw |
|---|---:|---:|---:|---:|
| keep deterministic T1 | 47.4% | 53.2% | 51.1% | 61.2% |
| keep deterministic T2 | 38.3% | 74.1% | 43.5% | 78.8% |
| keep deterministic T2 or two-piece | 36.2% | 72.5% | 43.6% | 77.5% |
| keep deterministic T2, protected | 22.1% | 44.5% | 28.6% | 53.4% |
| *Realistic mulligan (reference)* | *18.8%* | *49.9%* | *22.4%* | *56.8%* |

- Turn 1 is nearly the same well as tempo (12.6% at seven vs 12.1%, 48% down the ladder): a turn-1 Doomsday is Ritual + source + Doomsday in both decks. The Tutor adds only the five-card line that draws its own card (Tutor + blue source + Wraith or cantrip-plus-Petal + Petal + Ritual): +0.2 points at seven, and nothing at four cards where it no longer fits. Cabal Ritual adds another +0.3 (land + Petal + Cabal).
- Turn 2 is a different deck. Nearly half (48%) of turbo's deterministic T2 keeps are Tutor lines, and the ladder reaches a guaranteed T2 in **72%** of games against tempo's 53%. The T2 well stays deep down to 4 cards (23.8%) because Tutor + blue source + Ritual is a 3-card line.
- Protected T2 reaches 34% (tempo 24%): more deterministic hands means more of them come with a free Force or Daze alongside.
- The two-piece keep is again neutral-to-negative on realized speed for the T2 bar (74.1 → 72.5 on the play).

> **Takeaway:** For turn 1 the two lists are the same deck. For turn 2 the Tutors turn a coin flip into three-in-four: 72% of games find a guaranteed turn-2 Doomsday mulliganing to 3, and a third of games find one with protection.


## Conclusion

Mulliganing to 3 for a guaranteed Doomsday, the tempo list gets there 47% of the time for turn 1 and 53% for turn 2; demanding protection with it drops those to 15% and 24%, and two Force of Negation for two Tamiyo lifts the protected numbers to 18% and 26%. Keeping Doomsday + Ritual without a source is a coin flip to hit by turn 2 on the play (two-in-three on the draw) and is about break-even against simply mulliganing again. The turbo list's Tutors barely touch turn 1 (48%) but make a guaranteed turn 2 a 72% proposition, 34% with protection.

<details>
<summary>Method footnotes (optional, for the curious)</summary>

- Ladders: `dd-goldfish --deck list.txt --ladder det1,det2,det1+2p,det2+prot --deals 200000 --floor 3`. The keep check enumerates the subsets of the seven exactly (the rules are monotone in the hand, so a failing size ends the search); `LADDER_SHOW=n` prints sample verdicts. Realized runs: `--mull-mode ladder --ladder-rule det2+prot --floor 3 --cutoff 2 --play|--draw`; the pilot bottoms to the best qualifying subset (guaranteed line first, then looks, then protection). The two-piece replay is `--two-piece-sim`.
- Protection checks live in the solver (`deterministic_protected_cast`): Daze needs Island access, Force a blue nonland pitch the line does not spend, a strip a spare `{B}` composed into the line's mana schedule. Daze returning the line's own Sea after the mana is floated is counted as usable.
- Three pilot/solver fixes came out of auditing deterministic-but-failed games, all affecting the turbo list most: a tapland is now played in the early slot of a two-land line (Sewers turn 1, fetch turn 2); a Personal Tutor's pip source and a tapland can no longer share the turn-1 land drop (the solver had double-booked it; −0.2 points on turbo's T2 ladder); and fetches are grounded against their actual search filter (Marsh Flats finds no blue source). Deterministic lines now realize at 99–100% in the sim on all three lists.
- A staged Doomsday (Personal Tutor's) is normally drawn next turn; the solver also credits drawing it the same turn with a free cycler (Street Wraith) or a `{U}` cantrip paid from a spare Petal, charging the tutor's pip source (tapped, and its land drop spent) against that turn's BBB. The pilot executes these (deterministic-line realization stays at 99–100%).
- Edge of Autumn and Theorist's Proxy have no engine implementation (drawn, never cast); LED is never cracked by the pilot. These lower the stochastic numbers slightly and leave the ladders untouched.
</details>
