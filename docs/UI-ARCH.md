<!-- docs/UI-ARCH.md — LMU LarpTimes "Pit Strategist", COMPLETE EDITION. -->
# UI Architecture — LMU LarpTimes (Pit Strategist)

This document is written **before** any panel code. The shell, the command palette, the settings
pages and the overlay are all **derived** from `design/panels.json`; no panel list is hand-coded
anywhere in the application.

## 1. Principles

1. **Three fixed layers.** Command bar (global state) → Section rail (primary areas) → Content
   stage (panels). The rail never scrolls away; the command bar is the only place that carries
   global truth.
2. **Trust is visible.** Every value carries a data-quality chip
   (`FRESH` · `STALE` · `ESTIMATED` · `INVALID` · `NO DATA`). A number without a chip is a bug.
3. **Scale law.** ≤ 7 primary panels per screen, ≤ 2 nesting levels. Overflow becomes a
   drill-down page reachable from the parent panel header and from the command palette.
4. **Progressive disclosure.** 3–5 key values by default; the rest is one click deeper.
5. **One visual language.** Tokens come from `design/tokens.json`; icons are Lucide only, stroke
   1.5, never an emoji; data values are always mono.
6. **The app grows without growing chrome.** New capability = new registry entry + palette
   command.

## 2. App state machine

| State | Meaning | Chips shown | Entry | Exit |
|---|---|---|---|---|
| `disconnected` | No telemetry source. Store-only surfaces are fully readable. | source `disconnected`, values `NO DATA` or `STALE` | boot, source lost > 5 s | source connects |
| `live` | Telemetry frames arriving < 2 s old. | source `live`, values `FRESH` | source connects | game closed / replay opened |
| `replay` | Deterministic synthetic or recorded stream replayed at a fixed rate. | source `replay`, values `ESTIMATED` where modelled | user picks a session to replay | replay end |
| `review` | No live frames; all surfaces read from the archive. | source `disconnected`, values `STALE`/`ESTIMATED` | after replay end, or manual | new live source |

Value-state flow: `source frame` → `normalise` → `FRESH` → (age > 2 s) → `STALE` → (model output) →
`ESTIMATED` → (flagged lap / missing sensor) → `INVALID` → (never observed) → `NO DATA`.
Model chips are separate: fit `cold` → `fitting` → `fresh` → `stale`; strategy `computing` →
`ready` → `invalid`.

## 3. Section map (dashboard)

| # | Section | Route | Primary panels (≤ 7) | Data deps |
|---|---|---|---|---|
| 1 | Live / Overview | `/` | fuel, delta, gap, cliff, pit-window, compound, weather | telemetry, cached models |
| 2 | Strategy | `/strategy` | pit-window, race, fuel, cliff, driver-model card | model.strategy, model.fuel |
| 3 | Analysis | `/analysis` | degradation-fit, anomaly-scan, practice, qualy, sectors, compound | store.laps, models |
| 4 | Handling | `/handling` | grip-circle, corner-time-loss, compound | telemetry + store.laps |
| 5 | Weather | `/weather` | weather, compound, cliff | telemetry.weather, model.weather |
| 6 | Traffic | `/traffic` | gap, traffic-timeline, race | telemetry.traffic, model.traffic |
| 7 | Voice | `/voice` | voice, flag, delta | voice.queue |
| 8 | Settings | `/settings` | registry table, hotkeys, profiles, contract self-test, theme | registry, local prefs |
| — | Archive (drill-down of Settings/Data) | `/archive` | archive-table | store.laps |
| — | Sessions (drill-down of race) | `/sessions` | race-timeline, race, flag | store.sessions/stints/pitStops |
| — | Compare (drill-down of delta/sectors) | `/compare` | delta, sectors, grip-circle | store.laps |

The rail shows the eight primary areas above; `Archive`, `Sessions` and `Compare` are drill-downs
(level 2), reachable from the owning panel and from the palette. Nesting depth is therefore ≤ 2
everywhere.

### Drill-down map

```
/ (Live)
├── /strategy                          (pit-window, race)
├── /analysis
│   ├── /analysis/optimal-lap           (micro-sectors, optimal lap composition)
│   └── /analysis/anomalies             (MAD anomaly scan)
├── /handling
├── /weather
├── /traffic
├── /voice
├── /settings
│   └── /archive                        (50k-lap capable archive table)
├── /sessions                           (race director timeline)
├── /compare                            (lap + speed-trace comparison)
└── /overlay                            (compact surfacing of the same registry; dashboard-as-overlay)
```

### Scale-law check

Every screen renders at most 7 registered panels (see the table above). The two deepest routes
are `/analysis/optimal-lap` and `/analysis/anomalies` (depth 2). No screen nests a panel inside a
panel beyond one level of disclosure.

## 4. Panel registry

`design/panels.json` is the registry. Table as generated (id · name · icon · category · default
size · state schema · data deps):

| id | name | Lucide icon | category | size | surfaces | state schema | data deps |
|---|---|---|---|---|---|---|---|
| `fuel` | Fuel | fuel | Strategy | md | overlay, dashboard | fuelL, fuelLapsRemaining, consumptionLPerLap, capacityL | telemetry.fuel, model.fuel |
| `cliff` | Cliff / Wear | trending-down | Tyres | md | overlay, dashboard | avgWear, adjustedRate, remainingLaps, cliffLap | telemetry.wear, telemetry.trackTemp, model.degradation |
| `delta` | Delta | timer | Pace | sm | overlay, dashboard | deltaToBestS, sectorIndex, currentLapTimeS | telemetry.lap, reference.bestLap |
| `gap` | Gap | git-compare | Pace | sm | overlay, dashboard | position, gapAheadS, gapBehindS | traffic.cars |
| `flag` | Flag | flag | Session | sm | overlay, dashboard | flagState, sessionType, sessionState | session.flag |
| `compound` | Compound | disc-3 | Tyres | sm | overlay, dashboard | compound, tyreAge, tempStatus, tempWindow | telemetry.compound, telemetry.temp |
| `pit-window` | Pit Window | wrench | Strategy | md | overlay, dashboard | nextPitLap, windowOpenLap, windowCloseLap, pitLossS | model.strategy, model.tyre, model.fuel |
| `practice` | Practice | square-activity | Session | md | overlay, dashboard | bestLapS, medianGreenS, longRunPaceS, lapsLogged | store.laps, model.racepace |
| `qualy` | Qualifying | trophy | Session | md | overlay, dashboard | poleS, bestLapS, gapToPoleS, theoreticalBestS | store.laps, model.sectors |
| `race` | Race / Stint Timeline | layers | Strategy | lg | overlay, dashboard | stints, pitStops, lapsRemaining, projectedFinishS | store.stints, store.pitStops, model.strategy |
| `sectors` | Micro-Sectors | scan-line | Pace | md | overlay, dashboard | microSectors, optimalLapS, timeLostS | store.laps, trackmap.microSectors |
| `weather` | Weather | cloud-sun | Conditions | md | overlay, dashboard | trackTempC, ambientTempC, wetness, forecast | telemetry.weather, model.weather |
| `voice` | Audio / Voice | volume-2 | Audio | sm | overlay, dashboard | enabled, queueDepth, lastCallout, cooldowns | voice.queue |
| `grip-circle` | Grip Circle | circle-gauge | Handling | lg | overlay, dashboard | cornerGrip, phases, balance | telemetry.wear/temp/damper, model.handling |
| `corner-time-loss` | Corner Time Loss | corner-down-right | Handling | md | overlay, dashboard | ranking, hints, referenceLap | store.laps, trackmap.corners, model.handling |
| `degradation-fit` | Degradation Fit | chart-line | Analysis | lg | dashboard | model, fitTier, iterations, residuals | store.laps, model.degradation |
| `anomaly-scan` | Anomaly Scan | triangle-alert | Analysis | md | dashboard | flaggedLaps, mad, threshold | store.laps, model.anomaly |
| `traffic-timeline` | Traffic Timeline | car | Traffic | lg | dashboard | cars, lostPerStintS, inTrafficNow | telemetry.traffic, store.stints, model.traffic |
| `race-timeline` | Race Director Timeline | history | Session | lg | dashboard | events, pitStops, stints | store.sessions, store.stints, store.pitStops |
| `archive-table` | Archive Table | table-2 | Data | lg | dashboard | rows, total, page, filters | store.laps |

Adding a panel means adding one row to `design/panels.json`. The settings page, the command
palette and both surfaces iterate the registry; no shell file changes.

## 5. Command bar

Left: breadcrumb (`Section › Drill-down`). Centre: command palette trigger (`Ctrl+K`).
Right: telemetry source dot + label, session type + track, game-running dot, voice dot, theme
toggle. In the overlay the same chips compress to dot + 16 px Lucide glyph, no text.

## 6. Command palette

Indexes: routes (from the section map), panels (from the registry: "show/hide panel X", "open
panel X"), actions ("replay session", "toggle theme", "toggle click-through", "toggle voice",
"toggle TTS alarm test", "reseed demo data"), and settings rows (from the registry-derived
settings page). Fuzzy subsequence match, arrow keys + Enter, `Esc` to close.

## 7. Overlay surface

Same tokens (compact variant), translucent panels, high-contrast text, click-through default on
(`set_cursor_hittest(false)` equivalent: the `/overlay` surface ignores pointer events except on
its drag handles and the click-through toggle), draggable and hideable panels, layout profiles
stored as TOML-shaped JSON (documented in `docs/PORT.md` for the egui port), all state as
dot + glyph. Motion is opacity-only. Voice callouts are the only audio.

## 8. Skeleton & cache policy

Every data surface paints a skeleton on first render with geometry identical to the real layout
(no layout shift); the pulse is opacity-only, 1.4 s loop, disabled under reduced motion. Cached
data renders instantly and carries a `stale` chip while refetching; a spinner over blank content
is never shown.

## 9. Icon audit rule

Lucide only (ISC/MIT, `lucide-static@0.468.0`), stroke 1.5, sizes 14 (dense/callouts), 16
(standard), 20 (section headers). No emoji, no non-Lucide glyphs, anywhere. The icon set is
generated into `src/design/icons.generated.ts` by `scripts/gen-icons.mjs`.
