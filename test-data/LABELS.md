# Ground-truth labels for `test-data/raw/`

`labels.json` holds one entry per file in `test-data/raw/` (openly licensed test photos). Labels were produced by a first labeling pass and then a second, independent verifier pass over every entry with `verified: true`.

## Counts

| Metric | Count |
|---|---|
| Total entries (= files in `raw/`) | 360 |
| `plate_readable: clear` | 188 |
| `plate_readable: partial` | 48 |
| `plate_readable: none` | 124 |
| `multi_rider: true` | 87 |
| Entries with at least one confident number | 192 |
| Entries reviewed by the verifier (`verified: true`) | 244 |
| Entries the verifier changed (`changed_by_verifier: true`) | 10 |
| Entries not labeled (image could not be viewed; notes say "unreadable file ... needs relabel") | 0 |

The 8 entries that could not be viewed in the first pass (`ov_e2d02966`, `ov_e600c2f3`, `ov_e6b9aaf2`, `ov_e8b15fee`, `ov_ec210e10`, `ov_fd06e46f`, `wm_10301103`, `wm_10301109`) were relabeled in a later pass from re-encoded copies of the images. They carry real labels now but have not been through the verifier (`verified: false`).

## Schema

```json
{
  "file": "wm_1234.jpg",
  "numbers": ["21"],            // confident race numbers, as strings
  "uncertain_numbers": ["24"],  // plausible but unconfirmed readings
  "plate_readable": "clear" | "partial" | "none",
  "multi_rider": false,
  "notes": "free text; verifier remarks appended after ' | VERIFIER: '",
  "verified": true,             // reviewed by the second pass
  "changed_by_verifier": false  // verifier altered numbers/uncertain/plate_readable
}
```

## Labeling rules

1. **`numbers`** contains a rider number only when it is unambiguously legible. Numbers are stored as strings and may contain letters when printed on the plate (e.g. `5R`, `H8`).
2. **`uncertain_numbers`** holds readings that are plausible but not certain: partially occluded digits, motion blur, tiny distant plates, or alternative readings of the same plate (e.g. `19` and `191`). A number never appears in both lists.
3. **`plate_readable`** describes the bike's number plates, not the jersey:
   - `clear`: at least one plate (front or side) is fully legible.
   - `partial`: a plate is visible but digits are only partly legible or unreadable (mud, angle, blur, occlusion, too small).
   - `none`: no number plate visible, no bike, or not a motocross photo.
4. **Jersey backs, bibs, helmets, pit boards**: a number read only from a jersey back or bib is normally placed in `uncertain_numbers` with `plate_readable: none/partial`. Exception: in a handful of entries the verifier promoted a crisply legible bib/jersey number to `numbers` (noted in `notes`, e.g. `ov_4ee2cd3e` 310, `wm_4637057` 108, `wm_17809666` 112, `wm_67685440` 39, `wm_80931137` 3, and vintage bib races such as `wm_89082716`). If evaluation must be plate-only, demote those per the notes. Helmet numbers and pit-board numbers are always uncertain or excluded.
5. **Distractors are excluded**: sponsor text, rider names, model badges (`XR 750`, `650`, `250`), road registration plates, scoreboard/podium digits, class stickers, banner text, exhibit cards. They are mentioned in `notes` so OCR false positives can be explained.
6. **`multi_rider`** is true when more than one rider/bike is prominent in the frame (not for a wheel fragment at the edge or a tiny background rider). It is also true for mass starts where no plate is readable.
7. **Non-motocross images** (BMX, MTB, cyclocross, cars, skis, microscopy, documents, portraits) are labeled with their actual content: a legible race plate on a BMX/MTB is still recorded in `numbers`; images without any plate get `none`.
8. Both `numbers` and `uncertain_numbers` list every rider in frame, not only the main subject.
