# One confirm countdown for tied and not tied: design (short)

**Status:** APPROVED by the PO 2026-12-18 ("1", design chat). Rulings: PO 2026-12-18 in the design chat (reply "1" twice: the 1:00 floor, then this).
**Crate:** `refbox` only (game engine + its golden trace + feature inventory). **Process:** heavy (score-confirm state machine).
Supersedes "## The countdown" lines 1, 2 and 5 of the 12-16 design (docs/superpowers/specs/2026-12-16-score-confirmation-design.md).

## Why
Since v0.5.8 a tie with extra time to come gets a longer countdown (break minus 35 s: 2:25 on a 3:00 break, against 1:30 not tied).
An edit that makes a tie lengthens it, and undoing the tie never shortens it again (seen filming video C3: 1:04 -> 1:59 -> stays 1:48).
The PO: a game that must produce a winner should not wait longer on a tie, and the up-and-down is confusing.

## The rule (PO ruling)
In a period where extra time can follow, the countdown is the same whether the score is tied or not:
`b` = the shorter of the coming break (before overtime / before sudden death) and the minimum break between games;
countdown = half of `b`, but never more than `b` minus 35 s (when `b` is 1:00 or more); half of `b` when `b` is under 1:00.
This is exactly today's NOT-tied countdown, now used for a tie as well. Examples: 3:00 -> 1:30; 1:10 -> 0:35; 1:00 -> 0:25.

## What does not change
- No extra time to come, and sudden death: half the minimum break, as today.
- The countdown is counted from the final buzzer, the break too; CONFIRM TIE, its note, the page, the 0:30 whistle.
- The "under 1:00 = half" branch stays as a safety net for schedules that still carry a short break.

## Consequences
- **[call]** The countdown no longer depends on the score at all, so no edit ever moves it. "An edit can lengthen it, never shorten it"
  becomes moot: the builder may delete `lengthen_confirm_pause` and its call in `set_scores`, or keep it as a harmless no-op. Delete it.
- Golden trace `tied_second_half_leaves_35_seconds` changes (pause 2:25 -> 1:30). The Portal's web refbox follows the same traces:
  tell the coordinator.
- docs/refbox-feature-inventory.md lines about 2:25 / "leaves 35 seconds" are updated in the same branch.
- Video C3 shows the tie jump: that step needs a re-take (tell video-eval via the coordinator). User guides mentioning the tie
  countdown: docs lane, via the coordinator.

## Approaches considered
1. **One countdown, tied or not (PICKED by the PO).** No jump, nothing to undo; a tie gets the pre-v0.5.8 time (1:30 in C3).
2. Keep the long tie countdown and drop back on undo (15 s floor after a tap). Kept the tie's extra time but still jumps.
3. Drop back with a note on screen. Adds a translated sentence to a busy page; rejected with 2.

## Separate item, NOT in this change
The 1:00 floor on the break before overtime, before sudden death and the minimum break between games (refbox editor + Portal), ruled
the same day. Its own branch after this one.
