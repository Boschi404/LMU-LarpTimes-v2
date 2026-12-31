# LMU LarpTimes — Pit Strategist (v2, Rust)

Pit-strategy and handling-analysis companion for **Le Mans Ultimate**.
Live telemetry → strategy, tyre degradation with cliff model, grip circle with
damper analysis, corner time-loss, traffic awareness — on two surfaces: an
in-game overlay and a local browser dashboard. **One compact exe, zero install.**

## Download

Get the latest Windows build from
[Releases](https://github.com/Boschi404/LMU-LarpTimes-v2/releases/latest) or from the
[landing page](https://boschi404.github.io/LMU-LarpTimes-v2/).

- Windows 10/11 x64, no installer, no runtime downloads
- Data lives in `%LOCALAPPDATA%\lmu-larptimes`
- Run the exe with no arguments → server + overlay + dashboard auto-open

## Status

Rust port of the Arena-built product (see `docs/PORT.md`); Wave 1 (pure domain
core) in progress. Contract and rules: `docs/PORT.md`, `docs/UI-ARCH.md`,
`docs/DECISIONS-ARENA.md` — design tokens in `design/`.

## Build from source

```sh
cargo build --release   # target/release/lmu-larptimes.exe
cargo test              # contract gate: D-rules + T-vectors
```
