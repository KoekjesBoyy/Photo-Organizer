# mxsort-core

The engine of MX Sorter: reads the race numbers in motocross photos and sorts the photos into a
folder per rider. Runs on the processor, without internet. How the parts work together is in
[`docs/ARCHITECTURE.md`](../../docs/ARCHITECTURE.md).

| | |
|---|---|
| `run.rs` | the whole job: find, read, decide, move; stops and goes on at any moment |
| `scan.rs` | which photos are in a folder, and which of those are in a race already |
| `recognize.rs` | reads many photos at once, one reader per worker |
| `ocr/reader.rs` | reads one photo, one rider at a time |
| `ocr/bikes.rs`, `det.rs`, `rec.rs` | the three networks: motorbikes, text, characters |
| `ocr/pyramid.rs`, `imgops.rs`, `geom.rs`, `session.rs` | pictures and shapes for those networks |
| `score.rs` | how likely every number is, with the start list; weights in `score_weights.in` |
| `plate.rs` | which numbers get the photo |
| `together.rs` | what the photos of a race tell about each other: bursts, and who takes part |
| `cache.rs` | everything that was read, so that nothing is read twice |
| `manifest.rs` | the record of a run: plan, journal, and going on after a crash |
| `fileops.rs` | moving, copying and undoing without ever losing a photo |
| `race.rs` | a sorted race, and changing it by hand |
| `time.rs`, `thumbs.rs`, `system.rs`, `settings.rs`, `types.rs` | capture times, small pictures, memory and disk space, settings, shared types |

```bash
cargo test --profile ci -p mxsort-core                        # everything
cargo test --profile ci -p mxsort-core --test whole_run       # real photos, from start to undo
```

`tests/fixtures/README.md` says where the test photos come from.

## Good to know

- The networks are loaded by `ort` 2.0.0-rc.13 with ONNX Runtime linked into the program. The API
  differs between release candidates: read `~/.cargo/registry/src/*/ort-2.0.0-rc.13/src`.
- Every worker has its own networks on one thread. That is faster for many photos than one
  network on many threads, and memory decides how many fit (`effective_threads`).
- After a change in what is read, raise `ENGINE` in `cache.rs`: older readings are then not used.
- After a change in the clues of `score.rs`, fit the weights again: `bench/fit_score.py`.
