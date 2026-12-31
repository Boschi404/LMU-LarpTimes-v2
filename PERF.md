# PERF.md — performance ledger (Wave 3, task I — honest scaffold)

**Status: SCAFFOLD — nothing in this file is MEASURED.** Every verdict cell
is deliberately `PENDING`: measurements happen at port-integration on real
hardware (target machine, iGPU, SSD), not in this subagent's sandbox. This
file exists so the integration step has one table, one command per row and
no invented numbers.

## How to run the scaffold benches

`benches/run.rs` is env-gated: plain `cargo test` skips the measurement
body (the gate stays fast and green). One command prints all five rows:

```bash
LARPTIMES_BENCH=1 cargo test --bench run -- --nocapture
```

Harness constraint (documented, deliberate): `Cargo.toml` has no
`[[bench]]` section and is frozen for subagent I, so `benches/run.rs` is
auto-discovered with `harness = true` (libtest). Criterion's harness
(`criterion_group!`/`criterion_main!`) requires `harness = false`, which is
a Cargo.toml change — the upgrade path is a **one-block Cargo.toml edit
owned by the integrator**:

```toml
[[bench]]
name = "run"
harness = false
```

plus swapping the env-gated body for `criterion` groups (criterion 0.8.2 is
already in dev-dependencies). Until then this file follows the binary-style
stats-runner spirit of the Arena `benches/run.ts` harness: per-op timings,
p50/p95, printed.

## Ledger — scaffold benches (measurable today)

Interim floors are engineering budgets derived from the repo contracts
(R-01 pacing: 20 Hz / 50 ms floor between polls; demo race scale). **PART B
of the port kit owns the authoritative contract targets — replace the floor
values at integration if PART B differs.** Units match the bench rows.

| # | Target (contract) | Metric | Floor (interim, TBC vs PART B) | Exact command | Verdict |
|---|---|---|---|---|---|
| T1 | Telemetry poll: 20 000 `next_frame` calls on the synthetic source | µs/frame p95 | ≤ 200 µs/frame | `LARPTIMES_BENCH=1 cargo test --bench run -- --nocapture` | PENDING |
| T2 | Overlay model-refresh pipeline, cached: 4 000 frames, detector + fit/DP re-run only on lap events | µs/frame p95 (p50 = cached path) | ≤ 500 µs/frame cached, ≤ 5 ms on refresh frames | same as T1 | PENDING |
| T3 | Cold start: `Store::open` on fresh SQLite + session + 50-lap batch + first snapshot query | µs/op p95 | ≤ 150 000 µs (150 ms) | same as T1 | PENDING |
| T4 | Strategist DP: 80-lap race, 3-stop budget, fitted model | µs/solve p95 | ≤ 5 000 µs (5 ms) | same as T1 | PENDING |
| T5 | Degradation fit: centred design + slope prior + plausibility window, 200 laps | µs/fit p95 | ≤ 1 000 µs (1 ms) | same as T1 | PENDING |

## Ledger — port-integration-only rows (docs/PORT.md item 8 + harness equivalents)

These need the finished surfaces (egui paint path, axum handlers, counting
allocator, seeded archive). Commands below are the exact integration-time
invocations; scaffolding lands with the sibling layers, not before.

| # | Target (contract) | Metric | Floor (interim, TBC vs PART B) | Exact command | Verdict |
|---|---|---|---|---|---|
| P1 | Zero-allocation telemetry loop (counting `#[global_allocator]`) | allocations/frame | 0 per steady-state frame | integration bench (counting allocator harness) | PENDING |
| P2 | RSS sampling over a 1 h synthetic session | MB peak | ≤ PART B value | integration harness (RSS sampler) | PENDING |
| P3 | Overlay frame: egui frame-to-pixel marker on the iGPU | ms/frame p95 | ≤ 8.3 ms (120 Hz budget) | integration bench (egui paint timing) | PENDING |
| P4 | Cold start to first painted overlay panel | ms | ≤ 2 000 ms | integration bench (frame-to-pixel + process start) | PENDING |
| P5 | Dashboard TTFB: axum handler against the seeded SQLite file | ms p95 | ≤ 200 ms | integration bench (axum handler timing) | PENDING |
| P6 | 50k-lap archive bench (seeded store, filtered page query) | ms p95 | ≤ 300 ms | integration bench (archive seeding + query) | PENDING |

## Notes

* The five scaffold rows measure **lib primitives** (synthetic source,
  detector, fit, DP, store) — the real overlay/dashboard plumbing lands
  with subagents G/H and is measured by P1–P6.
* Fixture data is deterministic (no PRNG): `fabricated_laps` /
  `fabricated_lap_rows` in `benches/run.rs`, and the seeded
  `SyntheticConfig` (default seed) for the frame producers.
* Reports must quote p50 **and** p95; never a single mean.
* When the integrator adopts `harness = false` + criterion, keep this
  table as the ledger of record: criterion rows map 1:1 onto T1–T5.
