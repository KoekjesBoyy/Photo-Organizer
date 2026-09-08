# MX Sorter - evaluation of the real Rust pipeline on the labelled test set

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
