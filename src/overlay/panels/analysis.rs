// src/overlay/panels/analysis.rs
//! Analysis panels: degradation fit (model params + tier + residuals) and
//! the MAD anomaly scan (flagged laps).

use eframe::egui;
use eframe::egui::{Color32, Ui};

use super::{fmt_lap_time, header, value_row, Chip, PanelCtx};
use crate::overlay::snapshot::{residual_rms, Snapshot};
use crate::overlay::tokens::Theme;

/// Degradation-fit panel state.
#[derive(Debug, Clone, PartialEq)]
pub struct FitPanelState {
    /// Base lap time at zero fuel, fresh tyres.
    pub base_time_s: f64,
    /// Fuel effect (s per litre).
    pub alpha: f64,
    /// Tyre-age effect (s per lap).
    pub beta_1: f64,
    /// Cliff effect (s per lap beyond the cliff).
    pub beta_2: f64,
    /// Cliff lap (999 = none within any stint).
    pub cliff_lap: f64,
    /// D-02 tier of the fit.
    pub tier: crate::domain::types::FitTier,
    /// Fit freshness.
    pub fit_state: crate::domain::types::FitState,
    /// Clean laps that fed the fit.
    pub clean_laps: usize,
    /// Residual RMS of the recorded laps against the model.
    pub residual_rms_s: f64,
}

/// Computes the fit state from the cached snapshot.
pub fn fit_state_model(snap: &Snapshot) -> FitPanelState {
    FitPanelState {
        base_time_s: snap.model.base_time,
        alpha: snap.model.alpha,
        beta_1: snap.model.beta_1,
        beta_2: snap.model.beta_2,
        cliff_lap: snap.model.cliff_lap,
        tier: snap.tier,
        fit_state: snap.fit_state,
        clean_laps: snap.laps.iter().filter(|lap| lap.valid).count(),
        residual_rms_s: residual_rms(&snap.residuals),
    }
}

/// Fit freshness chip: fresh green, fitting blue, stale yellow, cold muted.
fn fit_chip(fit_state: crate::domain::types::FitState, theme: &Theme) -> (Chip, Color32) {
    match fit_state {
        crate::domain::types::FitState::Fresh => (Chip::Estimated, theme.accent_green_fg),
        crate::domain::types::FitState::Fitting => (Chip::Estimated, theme.accent_blue_fg),
        crate::domain::types::FitState::Stale => (Chip::Stale, theme.accent_yellow_fg),
        crate::domain::types::FitState::Cold => (Chip::NoData, theme.muted),
    }
}

/// The degradation-fit panel: model params + fit state + residuals.
pub fn show_degradation_fit(ui: &mut Ui, ctx: &PanelCtx) {
    let state = fit_state_model(ctx.snap);
    let theme = ctx.theme;
    let (chip, fit_color) = fit_chip(state.fit_state, theme);
    header(
        ui,
        theme,
        ctx.registry
            .get("degradation-fit")
            .expect("degradation-fit is a registry panel"),
        chip,
    );
    value_row(
        ui,
        theme,
        "base",
        &fmt_lap_time(state.base_time_s),
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "alpha",
        &format!("{:.3} s/L", state.alpha),
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "beta1",
        &format!("{:.3} s/lap", state.beta_1),
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "cliff",
        &if state.cliff_lap >= 999.0 {
            format!("none (b2 {:.2})", state.beta_2)
        } else {
            format!("lap {} ({:.2} s/lap)", state.cliff_lap, state.beta_2)
        },
        chip,
        fit_color,
    );
    value_row(
        ui,
        theme,
        "tier",
        &format!("{} ({} laps)", state.tier.as_str(), state.clean_laps),
        chip,
        fit_color,
    );
    value_row(
        ui,
        theme,
        "residual RMS",
        &format!("{:.2} s", state.residual_rms_s),
        Chip::Estimated,
        theme.text,
    );
}

/// Anomaly-scan panel state (MAD scan + residual outliers).
#[derive(Debug, Clone, PartialEq)]
pub struct AnomalyPanelState {
    /// Flagged laps (lap number, z-score, detail).
    pub flagged: Vec<(u32, f64, String)>,
    /// Median lap time of the usable laps.
    pub median_s: f64,
    /// Robust scale used for the z-scores.
    pub scale_s: f64,
    /// Threshold the scan ran with.
    pub threshold: f64,
    /// Laps evaluated.
    pub evaluated: usize,
    /// Residual (model) outlier flags.
    pub residual_flags: usize,
}

/// Computes the anomaly state from the cached snapshot.
pub fn anomaly_state(snap: &Snapshot) -> AnomalyPanelState {
    AnomalyPanelState {
        flagged: snap
            .anomalies
            .flags
            .iter()
            .take(5)
            .map(|flag| (flag.lap_number, flag.z, flag.detail.clone()))
            .collect(),
        median_s: snap.anomalies.median,
        scale_s: snap.anomalies.scale,
        threshold: snap.anomalies.threshold,
        evaluated: snap.anomalies.evaluated,
        residual_flags: snap.anomaly_flags.len(),
    }
}

/// The anomaly-scan panel: flagged laps + MAD stats.
pub fn show_anomaly_scan(ui: &mut Ui, ctx: &PanelCtx) {
    let state = anomaly_state(ctx.snap);
    let theme = ctx.theme;
    let chip = if state.evaluated > 0 {
        Chip::Estimated
    } else {
        Chip::NoData
    };
    header(
        ui,
        theme,
        ctx.registry
            .get("anomaly-scan")
            .expect("anomaly-scan is a registry panel"),
        chip,
    );
    value_row(
        ui,
        theme,
        "flagged",
        &format!("{} laps", state.flagged.len()),
        chip,
        if state.flagged.is_empty() {
            theme.accent_green_fg
        } else {
            theme.accent_red_fg
        },
    );
    value_row(
        ui,
        theme,
        "median",
        &fmt_lap_time(state.median_s),
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "MAD",
        &format!("{:.2} s", state.scale_s),
        Chip::Estimated,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "threshold",
        &format!("{:.1} z", state.threshold),
        chip,
        theme.text,
    );
    value_row(
        ui,
        theme,
        "model outliers",
        &format!("{}", state.residual_flags),
        Chip::Estimated,
        theme.text,
    );
    for (lap, z, _detail) in &state.flagged {
        ui.label(
            egui::RichText::new(format!("lap {lap}: {z:+.1} z"))
                .size(9.5)
                .monospace()
                .color(theme.accent_yellow_fg),
        );
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::test_support::synthetic_snapshot;

    /// The fit surface over the synthetic replay: full tier, plausible
    /// coefficients, small residuals.
    #[test]
    fn fit_surface_over_synthetic_replay() {
        let snap = synthetic_snapshot(20);
        let state = fit_state_model(&snap);
        assert_eq!(state.tier, crate::domain::types::FitTier::Cliff);
        assert_eq!(state.fit_state, crate::domain::types::FitState::Fresh);
        assert!(state.clean_laps >= 10, "the demo race feeds the full tier");
        assert!(state.base_time_s > 200.0, "Sarthe base pace");
        assert!(state.alpha > 0.0 && state.alpha < 0.5);
        assert!(
            state.residual_rms_s < 5.0,
            "a real model fits, got {}",
            state.residual_rms_s
        );
    }

    /// The anomaly surface over the synthetic replay: evaluated laps, a
    /// threshold, and bounded flags.
    #[test]
    fn anomaly_surface_over_synthetic_replay() {
        let snap = synthetic_snapshot(20);
        let state = anomaly_state(&snap);
        assert!(state.evaluated >= 10);
        assert!((state.threshold - crate::domain::types::MAD_THRESHOLD).abs() < 1e-9);
        assert!(state.median_s > 200.0);
        // One planned pit lap may flag; the flag list is bounded by the view.
        assert!(state.flagged.len() <= 5);
    }

    /// Empty snapshots keep the analysis panels computable (cold fit).
    #[test]
    fn analysis_states_handle_empty_snapshots() {
        let snap = Snapshot::default();
        let fit = fit_state_model(&snap);
        assert_eq!(fit.tier, crate::domain::types::FitTier::Default);
        assert_eq!(fit.fit_state, crate::domain::types::FitState::Cold);
        assert_eq!(fit.residual_rms_s, 0.0);
        let anomalies = anomaly_state(&snap);
        assert_eq!(anomalies.evaluated, 0);
        assert!(anomalies.flagged.is_empty());
    }
}
