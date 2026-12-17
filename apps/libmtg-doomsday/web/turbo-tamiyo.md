---
title: Does Tamiyo belong in Turbo Doomsday?
---

HJ_Kaiser's 4th-place list from the 2026-10-11 Legacy Challenge (https://www.mtggoldfish.com/deck/7994308#paper) is a lean and mean Semiotician style turbo build: 3 Personal Tutor, 4 Street Wraith, 2 Edge of Autumn, 3 Lotus Petal, no Tamiyo. The question on the table is whether to main-deck Tamiyo, Inquisitive Student. The proposed change is +3 Tamiyo, −2 Street Wraith, −1 Personal Tutor.

Tamiyo's value in a Doomsday shell is mostly off the speed axis: a threat, a tempo neutral exchange that buys time, a Force pitch, a plan B when the first Doomsday gets countered, and some upside from clues and -3 in piles. The goldfish strategy is not sufficiently intelligent to really capture any of that, but it can assess the impact of Tamiyo on raw speed while trying to actually use her a bit (keep early flips, treat her as upside similar to ponder in keepable hands)

::: howto
**How to read these numbers**

- **Metric:** `P(cast Doomsday by turn 3)`, solitaire, no opponent. Also shown: `<=T1`, `<=T2`, and the share of opening sevens kept.
- **Pilot:** the cast-ASAP goldfish pilot. It never plays Tamiyo out. It does cast her with mana that would otherwise go unused that turn (off lands only, never a Petal), so she lands on the board in roughly 1 in 10 games with 3 copies, but no line is ever bent for her.
- **Street Wraith is cycled on sight.** This is new: the pilot previously held Wraiths as blanks. The fix lifts the stock list by roughly 4 points under the Realistic mulligan (75% in a 2000-game pre-fix run, 79% now) and will nudge the earlier turbo-vs-tempo numbers up by a similar amount for the cycler-heavy lists.
- **Mulligans:** two new modes built for this list, described in full below. `Turbo` reads Tamiyo as a blank. `TurboTamiyo` is the same rule but keeps a hand that flips her on turn 2 beside a real cantrip. `Realistic` (the published tempo-list rule) is shown as a reference column.
- **All runs:** 5000 games per cell, cutoff T3, play/draw randomized. Sampling error is about ±0.6 points on an 80% rate, so differences under about 1.5 points between cells are not meaningful.
:::


## The mulligan rules

::: vocab
**Vocabulary.**

- A **payoff** is Doomsday or a Personal Tutor that can find one.
- A **black land** taps black unconditionally (fetches count; Cavern does not).
- A **black source** is a black land or a Petal; a bare Dark Ritual is not one.
- **BB** is two black units among black lands and Petals.
- **Doomsday mana** is three black units among black lands, Petals and Rituals, with at least one black land among them. A **cantrip** is a Ponder, Brainstorm, Consider or Flow State the hand's lands can pay for (Flow State needs two lands; a cantrip whose only blue is a Petal does not count).
- A **look** is a cantrip or a Street Wraith. **Air** is Thassa's Oracle, LED, Edge of Autumn, Jace, Cavern, and every Ritual or Petal beyond the first; air is read as if it weren't drawn.
- **Flooded** means four or more colored lands remain after bottoming air and then lands.
- A **deterministic line** is the solver proving Doomsday by turn 3 with no draws.
- A **fast flip** is Tamiyo plus a blue land plus two more draws in the same turn as the natural draw, by turn 2 on the play (three draws in a turn flip her, and the turn-2 draw step is one of them): Brainstorm alone does it, Ponder alone does not
:::

### Turbo

```
1. Always keep at 4 cards.
2. Deterministic line by T3                               → KEEP
3. No colored land                                        → MULL
4. Payoff in hand, and any of:
     two black lands
     BB and a look
     a black source and a cantrip                         → KEEP
5. Two cantrips and Doomsday mana, not flooded            → KEEP
6. At 6 or 5 cards only: a black source, not flooded,
     a cantrip, and a second look;
     at 5 cards the lone cantrip suffices                 → KEEP
7. Otherwise                                              → MULL
```

Interaction never contributes to a keep. A seven without the payoff keeps only through rule 5. Tamiyo is air.

### TurboTamiyo

Turbo, with Tamiyo no longer air and one clause added between rules 4 and 5:

```
4b. Fast flip, a cantrip beside her, and a black source
    or Doomsday to flip toward                            → KEEP
```

### Sample sevens (proposed list: 2 PT, 3 Tamiyo, 2 Wraith)

::: hands
| Hand | Realistic | Turbo | TurboTamiyo | Deciding rule |
|---|---|---|---|---|
| Tamiyo, Brainstorm, Sea, Delta, FoW, Daze, Oracle | keep | mull | keep | 4b: flip + Brainstorm + Sea |
| Tamiyo, Ponder, Sea, Swamp, Daze, Wraith, Wraith | keep | mull | keep | 4b: flip off Ponder + two cycles |
| Tamiyo, Ponder, Sea, Swamp, Edge, Oracle, LED | keep | mull | mull | Ponder alone never flips |
| Tamiyo, Brainstorm, Island, Ritual, Daze, Oracle, Edge | keep | mull | mull | flips, but no black source or Doomsday |
| Tamiyo, Sea, Wraith, Wraith, FoW, Daze, Oracle | keep | mull | mull | flips, but no cantrip |
| Tamiyo, Doomsday, Island, Brainstorm, FoW, Daze, Oracle | keep | mull | keep | 4b: flip + Brainstorm + Doomsday |
| Ponder, Sea, Delta, FoW, Daze, Thoughtseize, Oracle | keep | mull | mull | one cantrip, no payoff |
| Ponder, Wraith, Sea, Delta, FoW, Daze, Oracle | keep | mull | mull | Wraith is not a second cantrip at 7 |
| Ponder, Brainstorm, Sea, Delta, FoW, Daze, Oracle | keep | mull | mull | two cantrips but no Doomsday mana |
| Ponder, Brainstorm, Sea, Sea, Ritual, FoW, LED | keep | keep | keep | 5: two cantrips + Sea, Sea, Ritual |
| Ponder, Brainstorm, Sea, Petal, Petal, Daze, Oracle | keep | keep | keep | 5: two cantrips + Sea, Petal, Petal |
| Doomsday, Sea, Wraith, FoW, Daze, Oracle, Edge | mull | mull | mull | payoff but one black unit and no cantrip |
| Doomsday, Sea, Petal, Wraith, FoW, Daze, Oracle | keep | keep | keep | 4: BB + a look |
| PT, Sea, Delta, Daze, FoW, Oracle, Jace | keep | keep | keep | 4: two black lands |
| PT, Sea, Delta, Ponder, FoW, Oracle, Jace | keep | keep | keep | 4: black source + cantrip |
:::

On 24 random non-deterministic sevens from the proposed list, Realistic kept 12, Turbo 6, TurboTamiyo 7. Over the full runs Turbo keeps about 55% of opening sevens against Realistic's 73%.


## Question 1 — What does each card cost on its own?

Each slope cuts one card type from the stock list and fills the slot with a 4th/5th Daze (a blank for the goldfish). Turbo mulligan.

| Personal Tutor | P(DD<=T3) |
|---|---:|
| 3 (stock) | 83.5% |
| 2 | 80.3% |
| 1 | 77.8% |

| Street Wraith | P(DD<=T3) |
|---|---:|
| 4 (stock) | 83.5% |
| 3 | 83.5% |
| 2 | 82.0% |

- Slopes: **≈ −2.9 / Personal Tutor**, **≈ −0.7 / Street Wraith** (the Wraith slope is at the edge of the ±0.6 sampling error).

> **Takeaway:** Personal Tutor is worth four Wraiths. Even with cycling modeled, the free look barely moves the turn-3 rate: the deck already has plenty of looks and is bottlenecked on Doomsdays, the same finding as the [tempo article's](../tempo-dd-speedup-6-22-26/) Petal-vs-Tutor comparison.


## Question 2 — Is Tamiyo a blank to this pilot?

Control: replace Dazes with Tamiyos in the stock list, holding Tutor and Wraith fixed.

| Tamiyo (for Daze) | Turbo | TurboTamiyo | kept sevens (Turbo / TurboTamiyo) |
|---|---:|---:|:---:|
| 0 | 83.5% | 84.0% | 55% / 55% |
| 1 | 82.9% | 82.2% | 54% / 56% |
| 2 | 83.3% | 82.7% | 55% / 60% |
| 3 | 83.6% | 82.2% | 55% / 61% |

- Under Turbo the row is flat, as it must be: a card the pilot never plays for is a Daze.
- Under TurboTamiyo, keeping flip hands costs **≈ 1.5 points** at 2–3 copies while keeping about 6% more sevens.

> **Takeaway:** The speed cost of *keeping for Tamiyo* is small but real: the flip hands TurboTamiyo keeps are hands Turbo would have shipped for a faster seven or six. Whether the flip is worth 1.5 points of T3 speed is exactly the question the goldfish can't answer.


## Question 3 — The proposed list, and the slop around it

Tutor + Tamiyo + Wraith held at 7 slots.

| PT / Tamiyo / Wraith | Turbo | TurboTamiyo | Realistic |
|---|---:|---:|:---:|
| 3 / 0 / 4 (stock) | 83.5% | 84.0% | 79.1% |
| 3 / 1 / 3 | 82.1% | 81.7% | 77.6% |
| 3 / 2 / 2 | 81.0% | 81.5% | 77.2% |
| 2 / 1 / 4 | 81.3% | 81.1% | 75.3% |
| 2 / 2 / 3 | 80.8% | 79.2% | 74.3% |
| **2 / 3 / 2 (proposed)** | **80.0%** | **78.9%** | **73.3%** |
| 1 / 2 / 4 | 79.1% | 78.2% | 73.4% |
| 1 / 3 / 3 | 78.5% | 77.1% | 72.4% |

Stock vs proposed, all columns:

| | mode | <=T1 | <=T2 | <=T3 | kept 7s | Tamiyo cast by T3 |
|---|---|:---:|:---:|---:|:---:|:---:|
| stock | Turbo | 23.6% | 54.7% | 83.5% | 55% | — |
| proposed | Turbo | 25.6% | 53.0% | 80.0% | 49% | 9.8% |
| stock | TurboTamiyo | 25.7% | 55.0% | 84.0% | 55% | — |
| proposed | TurboTamiyo | 25.0% | 51.2% | 78.9% | 55% | 10.7% |

- The proposed swap costs **3.5 points** of T3 Doomsday under Turbo, within a point of the sum of the single-card slopes (one Tutor −2.9 and two Wraiths −1.5 predict −4.4; the Wraith slope is noisy). Under TurboTamiyo it costs **5.1 points**: the same slots plus the 1.5 points of flip keeps.
- The T1 rate *rises* as Tutors leave under Turbo. That is a selection effect, not speed: with fewer Tutors the rule keeps fewer tutor hands (a turn-2 line at best), ships more sevens, and the kept hands skew toward Doomsday-in-hand. Kept sevens fall from 55% to 46% along the Tutor slope.
- With 3 Tamiyos, she reaches the board with spare mana in about 10% of games by turn 3, and flips in under 1%. Those are free in this metric by construction.

> **Takeaway:** Within the three flex slots, the Tutor is the card that matters. 3/2/2 (keep all three Tutors, cut two Wraiths for two Tamiyos) costs about 2.5 points; the proposed 2/3/2 costs 3.5 to 5.


## Conclusion

Measured on turn-3 Doomsday speed alone, the proposed +3 Tamiyo, −2 Wraith, −1 Tutor costs the turbo list 3.5 points if you keep mulliganing like a turbo player and treat her as a bonus, and about 5 points if you start keeping hands for her flip. Nearly all of that is the Personal Tutor. Street Wraith turns out to be close to free to cut, which argues for a 3 Tutor / 2 Tamiyo / 2 Wraith split if Tamiyo is wanted at all: it keeps the whole Tutor count and pays about 2.5 points.

<details>
<summary>Method footnotes (optional, for the curious)</summary>

- The pilot's cantrip decisions, Ponder/Brainstorm handling, and Tutor staging are unchanged from the tempo article; see [the goldfish simulator](../../goldfish/) and [github.com/boryas/libmtg](https://github.com/boryas/libmtg).
- Sampling error at 5000 games is about ±0.6 points on an 80% rate, so differences under about 1.5 points between cells are not meaningful.
- The modes are `--mull-mode turbo` and `--mull-mode turbo-tamiyo` in `dd-goldfish`, and are selectable in the goldfish web app. Hands can be judged with the `sample_hands` example (`HANDS=file`).
</details>
