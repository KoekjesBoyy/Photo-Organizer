# MX Sorter - how well does it read?

Newest round first. Every number is a real `mxsort eval` run unless marked "offline".

# Round 4 - only numbers that are on a plate

Date: 2026-12-28, after version 0.2.0. Machine: Apple M5 Pro. "Old" is 0.2.0, built again and
measured on the same day with the same photos. A and B are the sets of round 3: A is the exam, B is
for tuning.

The app drew boxes on gloves, helmets, wheels, logos and trees. Nothing ever checked whether a
number was on a plate, and a guess was drawn from a chance of 10 % on.

## Old and new

| | with a number: right / wrong / unknown | without, yet sorted | photos in a wrong folder | riders found | one photo, one thread |
|---|---:|---:|---:|---:|---:|
| A, old | 71 / 2 / 118 | 1 | 3 = 0.8 % | 103 | 446 ms |
| **A, new** | **83 / 1 / 107** | **0** | **1 = 0.3 %** | **109** | **559 ms** |
| B, old | 100 / 9 / 110 | 1 | 10 = 2.8 % | 230 | 604 ms |
| **B, new** | **112 / 3 / 104** | **0** | **3 = 0.8 %** | **248** | **726 ms** |

Counted from `mxsort analyze --json` with the rules of `eval`. The times are those of a sample, 40
photos of A and 30 of B.

What the app draws on the photos, sorted numbers and guesses together:

| | right | unsure label | wrong |
|---|---:|---:|---:|
| A, old | 136 | 12 | 54 |
| **A, new** | **135** | **9** | **2** |
| B, old | 274 | 10 | 97 |
| **B, new** | **275** | **8** | **13** |

Of the 442 boxes that are left, the 85 that are wrong, unsure or below 0.93 were looked at one by
one. Nearly all of the wrong ones are on a real plate that was misread or that has another label. One
is on a sign next to the track, one on a logo on a chest protector and one on a helmet.

A was measured after each of the three versions of this round. The choice between them was made on
B; the version before the last had no photo of A in a wrong folder, the last one has one (100 read
as 10).

## Strictness

Counted from the scores of the same run:

| strictness | needs at least | A: right / wrong / unknown | A: wrong folder | B: right / wrong / unknown | B: wrong folder |
|---:|---:|---:|---:|---:|---:|
| 0 | 0.75 | 97 / 1 / 93 | 0.3 % | 120 / 6 / 93 | 1.9 % |
| **60** | **0.93** | **83 / 1 / 107** | **0.3 %** | **112 / 3 / 104** | **0.8 %** |
| 100 | 0.97 | 60 / 0 / 131 | 0 % | 94 / 1 / 124 | 0.3 % |

## With a start list

With all numbers of the set on the list (`--start-list auto`):

| | right / wrong / unknown | without, yet sorted | wrong folder | riders found |
|---|---:|---:|---:|---:|
| A, old | 77 / 3 / 111 | 1 | 1.1 % | 113 |
| **A, new** | **88 / 1 / 102** | **0** | **0.3 %** | **120** |
| B, old | 104 / 10 / 105 | 1 | 3.0 % | 241 |
| **B, new** | **112 / 4 / 102** | **0** | **1.1 %** | **253** |

## What changed

1. **A plate check** (`models/plates.onnx`, made by `plate_check.py`). It looks at three cut-outs
   around a box and tells whether that is on a rider's number. It learned from boxes in web photos
   that are in neither A nor B. On the boxes of B it gives a plate a higher value than something else
   in 98 % of the pairs. A box that is not on a plate no longer counts, also when it is on the start
   list.
2. **Boxes next to a plate** were added as wrong examples. Without them a wheel with a plate just
   above it came through.
3. **A fifth look**, larger and not tilted. A sixth and a seventh hardly find more.
4. **Longer numbers** win from a part of themselves only with at least 35 % of its votes (was 12 %).
   This stops 96 from becoming 196.
5. **Stricter**: a number needs 0.93 for a folder (was 0.87). A guess is drawn from 0.6 on (was 0.1)
   and filled in from 0.8 on (was 0.5).

# Round 3 - one rider at a time, and a score that means something

Date: 2026-12-24, version 0.2.0. Machine: Apple M5 Pro. The networks are in
`models/MODELS.md`. "Old" is version 0.1, the end of round 2, built again and measured on the
same day, with the same photos and with six photos at a time, like the new one.

## Two sets of photos

| | photos | with a readable number | riders | |
|---|---:|---:|---:|---|
| **A**, the exam: `test-data/labels.json` | 360 | 191 | 319 | only measured; in this round nothing was chosen or fitted with it |
| **B**, for tuning: `test-data/web/labels.json` | 361 | 219 | 603 | chose the looks, fitted the weights |

A holds many parked bikes, museum pieces and old scans. B looks more like a race: action, mud,
groups, starts. Round 2 was tuned on A, so there the old version is at an advantage.

## Old and new

| | with a number: right / wrong / unknown | without, yet sorted | photos in a wrong folder | riders found | one photo, one thread |
|---|---:|---:|---:|---:|---:|
| A, old | 75 / 5 / 111 | 4 | 9 = 2.5 % | 85 | 989 ms |
| **A, new** | **71 / 2 / 118** | **1** | **3 = 0.8 %** | **103** | **400 ms** |
| B, old | 63 / 12 / 144 | 11 | 23 = 6.4 % | 80 | 1119 ms |
| **B, new** | **100 / 9 / 110** | **1** | **10 = 2.8 %** | **230** | **657 ms** |

*Right*: at least one rider right and none wrong. *Riders found* counts every rider in every
photo, because each of them should get it (319 and 603; the labels also have four that the app never
gives, such as H1 and 1265).

So on the exam the new version sorts four photos fewer, but gives more riders their photo, makes a
third of the mistakes and takes less than half the time. On photos like those of a race it sorts
over half as many again, finds nearly three times as many riders and makes less than half the
mistakes.

B was used to fit the weights. Is its row too good, then? No: when every photo is judged by weights
that were fitted without it (`bench/fit_score.py`), the result is the same.

| needs at least | right / wrong / unknown | without, yet sorted | wrong folder | riders found |
|---|---:|---:|---:|---:|
| 0.85 | 101 / 9 / 108 | 2 | 3.0 % | 249 |
| 0.90 | 89 / 9 / 120 | 0 | 2.5 % | 225 |

In that check the score also means what it says: of the numbers between 0.90 and 0.95, 97 % are
right.

## Strictness

| strictness | needs at least | A: right / wrong / unknown | A: wrong folder | B: right / wrong / unknown | B: wrong folder |
|---:|---:|---:|---:|---:|---:|
| 0 | 0.60 | 79 / 4 / 108 | 1.7 % | 112 / 18 / 89 | 6.1 % |
| **60** | **0.87** | **71 / 2 / 118** | **0.8 %** | **100 / 9 / 110** | **2.8 %** |
| 100 | 0.97 | 14 / 0 / 177 | 0 % | 34 / 1 / 184 | 0.3 % |

## With a start list

The best thing a user can do. Offline, on B, with the same cross-check: every photo got a list of
its own, the riders in it and so many others drawn from the numbers in B (average of four draws).

| others on the list | right | wrong | without, yet sorted | wrong folder |
|---:|---:|---:|---:|---:|
| 25 | 120.8 | 0.8 | 0.2 | 0.3 % |
| 40 | 119.0 | 2.5 | 1.2 | 1.0 % |
| 80 | 116.2 | 3.2 | 1.5 | 1.3 % |
| 150 | 107.5 | 5.2 | 1.8 | 1.9 % |
| 292, all of them | 102 | 9 | 1 | 2.8 % |
| no list | 98 | 9 | 1 | 2.8 % |

The longer the list, the less it says, because a misread number is then often on it too. That is why
the bonus for being on the list shrinks as the list grows. With the same bonus for every list, the
last row but one would have 19 photos in a wrong folder instead of 10.

## What changed

1. **Riders first.** YOLOX-tiny finds the motorbikes. Each one is brought to a size of 500 pixels
   and read, and if need be again at 640 and 820 pixels, tilted 20° to either side. The text finder
   turned out to be fussy: of the 310 numbers in 110 photos, 73 are read from the whole photo as it
   is, and 124 when it is also tilted 30° to either side.
2. **Newer text networks**, PP-OCRv5 to find and PP-OCRv6 to read, made lighter with
   `bench/slim_models.py`.
3. **One fitted score** of 29 clues in place of the factors of round 2, which were set by hand.
4. **Every rider is judged alone.** Before, a second rider needed a higher score than the first,
   and one doubtful longer number sent the whole photo to a person. Now every number that is
   certain enough gets the photo, whatever else is in it.
5. **Part of a number.** 14 next to 414 is a piece of the same plate, but 42 can ride next to 242.
   A piece therefore only loses when both are on the same motorbike, or when it is one loose
   digit: four riders more on B, no extra mistake.
6. The photos of a race help each other (`together.rs`). That is **not** measured here: neither set
   has a real series in it. Tests cover it; real photos of one race still have to.

## Speed and memory

- With photos of 24 megapixels the first reader takes 0.8 GB of memory at most, every next one about
  0.5 GB more. The app starts as many readers as fit: two on a laptop with 4 GB.
- A Windows machine of GitHub needs 0.6 s for a photo with one rider and 2.8 s for a group of six,
  on one thread.
- A practice race of 4200 photos: 711 s the first time (six readers), and under 3 s to sort it again
  with another start list, because nothing has to be read twice.

## Tried, and not kept

- **Other ready-made networks.** D-FINE (nano) finds fewer of the bikes with a number than
  YOLOX-tiny and takes three times as long; YOLOX-nano is a third faster but misses the bike in
  twice as many photos. The PP-OCRv6 finder does no better than v5 for the same time.
- **More looks**: blurred, or tilted 40°, 60° and 90°. They find more numbers, but none that are
  certain enough to sort by, for half as much time again.
- **Finding digits by their contrast**, without a network. On 79 unread photos it gives 12 right
  numbers and 57 wrong ones.
- **Recognising a rider by the colours** of bike and clothes. Two photos of one rider look no more
  alike than two riders in front of the same photographer.

## What is still missed

Half of the photos with a number on B, and more on A: mud, steep angles, plates of a few pixels, one
lone digit. The networks have never seen a motocross plate.

## How to repeat this

```bash
cargo build --release -p mxsort-cli
target/release/mxsort eval --labels test-data/labels.json --raw test-data/raw --threads 6
target/release/mxsort eval --labels test-data/web/labels.json --raw test-data/web/raw --threads 6
```

# Round 2 - short-side scaling and scoring guards

Date: 2026-09-08/09. Machine: Apple M5 Pro. Binary: `target/release/mxsort` from the
working tree at the time of each run; models `ch_PP-OCRv4_det_infer.onnx` +
`en_PP-OCRv4_rec_infer.onnx` from `models/`. Ground truth `test-data/labels.json`
(360 photos; 191 with at least one confident number, 169 without; one label changed in
this round, see "Label audit").

## What changed since round 1

1. **Detector scaling (branch `wip/short-side-scaling`, now merged).** The photo is
   scaled so its *short side* is `limit_side` (default 960), up or down, capped at 2.5x
   up and 4 MP (`LimitType::Short`). Photos still unknown get a second pass at
   `escalate_side` (default 1600). Round 1 scaled the long side down to 960 and never up,
   which left plate digits in 1024 px web photos at 15-30 px, too small for the DB
   detector (round 1: 132 of 135 unknown positives had no candidate at all).
2. **Scoring guards in `plate.rs`**, each kept only because the sweep below showed it
   lowers WRONG without lowering CORRECT (all measured with the offline scorer, then
   confirmed with `mxsort eval`):
   - *confidence bands*: a read with recognition conf < 0.8 is scaled x0.4, 0.8-0.9 x0.7
     (`confidence_factor`). Measured on the top candidates of the scaled pipeline: conf
     < 0.7 was right 4 times out of 16, 0.7-0.8 5 of 15, 0.8-0.9 13 of 17, >= 0.9 118 of
     156. The size factor (up to 1.5) used to lift a 0.6 read over the threshold.
   - *banner cut-off*: text taller than 14 % of the image height is scaled x0.05
     (`MAX_TEXT_HEIGHT`, `DEMOTED_FACTOR`): never sortable, but still a review suggestion.
     All 12 such top candidates were wrong (grid boards, banners, hallucinated boxes over a
     whole rider).
   - *lone digit*: a single-digit *read* seen in one box only is scaled x0.4
     (`SINGLE_DIGIT_FACTOR`) - judged on what was read, before the start list rewrites it,
     and a demoted box (banner, column) does not count as the second box. Single-digit top
     candidates were right 7 times out of 30 (track markers, logos, cut-off plates, tyres).
   - *frame edge*: a box within 2 % of the image border is scaled x0.5 (`edge_factor`):
     a digit may be outside the frame ("36" for 136, "6" clipped at the top edge).
   - *zero*: "0" is never a rider number unless the start list has one (tyres and rings
     read as 0; the tail digit of a hidden "10"/"40").
   - *number column*: three or more numeric hits stacked in one column with the same left
     edge and text height are a scoreboard, a timing tower or a map legend and are scaled
     x0.05 (`stacked_numeric_hits`). Without it a legend that says "10 m" three times
     summed to a sorted "10", and an LED leaderboard sorted an overview shot into "3"/"25".
   - *escalation keeps a veto*: the second detection pass runs only when the first pass
     found nothing at the threshold; a photo the conflict rule sent to review is not
     re-decided by a narrower second-pass read.
   - *raw score for bursts*: every candidate also carries `raw_score` (the sum before the
     guards); burst smoothing compares that against its fixed contradiction score, so a
     clearly read other number still blocks inheritance after the guards demoted it.
   - *partial-read conflict*: a second candidate scoring at least a fixed 0.33 that
     *contains* the best number ("348" next to a best "34") means the detector clipped a
     digit off the winning box: the photo goes to review. A candidate that is a substring
     of the best ("34" next to "348") is a partial read of the same plate, not a second
     rider.
   - *start list*: unchanged rule, kept deliberately - a strong off-list read stays what
     it says (x0.2, review). An earlier round-2 draft filed a strong read that was a list
     member plus one glued digit ("921" -> 92) under the member; a review of the code
     showed it also files a clean "100" under a list's "10" and two riders 63/65 under
     "6", so it was removed before merging. The remaining adoption (a *weak* read one edit
     from a unique member) is the round-1 behaviour.
3. **Strictness remap** (`threshold_for_strictness`, the one place): piecewise linear,
   0.50 at 0, 0.66 at the default 60, 1.12 at 100 (was 0.30 / 0.66 / 0.90). Chosen from
   the threshold curve below: 0.66 keeps the most correct reads with <= 3 % of all photos
   in a wrong folder, 1.12 is the first point at <= 1 %.
4. **Evaluation rule refinements** (`mxsort eval`), both documented in the JSON as new
   fields: (a) a photo without a confident truth number whose every predicted number is
   one of the labeller's *uncertain* numbers is "unsure", counted neither correct nor
   wrong (`negatives_unsure`; 2 photos); (b) without `--allow-letters` the letter suffix
   is dropped from the truth, so "93" for a rider labelled "93B" is correct (1 photo).
   `all_correct_pct` / `all_wrong_pct` / `all_unknown_pct` over all 360 photos are now
   reported directly. Round 1's numbers below were computed under the old rules.
5. **Test fixture**: `tests/fixtures/plate_18_42.jpg` is now a photo-sized canvas
   (1600x1067) with two plates at ~9 % of the height; the old 880x336 crop had digits at
   65 % of the height, which the banner cut-off rightly ignores.

## Headline numbers (360 photos, 6 threads unless stated)

| config | pos C/W/U (of 191) | neg C/W/unsure (of 169) | ALL correct | ALL wrong | ALL unknown |
|---|---|---|---|---|---|
| round 1, default (long side 960, strictness 60 = thr 0.66) | 40 / 11 / 135 (of 186) | 157 / 17 / - | 54.7 % | 7.8 % | 37.5 % |
| round 1, best (strictness 100 = thr 0.90, start list auto) | 40 / 7 / 139 (of 186) | 162 / 12 / - | 56.1 % | 5.3 % | 38.6 % |
| WIP: short side 960 + escalation 1600, no guards, thr 0.66 | 77 / 25 / 89 | 146 / 23 / - | 61.9 % | 13.3 % | 24.7 % |
| **round 2, default: strictness 60 = thr 0.66** | **75 / 5 / 111** | **163 / 4 / 2** | **66.1 %** | **2.50 %** | **30.8 %** |
| round 2, strictness 0 = thr 0.50 | 79 / 5 / 107 | 160 / 7 / 2 | 66.4 % | 3.33 % | 29.7 % |
| round 2, strictness 100 = thr 1.12 | 48 / 1 / 142 | 166 / 1 / 2 | 59.4 % | 0.56 % | 39.4 % |

In `eval`'s positive-only terms the round-2 default is **39.3 % CORRECT, 2.6 % WRONG,
58.1 % UNKNOWN** of the 191 photos with a confident number (round 1: 21.5 / 3.8 / 74.7 on
186). The three round-2 rows are real `mxsort eval` runs (`bench/round2/eval_s*.json`);
the offline scorer reproduces all three with 0 mismatches. The WIP row is
`bench/round2/eval_wip_baseline_no_guards.json`.

Per strictness with the final pipeline (short side 960, escalation 1600, no start list):

| strictness | threshold | pos C/W/U | neg W | ALL correct | ALL wrong |
|---|---|---|---|---|---|
| 0 | 0.50 | 79 / 5 / 107 | 7 | 66.4 % | 3.33 % |
| ~22 | 0.56 | 79 / 5 / 107 | 5 | 66.9 % | 2.78 % |
| ~37 | 0.60 | 76 / 5 / 110 | 5 | 66.1 % | 2.78 % |
| 60 | 0.66 | 75 / 5 / 111 | 4 | 66.1 % | 2.50 % |
| 72 | 0.80 | 68 / 5 / 118 | 4 | 64.2 % | 2.50 % |
| 81 | 0.90 | 60 / 5 / 125 | 4 | 61.9 % | 2.50 % |
| 90 | 1.00 | 59 / 4 / 127 | 3 | 61.9 % | 1.94 % |
| 93 | 1.04 | 60 / 2 / 129 | 2 | 62.5 % | 1.11 % |
| 100 | 1.12 | 48 / 1 / 142 | 1 | 59.4 % | 0.56 % |
(offline scorer over both hit dumps, identical to `mxsort eval` at 0.50 / 0.66 / 1.12; the
full curve: `python3 bench/offline_eval.py --curve`)

## How the guards were found and checked

1. Baseline on the WIP branch (before any guard): pos C/W/U 77/25/89, neg 146/23:
   correct reads doubled versus round 1 (40 -> 77) but so did wrong folders (28 -> 48,
   13.3 % of all photos).
2. `mxsort analyze --json` for all 360 photos at short side 960 and at 1600 (no
   escalation) gave two hit dumps; a Python port of `plate.rs` + the escalation rule
   (`bench/offline_eval.py`) reproduces the Rust verdicts exactly (0 mismatches on the
   baseline and on the final code) and sweeps a guard or a threshold in seconds.
3. Every WRONG case and 30 sampled UNKNOWN cases were diagnosed by looking at the
   photo, running `analyze` at both sizes and naming the failure. Categories of the 48
   wrong: partial read of the plate 10, track markers and signs 7, jersey/bib numbers 7,
   digit confusions 5, sponsor/brand text 3, engine size badges 2, wrong second rider 2,
   confusable letter 1, background rider 1, label error 2 (one confirmed, below), other 8.
   Of the 30 unknowns, 20 never got a detector box on the plate at either size, 3 got a
   box but a misread, 1 was read correctly below the threshold.
4. Every candidate guard was swept offline (single, then combined) over thresholds
   0.46-1.44; kept only if WRONG fell at equal or better CORRECT. Rejected: a stricter
   threshold for escalation-only reads (drops 9 correct to save 2 wrong), a per-glyph
   aspect guard, capping the size factor for single-box reads, a cross-scale
   confirmation pass (no gain; costs a second pass on most photos).

Offline frontier (max correct reads subject to a wrong-folder ceiling over all 360):

| pipeline | <= 3 % wrong | <= 2 % | <= 1 % |
|---|---|---|---|
| WIP baseline (no guards) | thr 1.20: 40 correct | thr 1.30: 22 | thr 1.40: 8 |
| + confidence bands, banner, lone digit | thr 1.04: 59 | thr 1.12: 47 | thr 1.30: 22 |
| + conflict rule, unsure/letters metric | thr 1.04: 60 | thr 1.04: 60 | thr 1.26: 27 |
| + frame edge, zero, number column (final) | thr 0.54: 79 / thr 0.66: 75 | thr 1.04: 60 | thr 1.12: 48 |

## Review of the round-2 code

The diff and the surrounding modules were read for correctness, regressions, safety and
performance, and every finding was tried on the real functions before it counted
(20 findings). Confirmed and fixed before merging to
`main`, each with a unit test: the conflict floor scaled with the strictness threshold
(a photo in review at strictness 60 could be *sorted* at 79+; now a fixed 0.33), the
strong-read start-list adoption (removed, see above), the lone-digit guard keyed on the
number *after* the start list rewrote it (now on the read), the burst contradiction check
comparing guard-scaled scores (now `raw_score`), banner/column hits dropped from the
review candidates (now demoted x0.05), two stale expectations in the headless Tauri test
(a bib and a grid board must stay unknown), the Python port ignoring `--allow-letters`,
and the eval's "unsure" verdict missing for photos with a confident number. Refuted (kept
as designed): letters-off mapping a "93B" plate through the confusable map, a NaN path
that is unreachable, the lone-digit cap making a one-box single digit unsortable at the
default, and the escalation rule overriding a first-pass veto (fixed anyway, above,
because it only moves photos towards review).

## Label audit

The diagnosis flagged 3 possible label errors. Each was checked twice, and one was
accepted: `wm_89084800.jpg` `plate_readable` clear -> none
(the only legible 28 is the jersey print; front board mud-covered, side plate behind the
boot; the number itself stays). Rejected: `ov_52f6cd5e` (a rally *car* with door number
76: by the labelling rules a car number is not a rider number, so it stays a negative
and counts as a wrong folder whenever the OCR reads it; the real user's folders contain
no cars) and `wm_4637057` (jersey 108 stays a confident number).

## Timing

Apple M5 Pro; the machine was also busy with the labelling, so the wall
numbers are a few percent pessimistic. `mxsort eval`, default pipeline = short side 960 +
escalation to 1600 for photos still unknown.

| what | threads | per photo |
|---|---|---|
| 360 web photos (1024 px), default pipeline | 1 | **815 ms** (293 s total; 72 second passes adopted, ~280 run) |
| same, escalation off | 1 | 274 ms (99 s), but correct 75 -> 55 |
| same, default pipeline | 6 | 188 ms wall (68 s); 1110 ms per worker |
| one 6000x4390 JPEG (26 MP camera file, read in the first pass) | 1 | **320-328 ms** including decode |
| the same file forced through the 1600 pass (`--limit-side 1600 --no-escalate`) | 1 | 692 ms |

Round 1's `max 960` pipeline cost 129 ms/photo at 1 thread without escalation; the
short-side policy feeds the detector 2.25x the pixels for these web photos (1440x960
instead of 960x640), hence 274 ms. A 6000x4000 camera JPEG is *downscaled* to 1440x960,
so its first pass costs the same plus the decode.

Weak-laptop estimate (a 6x single-core factor): first pass ~2 s per photo,
second pass ~4 s more; if every second photo needs the second pass, ~4 s per photo per
core; a 2-4 core laptop runs 1-3 workers, so 2-6 hours for 8000 photos. The user guides
now say "1 to 3 seconds per photo, 2 to 6 hours for 8000; let it run overnight" instead of
"about 1 second, a good 2 hours". Sharp 24 MP frames should need the second pass far less
often than these blurry, upscaled web photos (the worst case for first-pass recall), so the
real number is probably at the low end; measure it on her photos before tuning. Levers if
it is too slow: a 736-800 px first pass, escalating only when the first pass saw at least
one digit box, and a plate-region crop recognised at native resolution instead of a full
1600 px detector pass.

## What is left

- Recall: 111 of the 191 photos with a confident number (58 %) are still unknown at the default. 20 of 30 sampled unknowns never get a detector box on the plate
  at either size: stylised outlined fonts, plates at 30-45 degrees (one photo is found
  immediately when the frame is rotated 40 degrees), and plates under 20 px. This is the
  plate-region step, not a scoring problem.
- Wrong folders that no scoring guard can see: legible bib/jersey numbers without a bike
  (7), model badges ("XR750", "75 EUROPA"), confident digit confusions (405/406, 105/109).
- The remaining wrong cases at the default are listed in `bench/out/eval_round2_s60.json`.


---

# Round 1 - long-side scaling (history; superseded by round 2 above)

Date: 2026-09-08. Machine: Apple M5 Pro (6 worker threads used by `mxsort eval`).
Binary: `target/release/mxsort` built from the working tree at the time of the run
(`cargo build --release -p mxsort-cli`), models from `models/` (default detector
`ch_PP-OCRv4_det_infer.onnx`, recognizer `en_PP-OCRv4_rec_infer.onnx`).

## Method

* Ground truth: `test-data/labels.json`, 360 photos. At run time 186 photos had at least
  one truth number (positives) and 174 had none (negatives); 183 are labelled
  `plate_readable = clear`, 48 `partial`, 129 `none`.
* Command: `mxsort eval --labels test-data/labels.json --raw test-data/raw --json`
  with `--strictness`, `--limit-side`, `--start-list auto`, `--no-escalate`, `--threads`.
  Nothing is moved; no burst grouping.
* Verdict rule (as implemented in `eval`): photo with >= 1 truth number: CORRECT if the
  prediction is non-empty, every predicted number is in truth or uncertain and at least
  one truth number is predicted; WRONG if any predicted number is outside
  truth+uncertain; UNKNOWN if the prediction is empty. Photo without truth numbers:
  CORRECT if the prediction is empty, else WRONG.
* Percentages: `eval` reports CORRECT/WRONG/UNKNOWN over the positives only
  (`pos_*` columns). This report also gives "ALL" percentages over all 360 photos
  (negatives count as CORRECT when nothing is predicted, WRONG otherwise), because the
  wrong-folder rate the user sees includes the negatives.
* Sweep: strictness {30,40,50,60,70,80,90} x limit side {736,960,1280} x start list
  {none,auto} x escalation {on,off}. Escalation is a second pass at 1280 px when the
  first pass is UNKNOWN and the image is larger than the limit side, so at limit side
  1280 it is a no-op and only "on" was run. Strictness 100 was added afterwards because
  the trend was still improving at 90. 81 runs total; all in
  `bench/out/eval_sweep.csv`.
* Timing: `wall_ms_per_photo = wall_secs / 360` (what the user experiences with the
  automatic 6 threads); `compute_ms_per_photo` is the mean per-photo latency inside a
  worker (workers run concurrently, so it is larger than wall). One run at
  `--threads 1` gives the single-core number. The sweep ran while
  `cargo test` and `mxsort analyze` were running on the same machine, so sweep timings are
  ~10 % pessimistic; the best configuration was re-timed on a quiet machine (below).
* Failure analysis: `mxsort analyze --json` on every WRONG case of the best
  configuration; 5 of them opened and checked by eye. Additionally `analyze` over all
  360 photos at 960/escalate to get (a) an offline threshold curve at finer steps than
  the sweep and (b) why the UNKNOWN cases are unknown.

## Headline numbers

| config | pos C/W/U (of 186) | neg C/W (of 174) | ALL correct | ALL wrong | ALL unknown | wall ms/photo |
|---|---|---|---|---|---|---|
| current default: strictness 60 (thr 0.66), 960, escalate, no start list | 40 / 11 / 135 | 157 / 17 | 54.7 % | 7.8 % | 37.5 % | 62 |
| **best: strictness 100 (thr 0.90), 960, escalate, start list auto** | **40 / 7 / 139** | **162 / 12** | **56.1 %** | **5.3 %** | **38.6 %** | **57** (quiet machine) |
| best without start list: strictness 100, 960, escalate | 38 / 7 / 141 | 161 / 13 | 55.3 % | 5.6 % | 39.2 % | 67 |
| fastest reasonable: strictness 90, 1280, (no escalation possible), start list auto | 38 / 8 / 140 | 161 / 13 | 55.3 % | 5.8 % | 38.9 % | 42 |
| lowest wrong rate: strictness 100, 736, no escalation, start list auto | 18 / 2 / 166 | 165 / 9 | 50.8 % | 3.1 % | 46.1 % | 17 |

In `eval`'s own positive-only terms the best configuration is **21.5 % CORRECT,
3.8 % WRONG, 74.7 % UNKNOWN**. Single thread, best configuration: **325 ms/photo (wall 116.8 s for 360 photos)**
(no escalation: 129 ms/photo). A laptop 6x slower than this M5 Pro would need roughly
**1.9 s/photo on one core** (about 1000 photos in 32 minutes single-threaded; a
4-core laptop would be ~3x faster than that).

The dominant fact: **positives CORRECT is capped at 40/186 in every configuration**,
including strictness 30 (threshold 0.48). 132 of the 135 UNKNOWN positives of the
default run have *no candidate at all* (top score 0). Strictness, limit side and start
list only trade WRONG against UNKNOWN among the ~50 positives where the OCR produces a
number; they cannot recover the other ~135. See "Why the unknowns are unknown".

## Best rows per limit side (from the sweep; ALL = over 360 photos)

| side | esc | start list | strictness (thr) | pos C/W/U | neg C/W | ALL correct | ALL wrong | wall ms |
|---|---|---|---|---|---|---|---|---|
| 736 | on | auto | 100 (0.90) | 40 / 9 / 137 | 162 / 12 | 56.1 % | 5.8 % | 58 |
| 736 | on | none | 90 (0.84) | 39 / 9 / 138 | 161 / 13 | 55.6 % | 6.1 % | 58 |
| 736 | off | auto | 100 (0.90) | 18 / 2 / 166 | 165 / 9 | 50.8 % | 3.1 % | 17 |
| 736 | off | none | 90 (0.84) | 18 / 2 / 166 | 164 / 10 | 50.6 % | 3.3 % | 19 |
| 960 | on | auto | 100 (0.90) | 40 / 7 / 139 | 162 / 12 | 56.1 % | 5.3 % | 61 |
| 960 | on | none | 90 (0.84) | 39 / 8 / 139 | 161 / 13 | 55.6 % | 5.8 % | 65 |
| 960 | off | auto | 90 (0.84) | 26 / 2 / 158 | 164 / 10 | 52.8 % | 3.3 % | 30 |
| 960 | off | none | 90 (0.84) | 25 / 4 / 157 | 163 / 11 | 52.2 % | 4.2 % | 30 |
| 1280 | n/a | auto | 100 (0.90) | 38 / 8 / 140 | 163 / 11 | 55.8 % | 5.3 % | 40 |
| 1280 | n/a | none | 90 (0.84) | 36 / 9 / 141 | 162 / 12 | 55.0 % | 5.8 % | 41 |

Full sweep: `bench/out/eval_sweep.csv` (81 rows; columns `strictness, threshold,
limit_side, start_list, escalate, threads, pos_*, neg_*, all_*_pct, wall_ms_per_photo,
compute_ms_per_photo, wall_secs, escalated`).

### Offline threshold curve (960 + escalation, no start list, thresholds beyond the 0.90 cap)

Computed from `analyze --json` over all 360 photos by re-applying the decision rule at
each threshold (multi-rider rule approximated as "second candidate >= thr+0.1 with its
own boxes"; the 0.66/0.84/0.90 rows agree with the real `eval` runs within 1 photo).

| threshold | pos C | pos W | pos U | neg C | neg W | ALL correct | ALL wrong |
|---|---|---|---|---|---|---|---|
| 0.30 | 40 | 13 | 134 | 145 | 28 | 51.4 % | 11.4 % |
| 0.50 | 40 | 12 | 135 | 147 | 26 | 51.9 % | 10.6 % |
| 0.66 (strictness 60 today) | 40 | 11 | 136 | 156 | 17 | 54.4 % | 7.8 % |
| 0.80 | 39 | 9 | 139 | 160 | 13 | 55.3 % | 6.1 % |
| 0.90 (strictness 100 today) | 38 | 7 | 142 | 160 | 13 | 55.0 % | 5.6 % |
| 1.00 | 31 | 3 | 153 | 161 | 12 | 53.3 % | 4.2 % |
| 1.10 | 23 | 1 | 163 | 164 | 9 | 51.9 % | 2.8 % |
| 1.20 | 17 | 0 | 170 | 169 | 4 | 51.7 % | 1.1 % |
| 1.30 | 8 | 0 | 179 | 170 | 3 | 49.4 % | 0.8 % |

Correct reads mostly score >= 0.9 (front + side plate add up towards the 1.5 cap), wrong
ones cluster between 0.9 and 1.2, but they overlap: **no threshold reaches <= 2 % WRONG
over all photos without giving up more than half of the CORRECT positives** (1.15-1.2
gives ~1.5 % wrong at 17-20 correct positives instead of 38-40). Over positives only
(`eval`'s definition) <= 2 % WRONG is reached at threshold 1.0 (3/186 = 1.6 %, 31
correct) without a start list, or already at 0.48-0.90 with `--start-list auto` and
escalation off (2/186 = 1.1 %, 26-27 correct).

## Why the unknowns are unknown (the real bottleneck)

`analyze` on the 132 no-candidate positives of the default run:

| what the OCR returned | photos |
|---|---|
| no text box at all on the whole image | 68 |
| boxes only on sponsor / brand text, none on the plate | 57 |
| digits found, but other ones (e.g. `500Px`, `iCR157`) | 4 |
| truth digits inside a longer read (`KX450F2014`, `4100`) | 3 |

Examples checked by eye: `ov_3d975693-...jpg` (orange KTM, side plate "99", large and
sharp: zero boxes) and `ov_8b47e840-...jpg` (KTM mid-air, tilted white side plate
"572": zero boxes). The DB text detector (PP-OCRv4 det) is trained on text lines and
does not fire on big, bold, tilted, often outlined plate digits. This is not fixable
with the scoring parameters. A quick check with rapidocr on 40 of these images:
lowering `box_thresh` 0.5 -> 0.2 and raising `unclip_ratio` 1.6 -> 2.5 recovers 1/40;
the PP-OCRv5 mobile detector at default thresholds recovers 4/40 (and adds more junk
boxes). Escalation (a second pass at native 1280 px) is what recovers 14 positives
(26 -> 40); it is multi-scale detection, not the threshold, that helps.

## WRONG cases of the best configuration (strictness 100, 960, escalate, start list auto)

19 WRONG photos (7 positives, 12 negatives), `analyze --json` on each, 5 opened by eye
(marked *). Categories:

| # | category | photos |
|---|---|---|
| 7 | Genuine number, but not a bike plate and no bike in frame: Monster pit board "30"/"3"/"30"/"5" (`ov_544ba904`, `ov_54801dc9`, `ov_d5a01452`, `ov_d981cbd3`*), camera operator's vest "34" (`wm_142099799`), model name "75" on a display Derbi (`wm_48641202`), "10 m" scale bar of a line drawing (`wm_89622879`) | box heights 15-29 % of the image height; conf 0.96-1.00 |
| 4 | Partial read of the true plate (a digit hidden/dropped, so a shorter wrong number wins): 921 -> "92" (`wm_10579311`), 31 -> "3" (`wm_65398358`), 23 -> "3" (`wm_65398398`*: the front plate "23" is not detected at all, the side plate loses its "2" behind the leg), 15 -> "5" (`wm_80930989`) | 3 of the 4 are single digits |
| 3 | Number on jersey back / helmet only, labelled *uncertain* with no truth number (`wm_46497549` "69", `wm_71469005` "55", `wm_71469011` "99") | counted WRONG by the rule (truth empty); arguably useful to the photographer |
| 3 | Digit misread: 406 read as `40S` -> 405 via the S->5 confusable (`wm_98969500`*), 35 read as "55" in a 12-rider start (`wm_15863339`*), 42 read as "23" (`wm_69850451`) | conf 0.69-0.93 |
| 2 | Sponsor text read as a number: "24MX" balloon -> "24" while the side plate 104 is read as `2AM` (`wm_74177640`*), "TaL" logo + a stray "5" (`wm_15865470`, conf 0.55) | |

Without a start list the same run has 5 additional WRONG photos of the same kinds:
rally car door number "76" (`ov_52f6cd5e`), exhibit card "T74" -> 774 (`wm_16968897`),
"317" misread (`wm_4077713`, truth 19), helmet "37" vs plates 35/59 (`wm_89084017`),
and `wm_98969500` above. The classic "16 read as 18" type is rare here (3/19); the
main leak is **big genuine digits that are not on a bike** and **partial reads**.

## Recommendations

1. **Default limit side: keep 960 with escalation on.** 960+escalate gives the most
   correct positives (40) at 57-65 wall ms/photo. 736+escalate is equal in accuracy
   (40 / 9) and ~10 % faster; 1280 without a second pass is the fastest of the accurate
   settings (40 ms/photo, 38 correct) because escalation re-runs ~85 % of the photos
   (everything still UNKNOWN after pass 1, and nearly all test photos are > 960 px).
   For the "weak laptop" preset use 1280 direct (or 736 + escalate); for the
   "fast/unknown-heavy" preset 960 without escalation (30 ms/photo, 26 correct).
2. **Strictness mapping: the default 60 -> 0.66 is too loose.** From 0.66 to 0.90 the
   wrong rate falls from 7.8 % to 5.6 % (11 -> 7 wrong positives) while CORRECT is
   unchanged (54.4 % -> 55.0 %); the best sweep rows are all at strictness 90-100.
   Suggested remap `threshold = 0.40 + 0.85 * s` (0 -> 0.40, 60 -> 0.91, 100 -> 1.25):
   the default lands at ~0.90 and the top of the slider reaches the ~1.2 region that
   is < 2 % wrong over all photos (17-20 correct positives, 0-1 wrong). Keep
   `multi_threshold = threshold + 0.1`. Do not go beyond 1.3: the score cap is 1.5 and
   nothing is sorted at 1.5.
3. **Escalation is worth its time.** It roughly doubles the wall time (30 -> 62
   ms/photo at 960) and raises correct positives from 25-27 to 39-41 (+7.5 points of
   positives) for +2 wrong negatives; overall CORRECT 52 % -> 56 %. Cheaper variant with
   the same accuracy: 736 + escalate. Better variant to try: keep the hits of *both*
   passes (union) instead of replacing pass 1 by pass 2; 960 catches a few plates 1280
   misses and vice versa (960+esc 40 correct vs 1280 direct 38).
4. **Start list helps against WRONG, not against UNKNOWN.** At the current default it
   cuts wrong positives 11 -> 7 (and 5 -> 2 with escalation off); at strictness 100 it
   adds +2 correct and -1 wrong. Worth keeping and worth asking the user for, but it
   moves the overall wrong rate by ~1 point only.
5. **Scoring logic** (based on the 19 + 5 wrong cases; numbers from the 58 sorted photos
   of the 960/escalate run at threshold 0.9):
   1. Cap the size factor from above: 6 of the 20 wrong decisions have a box height
      > 14 % of the image height (pit boards, vest, jersey), **0 of the 38 correct ones
      do** (correct plates: 3-10 %, median 5 %). Text taller than ~14 % of the image
      should get a factor of ~0.3 instead of the current 1.5 clamp. This alone removes
      6 wrongs (5.3 % -> 3.6 % over all photos) at no cost on this set.
   2. Single-digit numbers need more evidence: 4 of 20 wrong top candidates are single
      digits ("3", "5"), 1 of 38 correct ones is. Require a second box (front + side
      plate), a higher threshold (+0.2) or conf >= 0.9 for 1-digit candidates; the
      "23 -> 3", "31 -> 3", "15 -> 5", pit-board "3"/"5" cases go to review instead of a
      wrong folder.
   3. Start list: adopt insertion edits even for strong reads. `92` (conf 1.0) with
      `921` on the list stays "92" today because `START_LIST_ADOPT_MAX_CONF` blocks the
      neighbour rewrite for confident reads. A *missing* digit (insertion edit, unique
      neighbour) is the plate-edge/mud case and should be adopted regardless of conf;
      keep the block for substitutions (16 vs 18).
   4. Confusable reads should not reach the sorted folder alone: `40S -> 405` (factor
      0.85, conf 0.85, score 0.96) still passed. Require a confusable-derived number
      to be confirmed by a second box or by the start list, or lower the factor to
      ~0.6 so it stays below 0.9 unless corroborated.
   5. Down-weight numbers glued to letters in the same box or line (`24MX`, `T74`,
      `TaL 5`, `10 m`): a token whose neighbours in the same hit are alphabetic (not a
      known separator like `#`) is sponsor/exhibit text with a probability that on
      this set is 4/4; apply a factor of ~0.5 as is already done for long lines.

   What scoring cannot fix: the ~135 clear plates the detector never boxes. The next
   accuracy step is a plate/digit detector (or a detector fine-tuned on MX plates)
   feeding the existing recognizer, not more tuning of the thresholds.
