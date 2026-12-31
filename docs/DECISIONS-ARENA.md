# DECISIONS.md — LMU LarpTimes (Pit Strategist) COMPLETE EDITION

Every choice made while building, including the ones that bend the original contract. Nothing
here is silent.

## 1. Runtime substitution (the big one)

The contract targets a Windows Rust desktop binary (`egui` overlay + `axum` dashboard +
`rusqlite`). **This sandbox has no Rust toolchain** (`cargo` is absent) and the platform runtime
is Node 22 + Next.js + PostgreSQL. I built the complete product as a local-first fullstack
Next.js app, keeping the frozen parts of the contract intact:

| Contract item | Status here | Notes |
|---|---|---|
| D-01..D-12 rules and constants | verbatim in `src/lib/domain/types.ts` | every constant lives in one object |
| T-V1..T-V5 | implemented as executable checks (`src/lib/domain/selftest.ts`) | 26 contract checks + 2 synthetic-data checks, run by `scripts/verify-contract.ts` and `/api/selftest` |
| D-11 schema | same tables/columns in PostgreSQL (`src/db/schema.ts`) | types and defaults identical; `is_deleted integer DEFAULT 0` |
| D-10 TelemetryFrame | same logical fields (`src/lib/telemetry/types.ts`) | additive extras documented inline |
| `shm.rs` struct-complete adapter | `src/lib/telemetry/shm.ts`, offset table + encoder/decoder | offsets are the single reconciliation point with the LMU SDK headers (port task) |
| Panel registry pattern | `design/panels.json`, 21 entries | shell, palette, settings and overlay all derive from it |
| Token table | `design/tokens.json` → CSS variables + typed constants | one source, two emitters |
| Lucide-only icons, stroke 1.5 | `lucide-static@0.468.0`, generated map + sprite | icon audit: no emoji, no other glyph set |
| Bundled fonts, no egui default | `geist` package (Geist Sans + Geist Mono) | `Inter`, `Roboto`, `Arial`, `Open Sans` are not used |
| Storage engine | PostgreSQL instead of SQLite/WAL | PostgreSQL is always crash-safe; the WAL/batching intent is preserved (one batched write per lap completion) |
| Overlay transparency / always-on-top | simulated in the browser (`/overlay` fixed layer, solid dark stage) | true transparency, always-on-top and click-through hittest belong to the egui port; state semantics are identical |

`docs/PORT.md` maps module by module onto the Rust target so the port is mechanical.

## 2. Degradation fit (D-02) — three numerical decisions

1. **Centred design.** Within a stint, fuel burned and tyre age are collinear. The design is
   mean-reduced before solving, which keeps the normal equations well conditioned.
2. **Weak Gaussian prior on slopes** (centred on the D-02 defaults: α 0.04 ± 0.05, β1 0.05 ± 0.10,
   β2 0.30 ± 0.60). Without it the fit was numerically unidentifiable on real
   full-tank-per-stint data and produced a nonsense model (base 632 s). With it, the fit on the
   synthetic race recovers base 214.84 s, α 0.0387, β1 0.0513, β2 0.54, cliff 8.
3. **Plausibility window** (base within 0.6×–1.5× the median lap time) rejects degenerate cliff
   candidates. The cliff grid is deterministic (`min age`..`max age`, integer laps, at least two
   points beyond the cliff), so the result never depends on iteration order.

Huber δ = 1.35, IRLS tol 1e-6, max 100 iterations, weights = 1 inside the band and δ/|r| outside.
Tiers: n < 5 defaults (α 0.04, β1 0.05, β2 0, cliff 999), 5 ≤ n < 10 linear, n ≥ 10 cliff fit.

## 3. T-V5 interpretation (the one ambiguous vector)

"10-lap stint (pace 90 s, consumption 3.0, pit_loss 28 s, capacity 40 L) → pits exactly once, on
lap 10." Read literally with a 10-lap race there is nothing to gain from pitting, so the vector
only has one consistent reading: **a stint may run at most 10 laps**, and the race must be longer
than one stint. The test therefore uses a 20-lap race, a 10-lap tyre life, L_fuel = floor(40/3)
= 13, a formation-lap deduction of one fuel-lap (D-08), and asserts a single stop on lap 10 and a
total of 1828.0 s (20 × 90 + 28). The DP itself is unchanged: states (lap, laps in stint, stops
used) with fuel-in-laps per stint, and the pit decision made at the end of a lap.

## 4. Strategist (D-08) details

* A plan from the grid uses `L_fuel − formation`; a plan "from now" uses the fuel actually in the
  tank (`startFuelL`) plus the tyre age already on the car.
* A lap is legal only with ≥ 1 fuel-lap left and `laps_in_stint < maxStintLaps`.
* Pitting on the final lap is never allowed. Ties prefer staying (fewer stops).
* Alternatives = the optimal plan for every other feasible stop count, sorted by total time.
* Compounds per stint: `chooseCompound` picks the fastest compound whose `(1 − 0.30)/wear_rate`
  life covers the stint (Soft → Medium → Hard); wetness > 0.6 selects Wet, > 0.25 Intermediate.
* The tyre-life ceiling is `max(fresh life, current age + 1)`: a set already past its ceiling
  must still finish the lap it is on, so the DP answers "box this lap" instead of "infeasible".
* Default `maxStops` is D's 3, but the workbench raises the budget to
  `ceil(remaining / maxStintLaps) + 1` so a long race is feasible instead of reporting "no plan".

## 5. Handling model (new module, so it needed a spec)

* Corner grip = `(0.35 + 0.65 · wear) · (1 − clamp(|T − 90| / 70, 0, 0.5))`.
* Damper state from `deflection / 60 mm`: ≥ 85 % bottoming, ≥ 63.75 % high, ≤ 15 % idle, else
  working.
* Phase balance = `diff_phase · (frontGrip − rearGrip) − load_phase · (rearDefl − frontDefl) / 60`
  with entry/apex/exit diff 1.15/1.00/0.85 and load 0.06/0.03/0.08. Threshold ±0.02.
  Identical axles and identical dampers read neutral in every phase (this is a deliberate fix:
  the first version biased every neutral car to understeer).
* Corner ranking groups the 24 micro-sectors per corner, subtracts the optimal-lap reference and
  attaches a hint built from the dominant wheel's grip and damper state.

## 6. Track maps and micro-sectors

`src/lib/domain/trackmap.ts` holds the Le Mans corner map (9 corners over 24 micro-sectors, each
with a dominant wheel) plus a generic map. Micro-sector arrays (24 per lap) are stored inside the
existing `sector_times` JSON (D-11 keeps its column list), together with a speed sample per
micro-sector derived from the 13.6 km lap length. Archive laps seeded in bulk store `s1/s2/s3`
only, to keep the 50k-lap store lean; the live, practice and qualifying sessions carry the full
micro-sector data.

## 6b. D-07 semantics (read carefully)

D-07 annotates the windows with "(laps)": Soft (2,3), Medium (2,4), Hard (2,5), others (2,3). The
classification input is therefore the **tyre age in laps** since the set went on, not the tyre
temperature in degrees: below the low bound the tyre is still "cold", up to the high bound
"optimal", up to high+2 "hot", beyond that "degraded". The first implementation fed degrees into
those windows, which made every tyre read "degraded"; that was wrong and is fixed everywhere
(engine, weather table, analysis table, overlay, voice rule). The grip circle still uses tyre
temperature in degrees, which is a separate model (section 5) and unaffected.

## 7. Weather from stored laps

D-11 has no weather column. The live surface uses telemetry (`trackTempC`, `ambientTempC`,
`wetness`). For stored laps the thermal timeline uses the mean tyre core temperature and the
compound (Wet/Intermediate → wetness), chipped `ESTIMATED`, with a documented −60 °C offset when
it feeds the D-04 factor. The Weather page says so in plain words.

## 8. Live engine invariants

* The degradation fit is recomputed **only** when a new lap lands in the store (`fitCache.atLap`).
  The overlay bench asserts `fits performed during frames = 0`.
* Completed laps are flushed in one batched insert (laps + pit stop + closed stint) at most once
  per lap completion (15 s in the demo) — structurally ≤ 1 write per second.
* The engine resumes from the archive (fast-forwarding the deterministic simulation to the
  archived lap) and ends the session when the race distance is reached, then serves `review` state.
* `LiveCounters` (fits, frames, db flushes) is rendered on the Live surface so the invariant is
  observable rather than asserted in prose.

## 9. UI/UX decisions

* **Registry-driven shell.** `design/panels.json` (21 panels) feeds the panel component, the
  palette, the settings table and the overlay. Panels per screen: Live 7, Strategy 5, Analysis 6,
  Handling 2, Weather 2, Traffic 2, Voice 2, Settings 5 sections + 2 client panels. Deepest route
  is depth 2 (`/analysis/optimal-lap`, `/analysis/anomalies`).
* **Skeletons.** Route-level `app/loading.tsx` plus `Suspense` boundaries with geometry-matched
  placeholders (`ChartSkeleton`, `TableSkeleton`, `StintsSkeleton`) around the async data
  sections. Pulse is opacity-only, 1.4 s, disabled under `prefers-reduced-motion`.
* **Cached data never blanks.** The live context keeps the previous snapshot while refetching;
  the chip flips from `FRESH` to `STALE` after 2 s.
* **Symbol fonts.** `Geist Sans` / `Geist Mono` via the `geist` package: the dashboard stack
  requested `'Geist Sans','Switzer','SF Pro Display','Segoe UI Variable',sans-serif`; the bundled
  package exposes `GeistSans`/`GeistMono` CSS variables, which the token table references through
  `--font-sans` / `--font-mono` fallbacks.
* **Primary button.** Solid charcoal with white text in light, inverted in dark; `scale(0.98)` on
  press; radius 6 px. Hotkeys render as `<kbd>` keys.
* **Theme persistence.** `localStorage` (`larptimes.theme`) applied by an inline head script
  before first paint, so there is no flash of the wrong theme.
* **Voice defaults.** Off. Phrase templates and cooldowns editable and stored locally. The callout
  rules (pit now, fuel critical, cliff, flag, tyre temperature, lap delta) run whenever a frame
  arrives; cooldowns prevent repeats.

## 10. Data and demo choices

* Demo race: Le Mans, 6 hours, 100 laps, pace 214.5 s, 110 L tank, 3.6 L/lap, 10-lap tyres,
  34 s pit loss, mixed weather late in the run, 34 laps already on the board at seed time and one
  new lap every 15 s afterwards.
* Archive: 10 demo sessions + the bulk seeder (250 sessions × 200 laps = 50,000 laps in 9.3 s).
* Soft delete is the only deletion path (`is_deleted`), exposed in the archive table with
  restore; the row is never removed.
* Determinism: one seeded PRNG (`mulberry32`) drives the simulator; the same seed reproduces the
  same lap times and micro-sectors (asserted by a check in the verifier).

## 11. Dependencies (pinned)

| Package | Version | Why |
|---|---|---|
| `next` | 16.4.6 | App Router, server components, route handlers (platform-provided) |
| `react` / `react-dom` | 19.2.6 | UI runtime (platform-provided) |
| `drizzle-orm` | 0.45.2 | Typed SQL access for the D-11 schema (platform-provided) |
| `pg` | 8.20.0 | PostgreSQL driver (platform-provided) |
| `geist` | 1.3.1 | Bundled Geist Sans + Geist Mono, no runtime font fetch |
| `lucide-static` | 0.468.0 | Lucide icon source paths (ISC), generated into the app |
| `tsx` | 4.19.2 | Runs the verifier, benches and seeders without a build step |
| `tailwindcss` | 4.1.17 | Utility layer (platform-provided); the design system itself is token CSS |

No UI kit, no chart library (charts are inline SVG), no ML crate (the fit is hand-rolled IRLS),
no icon font.

## 12. Known limits (also in PERF.md)

1. Zero-allocation telemetry is not provable in Node; growth is bounded and measured.
2. Cold-start p95 is 625 ms on an empty store because the first request seeds; warm p95 is ~13 ms.
3. RSS, CPU sampling, frame-to-pixel and binary size need the egui overlay on Windows.
4. Browser surfaces cannot be transparent or always-on-top; the `/overlay` route renders the same
   tokens on a solid dark stage with click-through semantics enforced in CSS.
5. `shm.ts` offsets are a documented layout to reconcile with the LMU SDK headers at port time;
   the encoder/decoder round-trip is tested so the mapping is safe to change.
