//! Voice assistant: TTS callouts with a priority queue and cooldowns,
//! phrase templates configurable, **OFF by default**.
//!
//! Wave 3, task I. The engine is generic over a tiny [`TtsSink`] trait
//! (`speak(text, priority)` / `is_speaking()`), so the queue, priority and
//! cooldown policy are sink-independent (PORT.md row `voice/`). Two sinks
//! ship here:
//!
//! * [`FakeSink`] — test double capturing `(text, priority)` pairs.
//! * [`SapSink`] — real Windows SAPI/WinRT speech via the `tts` crate.
//!   Construction is **lazy** (first `speak` call) and any failure degrades
//!   to a permanent silent no-op; the engine never panics on TTS problems.
//!
//! Behavior contract:
//! * Higher priority preempts lower priority speech in progress.
//! * Each callout has a cooldown window (per callout name) suppressing
//!   repeats; cooldown `0.0` disables the window.
//! * A disabled engine (`VoiceSettings::enabled == false`, the default)
//!   says nothing at all.
//! * Phrase templates use `{placeholder}` tokens; unknown placeholders are
//!   left verbatim, missing keys fall back to [`default_phrases`].

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// Callouts
// ---------------------------------------------------------------------------

/// One voice callout with its fixed priority rank and default policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Callout {
    /// "Box this lap" — pit window opened.
    PitNow,
    /// Tyre performance past the degradation cliff.
    TyresCliff,
    /// Fuel below the safety margin.
    FuelCritical,
    /// Lap/sector delta report.
    SectorDelta,
    /// Track flag situation change.
    Flag,
    /// Tyre temperature out of the operating window.
    TyreTemp,
}

impl Callout {
    /// Every callout, in declaration order.
    pub const ALL: [Callout; 6] = [
        Callout::PitNow,
        Callout::TyresCliff,
        Callout::FuelCritical,
        Callout::SectorDelta,
        Callout::Flag,
        Callout::TyreTemp,
    ];

    /// Stable config/phrase key (`pit_now`, `flag`, ...).
    pub const fn key(self) -> &'static str {
        match self {
            Callout::PitNow => "pit_now",
            Callout::TyresCliff => "tyres_cliff",
            Callout::FuelCritical => "fuel_critical",
            Callout::SectorDelta => "sector_delta",
            Callout::Flag => "flag",
            Callout::TyreTemp => "tyre_temp",
        }
    }

    /// Priority rank; higher preempts lower. Flag (safety) outranks the
    /// pit call, pure information (delta) is lowest.
    pub const fn rank(self) -> u8 {
        match self {
            Callout::Flag => 6,
            Callout::PitNow => 5,
            Callout::FuelCritical => 4,
            Callout::TyresCliff => 3,
            Callout::TyreTemp => 2,
            Callout::SectorDelta => 1,
        }
    }

    /// Default silence window in seconds (config `voice.cooldowns` shape).
    pub const fn default_cooldown_secs(self) -> f64 {
        match self {
            Callout::PitNow => 30.0,
            Callout::TyresCliff => 60.0,
            Callout::FuelCritical => 45.0,
            Callout::SectorDelta => 15.0,
            Callout::Flag => 20.0,
            Callout::TyreTemp => 60.0,
        }
    }

    /// Lookup by config key; `None` for unknown names.
    pub fn from_key(key: &str) -> Option<Callout> {
        Callout::ALL
            .iter()
            .copied()
            .find(|callout| callout.key() == key)
    }
}

/// Default phrase templates keyed by [`Callout::key`]. `{placeholders}` are
/// substituted at call time; unknown ones stay verbatim.
pub fn default_phrases() -> BTreeMap<String, String> {
    Callout::ALL
        .iter()
        .map(|callout| {
            (
                callout.key().to_string(),
                default_phrase(*callout).to_string(),
            )
        })
        .collect()
}

/// Default per-callout cooldown windows (seconds) keyed by config name.
pub fn default_cooldowns() -> BTreeMap<String, f64> {
    Callout::ALL
        .iter()
        .map(|callout| (callout.key().to_string(), callout.default_cooldown_secs()))
        .collect()
}

/// Built-in template for one callout.
const fn default_phrase(callout: Callout) -> &'static str {
    match callout {
        Callout::PitNow => "Box this lap.",
        Callout::TyresCliff => "Tyres past the cliff, pace is dropping.",
        Callout::FuelCritical => "Fuel critical, {laps} laps remaining.",
        Callout::SectorDelta => "Sector delta {delta} seconds.",
        Callout::Flag => "{flag} flag on track.",
        Callout::TyreTemp => "Tyres overheating, {wheel} at {temp} degrees.",
    }
}

/// Substitutes `{key}` tokens from `params`; unknown placeholders are left
/// verbatim (deterministic and visible in logs).
pub fn format_phrase(template: &str, params: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('}') {
            Some(end) => {
                let key = &after[..end];
                match params.iter().find(|(name, _)| *name == key) {
                    Some((_, value)) => out.push_str(value),
                    None => out.push_str(&format!("{{{key}}}")),
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

// ---------------------------------------------------------------------------
// Sink trait
// ---------------------------------------------------------------------------

/// Speech backend behind the engine. `priority` is the callout rank, so a
/// backend may implement its own interrupt policy too.
pub trait TtsSink {
    /// Speaks `text`; implementations decide how `priority` maps to
    /// interruption. Must not panic on backend failure.
    fn speak(&mut self, text: &str, priority: u8);

    /// `true` while the backend is still producing speech.
    fn is_speaking(&self) -> bool;
}

// ---------------------------------------------------------------------------
// Settings + engine
// ---------------------------------------------------------------------------

/// Engine configuration mirroring `config.toml`'s `[voice]` sections.
#[derive(Clone, Debug)]
pub struct VoiceSettings {
    /// OFF by default (first-run contract): nothing is spoken until the
    /// voice hotkey or config enables it.
    pub enabled: bool,
    /// Phrase templates keyed by callout name; missing keys fall back to
    /// the built-in defaults.
    pub phrases: BTreeMap<String, String>,
    /// Per-callout cooldown windows in seconds; missing keys fall back to
    /// [`Callout::default_cooldown_secs`]. `0.0` disables the window.
    pub cooldowns: BTreeMap<String, f64>,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        VoiceSettings {
            enabled: false,
            phrases: default_phrases(),
            cooldowns: default_cooldowns(),
        }
    }
}

/// Result of a [`VoiceEngine::say`] call (observability + tests).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SayOutcome {
    /// Spoken immediately (sink idle or preempted lower speech).
    Spoken,
    /// Kept in the priority queue until the sink goes idle.
    Queued,
    /// Suppressed by the per-callout cooldown window.
    Suppressed,
    /// Engine is disabled — nothing was spoken or queued.
    Disabled,
}

/// One queued callout waiting for a free sink. Max-heap order is
/// `(rank, seq)`: highest priority first, FIFO within one rank.
#[derive(Clone, Debug, PartialEq, Eq)]
struct QueuedCallout {
    rank: u8,
    seq: u64,
    key: String,
    text: String,
}

impl Ord for QueuedCallout {
    /// Max-heap order: higher rank first; within one rank, OLDER entries
    /// first (lower `seq`), so same-rank callouts dispatch FIFO.
    fn cmp(&self, other: &Self) -> Ordering {
        (other.rank, other.seq).cmp(&(self.rank, self.seq))
    }
}

impl PartialOrd for QueuedCallout {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Priority voice engine over any [`TtsSink`].
///
/// Priority queue: a callout arriving while the sink is busy either
/// preempts (rank higher than the speech in progress) or waits in the
/// heap; [`VoiceEngine::tick`] dispatches the highest-ranked entry once
/// the sink reports idle. Cooldowns are checked at `say` time, measured
/// from the moment a callout was last actually spoken.
pub struct VoiceEngine<S: TtsSink> {
    settings: VoiceSettings,
    sink: S,
    queue: BinaryHeap<QueuedCallout>,
    active_rank: Option<u8>,
    last_spoken: BTreeMap<String, Instant>,
    seq: u64,
}

impl<S: TtsSink> VoiceEngine<S> {
    /// Engine with default (OFF) settings over the given sink.
    pub fn new(sink: S) -> Self {
        Self::with_settings(sink, VoiceSettings::default())
    }

    /// Engine with explicit settings (config-driven).
    pub fn with_settings(sink: S, settings: VoiceSettings) -> Self {
        VoiceEngine {
            settings,
            sink,
            queue: BinaryHeap::new(),
            active_rank: None,
            last_spoken: BTreeMap::new(),
            seq: 0,
        }
    }

    /// `true` when the engine is allowed to speak.
    pub fn enabled(&self) -> bool {
        self.settings.enabled
    }

    /// Enables/disables the engine (voice hotkey). Disabling also clears
    /// the pending queue.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.settings.enabled = enabled;
        if !enabled {
            self.queue.clear();
        }
    }

    /// Read access to the sink (query state).
    pub fn sink(&self) -> &S {
        &self.sink
    }

    /// Mutable access to the sink (simulate completion in tests, tune the
    /// real backend).
    pub fn sink_mut(&mut self) -> &mut S {
        &mut self.sink
    }

    /// Number of callouts waiting in the priority queue.
    pub fn pending(&self) -> usize {
        self.queue.len()
    }

    /// Raises `callout`. Applies, in order: enabled gate, cooldown window,
    /// preemption/idle dispatch. Params feed the `{placeholder}` tokens of
    /// the phrase template.
    pub fn say(&mut self, callout: Callout, params: &[(&str, &str)]) -> SayOutcome {
        if !self.settings.enabled {
            return SayOutcome::Disabled;
        }
        // Reconcile: if the sink finished naturally since the last call
        // (no tick in between), the active speech is over.
        if self.active_rank.is_some() && !self.sink.is_speaking() {
            self.active_rank = None;
        }
        if self.on_cooldown(callout) {
            return SayOutcome::Suppressed;
        }
        let text = self.render(callout, params);
        let rank = callout.rank();
        match self.active_rank {
            // Sink busy: preempt only with a strictly higher rank.
            Some(active_rank) if rank > active_rank => {
                self.sink.speak(&text, rank);
                self.mark_spoken(callout, rank);
                SayOutcome::Spoken
            }
            Some(_) => {
                self.push_queue(rank, callout, text);
                SayOutcome::Queued
            }
            // Sink idle: enqueue, then dispatch the highest-ranked entry.
            None => {
                self.push_queue(rank, callout, text);
                if self.dispatch_head().is_some() {
                    SayOutcome::Spoken
                } else {
                    SayOutcome::Queued
                }
            }
        }
    }

    /// Dispatches queued callouts while the sink is idle. Call after the
    /// sink finishes speech (or on any periodic tick); returns the text
    /// that was spoken, if any.
    pub fn tick(&mut self) -> Option<String> {
        if self.sink.is_speaking() {
            return None;
        }
        self.active_rank = None;
        self.dispatch_head()
    }

    /// Cooldown check against the last time this callout was spoken.
    fn on_cooldown(&self, callout: Callout) -> bool {
        let window = self
            .settings
            .cooldowns
            .get(callout.key())
            .copied()
            .unwrap_or_else(|| callout.default_cooldown_secs());
        if window <= 0.0 {
            return false;
        }
        self.last_spoken
            .get(callout.key())
            .is_some_and(|last| last.elapsed() < secs_or_zero(window))
    }

    /// Renders the phrase template (config override, else the default).
    fn render(&self, callout: Callout, params: &[(&str, &str)]) -> String {
        let template = self
            .settings
            .phrases
            .get(callout.key())
            .map(String::as_str)
            .unwrap_or(default_phrase(callout));
        format_phrase(template, params)
    }

    fn push_queue(&mut self, rank: u8, callout: Callout, text: String) {
        self.seq += 1;
        self.queue.push(QueuedCallout {
            rank,
            seq: self.seq,
            key: callout.key().to_string(),
            text,
        });
    }

    /// Pops the highest-ranked queued callout and speaks it (sink idle
    /// assumed). Returns the spoken text.
    fn dispatch_head(&mut self) -> Option<String> {
        let head = self.queue.pop()?;
        self.sink.speak(&head.text, head.rank);
        self.last_spoken.insert(head.key.clone(), Instant::now());
        self.active_rank = Some(head.rank);
        Some(head.text)
    }

    fn mark_spoken(&mut self, callout: Callout, rank: u8) {
        self.last_spoken
            .insert(callout.key().to_string(), Instant::now());
        self.active_rank = Some(rank);
    }
}

/// f64 seconds -> non-negative [`Duration`] without panicking.
fn secs_or_zero(secs: f64) -> Duration {
    Duration::try_from_secs_f64(secs.clamp(0.0, f64::from(u32::MAX) / 1000.0)).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Sinks
// ---------------------------------------------------------------------------

/// Test double capturing every `(text, priority)` spoken. `speaking` stays
/// `true` after a speak until the test clears it, simulating playback.
#[derive(Debug, Default)]
pub struct FakeSink {
    /// Captured `(text, priority)` pairs in speak order.
    pub spoken: Vec<(String, u8)>,
    /// Simulated playback state.
    pub speaking: bool,
}

impl FakeSink {
    /// Empty, idle sink.
    pub fn new() -> Self {
        FakeSink::default()
    }
}

impl TtsSink for FakeSink {
    fn speak(&mut self, text: &str, priority: u8) {
        self.spoken.push((text.to_string(), priority));
        self.speaking = true;
    }

    fn is_speaking(&self) -> bool {
        self.speaking
    }
}

/// Real sink over the `tts` crate (Windows SAPI/WinRT backend).
///
/// Failure policy (documented, deliberate): the backend is constructed
/// **lazily** on the first [`TtsSink::speak`]; if construction fails (no
/// voices, no SAPI, unsupported platform) `inner` stays `None` and every
/// call is a silent no-op — the engine degrades, never panics, and a later
/// speak retries construction once.
pub struct SapSink {
    inner: Option<tts::Tts>,
}

impl SapSink {
    /// Unstarted sink; construction happens on first speak.
    pub fn new() -> Self {
        SapSink { inner: None }
    }

    /// Builds the platform backend; `None` on any failure (silent no-op).
    fn try_build() -> Option<tts::Tts> {
        #[cfg(windows)]
        {
            tts::Tts::new(tts::Backends::WinRt).ok()
        }
        #[cfg(not(windows))]
        {
            None
        }
    }
}

impl Default for SapSink {
    fn default() -> Self {
        SapSink::new()
    }
}

impl TtsSink for SapSink {
    fn speak(&mut self, text: &str, _priority: u8) {
        if self.inner.is_none() {
            self.inner = SapSink::try_build();
        }
        if let Some(tts_engine) = self.inner.as_mut() {
            // Interrupt lower speech by default; errors degrade silently.
            let _ = tts_engine.speak(text.to_string(), true);
        }
    }

    fn is_speaking(&self) -> bool {
        match self.inner.as_ref() {
            Some(tts_engine) => tts_engine.is_speaking().unwrap_or(false),
            None => false,
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled_engine() -> VoiceEngine<FakeSink> {
        let settings = VoiceSettings {
            enabled: true,
            ..VoiceSettings::default()
        };
        VoiceEngine::with_settings(FakeSink::new(), settings)
    }

    /// Priority preemption: a higher-rank callout interrupts lower speech
    /// in progress, and the queued lower callout resumes afterwards.
    #[test]
    fn higher_priority_preempts_lower() {
        let mut engine = enabled_engine();

        // PitNow speaks immediately (sink idle).
        assert_eq!(engine.say(Callout::PitNow, &[]), SayOutcome::Spoken);
        assert!(engine.sink().is_speaking());

        // Lower rank while busy -> queued, not spoken.
        assert_eq!(
            engine.say(Callout::SectorDelta, &[("delta", "0.4")]),
            SayOutcome::Queued
        );
        assert_eq!(engine.pending(), 1);
        assert_eq!(engine.sink().spoken.len(), 1);

        // Flag outranks the pit call -> preempts immediately.
        assert_eq!(
            engine.say(Callout::Flag, &[("flag", "Yellow")]),
            SayOutcome::Spoken
        );
        let spoken = &engine.sink().spoken;
        assert_eq!(spoken.len(), 2, "flag must preempt, not queue: {spoken:?}");
        assert_eq!(spoken[1], ("Yellow flag on track.".to_string(), 6));

        // Sink goes idle -> tick dispatches the queued delta callout.
        engine.sink_mut().speaking = false;
        engine.tick();
        let spoken = &engine.sink().spoken;
        assert_eq!(spoken.len(), 3);
        assert_eq!(spoken[2], ("Sector delta 0.4 seconds.".to_string(), 1));
    }

    /// Cooldown suppression: the same callout inside its window is
    /// dropped; an override window of 0 disables suppression.
    #[test]
    fn cooldown_suppresses_repeats() {
        let mut engine = enabled_engine();

        assert_eq!(
            engine.say(Callout::SectorDelta, &[("delta", "0.2")]),
            SayOutcome::Spoken
        );
        // Within the default 15 s window -> suppressed (sink busy or idle).
        engine.sink_mut().speaking = false;
        assert_eq!(
            engine.say(Callout::SectorDelta, &[("delta", "0.3")]),
            SayOutcome::Suppressed
        );
        assert_eq!(engine.sink().spoken.len(), 1);

        // A configured window of 0.0 disables the cooldown entirely.
        engine
            .settings
            .cooldowns
            .insert(Callout::SectorDelta.key().to_string(), 0.0);
        assert_eq!(
            engine.say(Callout::SectorDelta, &[("delta", "0.3")]),
            SayOutcome::Spoken
        );
        assert_eq!(engine.sink().spoken.len(), 2);
    }

    /// The engine is OFF by default: `say` is a no-op and the sink never
    /// receives anything.
    #[test]
    fn disabled_engine_says_nothing() {
        let mut engine = VoiceEngine::new(FakeSink::new());
        assert!(!engine.enabled(), "voice must default to OFF");

        for callout in Callout::ALL {
            assert_eq!(engine.say(callout, &[]), SayOutcome::Disabled);
        }
        assert!(engine.sink().spoken.is_empty());
        assert_eq!(engine.pending(), 0);
        assert_eq!(engine.tick(), None);
    }

    /// Phrase templates format `{placeholders}` from params; unknown
    /// placeholders stay verbatim, and a config template overrides the
    /// built-in default.
    #[test]
    fn phrase_templates_format_from_config() {
        let mut settings = VoiceSettings {
            enabled: true,
            ..VoiceSettings::default()
        };
        settings.phrases.insert(
            Callout::FuelCritical.key().to_string(),
            "Fuel {laps} left, box soon.".to_string(),
        );
        let mut engine = VoiceEngine::with_settings(FakeSink::new(), settings);

        engine.say(Callout::FuelCritical, &[("laps", "2")]);
        assert_eq!(engine.sink().spoken[0].0, "Fuel 2 left, box soon.");

        // Unknown placeholder keeps its braces; missing keys use defaults.
        engine.say(Callout::PitNow, &[("laps", "9")]);
        assert_eq!(engine.sink().spoken[1].0, "Box this lap.");
        engine.say(Callout::TyreTemp, &[]);
        // Lower rank while busy -> queued; flush the queue, then assert.
        engine.sink_mut().speaking = false;
        engine.tick();
        assert_eq!(
            engine.sink().spoken[2].0,
            "Tyres overheating, {wheel} at {temp} degrees."
        );
    }

    /// Queue ordering: same-rank callouts dispatch FIFO; a lower rank
    /// arriving while busy never preempts.
    #[test]
    fn queue_is_fifo_within_rank() {
        let mut engine = enabled_engine();
        engine.say(Callout::TyreTemp, &[]); // rank 2 active, sink busy
        engine
            .settings
            .cooldowns
            .insert(Callout::SectorDelta.key().to_string(), 0.0);
        // Lower rank while busy -> queued in order, no preemption.
        assert_eq!(
            engine.say(Callout::SectorDelta, &[("delta", "x")]),
            SayOutcome::Queued
        );
        assert_eq!(
            engine.say(Callout::SectorDelta, &[("delta", "y")]),
            SayOutcome::Queued
        );
        assert_eq!(engine.sink().spoken.len(), 1);

        engine.sink_mut().speaking = false;
        engine.tick();
        assert_eq!(engine.sink().spoken[1].0, "Sector delta x seconds.");

        engine.sink_mut().speaking = false;
        engine.tick();
        assert_eq!(engine.sink().spoken[2].0, "Sector delta y seconds.");
    }

    /// `set_enabled(false)` clears pending work; re-enabling starts clean.
    #[test]
    fn disable_clears_queue() {
        let mut engine = enabled_engine();
        engine.say(Callout::PitNow, &[]);
        engine.say(Callout::SectorDelta, &[("delta", "1")]);
        engine.set_enabled(false);
        assert_eq!(engine.pending(), 0);
        assert_eq!(engine.say(Callout::Flag, &[]), SayOutcome::Disabled);
        engine.set_enabled(true);
        engine.sink_mut().speaking = false;
        assert_eq!(engine.tick(), None);
        assert_eq!(engine.sink().spoken.len(), 1);
    }

    /// Callout keys round-trip through the config name space.
    #[test]
    fn callout_keys_round_trip() {
        for callout in Callout::ALL {
            assert_eq!(Callout::from_key(callout.key()), Some(callout));
        }
        assert_eq!(Callout::from_key("nope"), None);
    }

    /// `format_phrase` is usable standalone and braces without a closing
    /// partner stay literal.
    #[test]
    fn format_phrase_edges() {
        assert_eq!(format_phrase("a {x} b", &[("x", "1")]), "a 1 b");
        assert_eq!(format_phrase("a {x} b", &[]), "a {x} b");
        assert_eq!(format_phrase("open {brace", &[]), "open {brace");
        assert_eq!(format_phrase("no params", &[]), "no params");
    }

    /// An unstarted [`SapSink`] is idle and silent (no backend built).
    #[test]
    fn sap_sink_starts_silent() {
        let sink = SapSink::new();
        assert!(!sink.is_speaking());
    }
}
