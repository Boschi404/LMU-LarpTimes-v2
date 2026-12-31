# docs/PORT.md — map from this build to the Rust desktop target

This build runs as Node + Next.js + PostgreSQL. Everything the desktop port needs is isolated so
the port is mechanical. Nothing in this document is implied to exist already.

## Module map

| Desktop (contract) | This build | Port note |
|---|---|---|
| `domain/types.rs` (D constants) | `src/lib/domain/types.ts` | the `D` object is the literal contract; copy values 1:1 |
| `domain/degradation.rs` | `src/lib/domain/degradation.ts` | centred design + slope prior + plausibility window; keep all three |
| `domain/fuel.rs`, `tyre.rs` | `src/lib/domain/fuel.ts`, `tyre.ts` | pure functions, no IO |
| `domain/strategist.rs` | `src/lib/domain/strategist.ts` | typed-array DP tables → `Vec<f64>` + `Vec<u8>` |
| `domain/sectors.rs` + micro-sectors | `src/lib/domain/sectors.ts`, `trackmap.ts` | micro-sector count per track, corner grouping |
| `domain/anomaly.rs` (MAD) | `src/lib/domain/anomaly.ts` | median absolute deviation, 0.6745 factor |
| `domain/handling.rs` (grip circle) | `src/lib/domain/handling.ts` | constants at the top of the module |
| `domain/traffic.rs` | `src/lib/domain/traffic.ts` | residual-based loss attribution |
| `domain/summary.rs` (practice/qualy/race pace) | `src/lib/domain/summary.ts` | includes the thermal timeline |
| `telemetry/frame.rs` (D-10) | `src/lib/telemetry/types.ts` | same logical fields |
| `telemetry/synthetic.rs` | `src/lib/telemetry/synthetic.ts` | seeded PRNG, deterministic; gives the Rust unit tests golden data |
| `telemetry/shm.rs` | `src/lib/telemetry/shm.ts` | **offset table = single reconciliation point** with the LMU SDK headers; round-trip test already written |
| `store/` (rusqlite, WAL) | `src/lib/store/queries.ts`, `src/db/schema.ts` | DDL for the SQLite port: `PRAGMA journal_mode=WAL`, same four tables, `is_deleted INTEGER DEFAULT 0`, indexes `(session_id, lap_number)`, `(lap_time_s)`, `(is_deleted)`, `(compound)` |
| batched writes | `src/lib/live/engine.ts` (`advance`) | one transaction per completed lap: lap + pit_stop + closed stint |
| `live/engine.rs` | `src/lib/live/engine.ts` | fit cache keyed on the persisted lap counter; counters exposed |
| `server/analytics.rs` | `src/lib/server/analytics.ts` | assembles the analytics payload for a session |
| overlay panels (`egui`) | `src/components/overlay/OverlaySurface.tsx` + `design/panels.json` | panel bodies are 3–4 values each; registry drives show/hide/placement |
| dashboard templates (`axum`) | `src/app/**` server components | server-rendered HTML; charts are inline SVG built from the same numbers |
| `voice/` (SAPI / `tts`) | `src/components/voice/VoiceProvider.tsx` | queue, priority, cooldowns and phrase templates are sink-independent |
| `config.toml` | client prefs in `localStorage` | keys and shapes are in `src/components/prefs.ts`; the overlay profile block is already printed as TOML in Settings |
| tokens → `Color32` | `design/tokens.json`, `src/design/tokens.generated.ts` | one table, both emitters; the Rust side generates `Color32` consts from the same JSON |
| icons → egui paths | `design/icons.generated.ts` + `public/icons/sprite.svg` | Lucide inner SVG markup; the egui side converts to `egui::epaint::PathShape` at 14/16/20 px, stroke 1.5 |
| hotkeys | `src/design/sections.ts` (`HOTKEYS`) | `global-hotkey` registrations are one table |

## Overlay layout profiles (TOML shape)

```toml
[overlay]
profile = "Race"
click_through = true
scale = 1.0

[overlay.panels]
fuel = { x = 24, y = 24 }
cliff = { x = 24, y = 170 }
delta = { x = 24, y = 330 }
# ... one entry per panel id from design/panels.json
```

The Settings page renders the live profile in exactly this shape.

## Port-time task list

1. `cargo` workspace with one binary `lmu-larptimes`, subcommands `server`, `overlay`, `all`.
2. Port `src/lib/domain/**` first; run the T-vectors and D-rule checks as `cargo test` — they are
   the gate and must pass unmodified.
3. Move the shared-memory offsets in `shm.ts` onto the LMU SDK `TelemInfoV01` / `ScoringInfoV01`
   fields; keep the round-trip test.
4. Swap the store onto `rusqlite` (bundled), WAL on, same DDL; keep the one-transaction-per-lap
   flush.
5. Rebuild the surfaces from `design/panels.json` and `design/tokens.json`; bundle Geist (or
   IBM Plex Sans) + JetBrains Mono through `FontDefinitions`.
6. Wire `global-hotkey` from the `HOTKEYS` table, including `Ctrl+Shift+D` for the
   dashboard-as-overlay window.
7. Wire the voice sink to SAPI/`tts` behind the same `VoiceSink` interface.
8. Run the benches: counting `#[global_allocator]` for the zero-allocation gate, RSS sampling,
   frame-to-pixel markers, cold-start to first painted panel, and the 50k-lap archive bench
   (`scripts/seed-archive.ts` shows how the store is filled).

## Harness equivalents

| Bench | This build | Port |
|---|---|---|
| telemetry loop | `benches/run.ts telemetry 9` | same loop on the frame producer, plus the counting allocator |
| overlay frame | `benches/run.ts overlay 9` | same pipeline plus `egui` paint timing on the iGPU |
| cold start | `benches/run.ts cold-start 9` | process start → first painted panel |
| dashboard TTFB | `benches/run.ts dashboard 9` | `axum` handler timing against the seeded SQLite file |
