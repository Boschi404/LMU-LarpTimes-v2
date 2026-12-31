// src/domain/degradation.rs
//! D-01 / D-02: deterministic Huber-IRLS degradation fit with a cliff term.
//!
//! Pure and order-independent (contract R-09): the same laps always produce
//! the same coefficients. No ML crates: the iteratively reweighted least
//! squares loop is hand-rolled on a small dense normal-equation solve.
//!
//! Numerical rationale (DECISIONS.md section 2):
//! - Mean-centred design. Within a stint, fuel burn and tyre age are nearly
//!   collinear; centring keeps the normal equations well conditioned and lets
//!   the tiny ridge and the priors act on the slopes instead of the intercept.
//! - Weak Gaussian priors on the slopes, centred on the D-02 defaults
//!   (alpha 0.04 +/- 0.05, beta1 0.05 +/- 0.10, beta2 0.30 +/- 0.60). A
//!   full-tank-per-stint race cannot separate alpha from beta1 on its own;
//!   the prior keeps the fit identifiable and physical without overruling
//!   strong evidence.
//! - Plausibility window: a cliff candidate whose implied base lap time falls
//!   outside [0.6x, 1.5x] the median lap time is rejected as degenerate.
//! - Deterministic cliff grid: integer laps from the minimum observed tyre
//!   age to the maximum, requiring at least two laps of evidence beyond the
//!   candidate cliff, and a strict Huber-loss improvement to switch candidates.
//!
//! Tier selection (D-02): fewer than 5 clean laps -> default model with
//! base = mean(T) - alpha*mean(F) - beta1*mean(A); 5..9 laps -> linear fit
//! without a cliff term; 10 or more laps -> full cliff fit.

use crate::domain::types::{
    DegradationModelFit, LapInput, DEFAULT_ALPHA, DEFAULT_BETA1, DEFAULT_BETA2, DEFAULT_CLIFF,
    HUBER_DELTA, IRLS_MAX_ITER, IRLS_TOL, MIN_LAP_TIME,
};

/// D-02: below this many clean laps the fit returns the default model.
const TIER_MIN_DEFAULT: usize = 5;
/// D-02: from this many clean laps the fit searches for a cliff.
const TIER_MIN_FULL: usize = 10;
/// Base lap time (s) used when there is no usable data at all (v1 default model).
const FALLBACK_BASE_S: f64 = 95.0;
/// Tiny ridge added to the normal-equation diagonal to keep the solve invertible.
const RIDGE_EPS: f64 = 1e-9;
/// Pivot magnitude below which the design is treated as singular.
const SINGULAR_EPS: f64 = 1e-12;
/// Minimum Huber-loss improvement required to switch cliff candidates.
const LOSS_EPS: f64 = 1e-12;
/// Weak prior standard deviation for alpha (s per litre).
const PRIOR_SD_ALPHA: f64 = 0.05;
/// Weak prior standard deviation for beta1 (s per lap of tyre age).
const PRIOR_SD_BETA1: f64 = 0.10;
/// Weak prior standard deviation for beta2 (s per lap beyond the cliff).
const PRIOR_SD_BETA2: f64 = 0.60;
/// Weak prior centre for beta2. The D-02 default beta2 is 0 (no cliff term in
/// the default model); the prior is centred on the observed cliff signal scale.
const PRIOR_MU_BETA2: f64 = 0.30;
/// Fitted alpha is clamped to [0, ALPHA_CLAMP_MAX] s/L after the solve.
const ALPHA_CLAMP_MAX: f64 = 0.5;
/// Fitted beta1 is clamped to [0, BETA1_CLAMP_MAX] s/lap after the solve.
const BETA1_CLAMP_MAX: f64 = 1.0;
/// Fitted beta2 is clamped to [0, BETA2_CLAMP_MAX] s/lap after the solve.
const BETA2_CLAMP_MAX: f64 = 3.0;
/// Plausibility window: candidate base must exceed this multiple of the median lap time.
const PLAUSIBILITY_LO: f64 = 0.6;
/// Plausibility window: candidate base must stay below this multiple of the median lap time.
const PLAUSIBILITY_HI: f64 = 1.5;
/// Cliff candidates start no earlier than this tyre age (laps).
const CLIFF_GRID_MIN_AGE: f64 = 2.0;
/// A cliff candidate needs at least this many laps of evidence beyond it.
const CLIFF_MIN_EVIDENCE: usize = 2;

/// One clean observation for the fitter: tyre age (laps), fuel on board at
/// the start of the lap (litres) and the lap time (seconds).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FitPoint {
    /// Tyre age in laps at the start of the lap.
    pub age: f64,
    /// Fuel in the tank at the start of the lap (litres).
    pub fuel_l: f64,
    /// Completed lap time (seconds).
    pub lap_time_s: f64,
}

/// Filter recorded laps down to fit points (D-12 validity: the lap must be
/// flagged valid and at least `MIN_LAP_TIME` seconds long; non-finite
/// telemetry is dropped as well).
pub fn to_fit_points(laps: &[LapInput]) -> Vec<FitPoint> {
    laps.iter()
        .filter(|l| l.valid && l.lap_time_s >= MIN_LAP_TIME)
        .map(|l| FitPoint {
            age: l.tyre_age_laps as f64,
            fuel_l: l.fuel_start_l,
            lap_time_s: l.lap_time_s,
        })
        .filter(|p| p.age.is_finite() && p.fuel_l.is_finite() && p.lap_time_s.is_finite())
        .collect()
}

/// Arithmetic mean; 0.0 for an empty slice (callers guard empty inputs).
fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.iter().sum::<f64>() / values.len() as f64
}

/// Median with the even-count convention (average of the two middle values);
/// 0.0 for an empty slice. `total_cmp` keeps the sort a total order.
fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 0 {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    } else {
        sorted[mid]
    }
}

/// Huber loss (D-02): quadratic inside the delta band, linear outside.
fn huber_loss(residuals: &[f64], delta: f64) -> f64 {
    residuals
        .iter()
        .map(|&r| {
            let a = r.abs();
            if a <= delta {
                0.5 * r * r
            } else {
                delta * (a - 0.5 * delta)
            }
        })
        .sum()
}

/// Dense linear solve (Gauss-Jordan with partial pivoting). Deterministic.
/// `ata` is k x k, `aty` has length k; returns the k coefficients, or None
/// when the system is singular.
fn solve(ata: &mut [Vec<f64>], aty: &[f64]) -> Option<Vec<f64>> {
    let k = aty.len();
    for (a, row) in ata.iter_mut().enumerate() {
        row.push(aty[a]);
    }
    for col in 0..k {
        let mut pivot = col;
        for row in (col + 1)..k {
            if ata[row][col].abs() > ata[pivot][col].abs() {
                pivot = row;
            }
        }
        if ata[pivot][col].abs() < SINGULAR_EPS {
            return None;
        }
        ata.swap(col, pivot);
        let div = ata[col][col];
        for cell in ata[col][col..=k].iter_mut() {
            *cell /= div;
        }
        for row in 0..k {
            if row == col {
                continue;
            }
            let factor = ata[row][col];
            if factor == 0.0 {
                continue;
            }
            for c in col..=k {
                ata[row][c] -= factor * ata[col][c];
            }
        }
    }
    Some((0..k).map(|a| ata[a][k]).collect())
}

/// Mean-centred design matrix. Column 0 is the intercept, then the centred
/// fuel term, the centred age term and (when fitting a cliff) the raw hinge
/// max(0, age - cliff).
struct Design {
    xs: Vec<Vec<f64>>,
    ys: Vec<f64>,
    fuel_mean: f64,
    age_mean: f64,
    with_cliff: bool,
}

fn build_design(points: &[FitPoint], cliff_lap: f64, with_cliff: bool) -> Design {
    let fuels: Vec<f64> = points.iter().map(|p| p.fuel_l).collect();
    let ages: Vec<f64> = points.iter().map(|p| p.age).collect();
    let fuel_mean = mean(&fuels);
    let age_mean = mean(&ages);
    let xs = points
        .iter()
        .map(|p| {
            if with_cliff {
                vec![
                    1.0,
                    p.fuel_l - fuel_mean,
                    p.age - age_mean,
                    (p.age - cliff_lap).max(0.0),
                ]
            } else {
                vec![1.0, p.fuel_l - fuel_mean, p.age - age_mean]
            }
        })
        .collect();
    Design {
        xs,
        ys: points.iter().map(|p| p.lap_time_s).collect(),
        fuel_mean,
        age_mean,
        with_cliff,
    }
}

/// Huber-IRLS on the centred design. Returns the raw coefficients
/// [intercept, alpha, beta1, (beta2)] or None when the solve is singular.
/// Weights are 1 inside the delta band and delta/|r| outside; the loop is
/// bounded by `IRLS_MAX_ITER` with convergence tolerance `IRLS_TOL`.
fn irls(design: &Design) -> Option<Vec<f64>> {
    let k = design.xs.first()?.len();
    let n = design.xs.len();
    // Slope priors (centre, sd) aligned with columns 1..k: alpha, beta1, beta2.
    const PRIORS: [(f64, f64); 3] = [
        (DEFAULT_ALPHA, PRIOR_SD_ALPHA),
        (DEFAULT_BETA1, PRIOR_SD_BETA1),
        (PRIOR_MU_BETA2, PRIOR_SD_BETA2),
    ];
    let mut weights = vec![1.0_f64; n];
    let mut beta: Option<Vec<f64>> = None;
    for _ in 0..IRLS_MAX_ITER {
        let mut ata = vec![vec![0.0_f64; k]; k];
        let mut aty = vec![0.0_f64; k];
        for i in 0..n {
            let w = weights[i];
            let x = &design.xs[i];
            let y = design.ys[i];
            for a in 0..k {
                for b in 0..k {
                    ata[a][b] += w * x[a] * x[b];
                }
                aty[a] += w * x[a] * y;
            }
        }
        for (a, row) in ata.iter_mut().enumerate() {
            row[a] += RIDGE_EPS;
        }
        // Weak Gaussian priors on the slope columns; the intercept stays unpenalised.
        for (a, row) in ata.iter_mut().enumerate().skip(1) {
            let (mu, sd) = PRIORS[a - 1];
            let precision = 1.0 / (sd * sd);
            row[a] += precision;
            aty[a] += precision * mu;
        }
        let next = solve(&mut ata, &aty)?;

        let max_delta = match &beta {
            None => f64::INFINITY,
            Some(prev) => next
                .iter()
                .zip(prev.iter())
                .map(|(nx, pv)| (nx - pv).abs())
                .fold(0.0_f64, f64::max),
        };
        beta = Some(next.clone());

        // Residuals with the new coefficients, then the Huber weights:
        // 1 inside the delta band, delta/|r| outside.
        for (i, x) in design.xs.iter().enumerate() {
            let mut pred = 0.0_f64;
            for (coef, &xi) in next.iter().zip(x.iter()) {
                pred += coef * xi;
            }
            let r = design.ys[i] - pred;
            let a = r.abs();
            weights[i] = if a <= HUBER_DELTA {
                1.0
            } else {
                HUBER_DELTA / a
            };
        }
        if max_delta < IRLS_TOL {
            break;
        }
    }
    beta
}

/// Assemble the model from raw centred-design coefficients. The intercept is
/// un-centred back into a base lap time at zero fuel and fresh tyres (D-01),
/// and the slopes are clamped to physical ranges. `cliff_lap` stays at the
/// "no cliff" marker; cliff candidates overwrite it at the call site.
fn model_from_beta(design: &Design, beta: &[f64]) -> Option<DegradationModelFit> {
    if beta.len() < 3 {
        return None;
    }
    let alpha = beta[1].clamp(0.0, ALPHA_CLAMP_MAX);
    let beta_1 = beta[2].clamp(0.0, BETA1_CLAMP_MAX);
    let beta_2 = if design.with_cliff && beta.len() > 3 {
        beta[3].clamp(0.0, BETA2_CLAMP_MAX)
    } else {
        DEFAULT_BETA2
    };
    let base_time = beta[0] - alpha * design.fuel_mean - beta_1 * design.age_mean;
    if !base_time.is_finite() {
        return None;
    }
    Some(DegradationModelFit {
        base_time,
        alpha,
        beta_1,
        beta_2,
        cliff_lap: DEFAULT_CLIFF,
    })
}

/// IRLS fit of a design into a model, or None when the solve is degenerate.
fn irls_model(design: &Design) -> Option<DegradationModelFit> {
    let beta = irls(design)?;
    model_from_beta(design, &beta)
}

/// A candidate must be physically plausible: base lap time near the observed median.
fn plausible(model: &DegradationModelFit, median_lap_s: f64) -> bool {
    model.base_time.is_finite()
        && model.base_time > median_lap_s * PLAUSIBILITY_LO
        && model.base_time < median_lap_s * PLAUSIBILITY_HI
}

/// Residual per point (observed minus D-01 prediction), in seconds.
fn residuals_of(model: &DegradationModelFit, points: &[FitPoint]) -> Vec<f64> {
    points
        .iter()
        .map(|p| p.lap_time_s - model.predict(p.age, p.fuel_l))
        .collect()
}

/// D-02 default model: default slopes with
/// base = mean(T) - alpha*mean(F) - beta1*mean(A). With no clean laps the
/// model falls back to the v1 default base time.
fn default_model(points: &[FitPoint]) -> DegradationModelFit {
    if points.is_empty() {
        return DegradationModelFit {
            base_time: FALLBACK_BASE_S,
            alpha: DEFAULT_ALPHA,
            beta_1: DEFAULT_BETA1,
            beta_2: DEFAULT_BETA2,
            cliff_lap: DEFAULT_CLIFF,
        };
    }
    let times: Vec<f64> = points.iter().map(|p| p.lap_time_s).collect();
    let fuels: Vec<f64> = points.iter().map(|p| p.fuel_l).collect();
    let ages: Vec<f64> = points.iter().map(|p| p.age).collect();
    DegradationModelFit {
        base_time: mean(&times) - DEFAULT_ALPHA * mean(&fuels) - DEFAULT_BETA1 * mean(&ages),
        alpha: DEFAULT_ALPHA,
        beta_1: DEFAULT_BETA1,
        beta_2: DEFAULT_BETA2,
        cliff_lap: DEFAULT_CLIFF,
    }
}

/// D-02: fit the D-01 degradation model to recorded laps with tier selection.
/// Deterministic and infallible: when there is not enough clean data or the
/// solve is degenerate, the default model is returned instead.
pub fn fit_degradation_model(laps: &[LapInput]) -> DegradationModelFit {
    let points = to_fit_points(laps);
    fit_from_points(&points)
}

/// Tier selection on cleaned fit points (see `to_fit_points`).
fn fit_from_points(points: &[FitPoint]) -> DegradationModelFit {
    let n = points.len();
    if n < TIER_MIN_DEFAULT {
        return default_model(points);
    }

    // Linear tier: centred design without the cliff column.
    let linear = irls_model(&build_design(points, DEFAULT_CLIFF, false))
        .unwrap_or_else(|| default_model(points));
    if n < TIER_MIN_FULL {
        return linear;
    }

    // Full cliff tier: deterministic integer grid over cliff candidates.
    let times: Vec<f64> = points.iter().map(|p| p.lap_time_s).collect();
    let median_lap_s = median(&times);
    let min_age = points.iter().map(|p| p.age).fold(f64::INFINITY, f64::min);
    let max_age = points
        .iter()
        .map(|p| p.age)
        .fold(f64::NEG_INFINITY, f64::max);
    let grid_lo = min_age.floor().max(CLIFF_GRID_MIN_AGE) as i64;
    let grid_hi = max_age.floor() as i64;

    let mut best = linear;
    let mut best_loss = huber_loss(&residuals_of(&best, points), HUBER_DELTA);

    for cliff in grid_lo..=grid_hi {
        let cliff_f = cliff as f64;
        let beyond = points.iter().filter(|p| p.age > cliff_f).count();
        if beyond < CLIFF_MIN_EVIDENCE {
            continue; // a cliff needs evidence behind it
        }
        let Some(mut candidate) = irls_model(&build_design(points, cliff_f, true)) else {
            continue;
        };
        candidate.cliff_lap = cliff_f;
        if candidate.beta_2 <= 0.0 {
            continue; // no measurable cliff at this lap
        }
        if !plausible(&candidate, median_lap_s) {
            continue;
        }
        let loss = huber_loss(&residuals_of(&candidate, points), HUBER_DELTA);
        if loss < best_loss - LOSS_EPS {
            best = candidate;
            best_loss = loss;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a recorded lap with all-clean fields.
    fn lap(age: usize, fuel_l: f64, lap_time_s: f64) -> LapInput {
        LapInput {
            lap_time_s,
            fuel_start_l: fuel_l,
            tyre_age_laps: age,
            valid: true,
        }
    }

    /// Constant full tank, perfect linear pace: lap time = 95 + 0.05 * age.
    fn linear_laps(n: usize) -> Vec<LapInput> {
        (1..=n)
            .map(|age| lap(age, 40.0, 95.0 + 0.05 * age as f64))
            .collect()
    }

    /// Perfect cliff data: cliff at lap 8, beta2 = 0.30 s/lap beyond it.
    fn cliff_laps(n: usize) -> Vec<LapInput> {
        (1..=n)
            .map(|age| {
                let excess = (age as f64 - 8.0).max(0.0);
                lap(age, 40.0, 95.0 + 0.05 * age as f64 + 0.30 * excess)
            })
            .collect()
    }

    /// T-V1: base=95.0, alpha=0.04, beta1=0.05, beta2=0.30, cliff=8
    /// -> predict(age=10, fuel=40) = 97.70 (+-1e-9).
    #[test]
    fn tv1_predict_matches_vector() {
        let model = DegradationModelFit {
            base_time: 95.0,
            alpha: 0.04,
            beta_1: 0.05,
            beta_2: 0.30,
            cliff_lap: 8.0,
        };
        let predicted = model.predict(10.0, 40.0);
        assert!((predicted - 97.70).abs() < 1e-9, "predict gave {predicted}");
    }

    #[test]
    fn to_fit_points_filters_invalid_and_short_laps() {
        let laps = vec![
            lap(1, 40.0, 95.0),
            LapInput {
                lap_time_s: 10.0,
                fuel_start_l: 39.0,
                tyre_age_laps: 2,
                valid: true,
            }, // below MIN_LAP_TIME (D-12)
            LapInput {
                lap_time_s: 96.0,
                fuel_start_l: 38.0,
                tyre_age_laps: 3,
                valid: false,
            },
        ];
        let points = to_fit_points(&laps);
        assert_eq!(points.len(), 1);
        assert_eq!(points[0].age, 1.0);
        assert_eq!(points[0].fuel_l, 40.0);
    }

    #[test]
    fn tier_n4_uses_defaults() {
        let fit = fit_degradation_model(&linear_laps(4));
        assert!((fit.alpha - 0.04).abs() < 1e-9);
        assert!((fit.beta_1 - 0.05).abs() < 1e-9);
        assert_eq!(fit.beta_2, 0.0);
        assert_eq!(fit.cliff_lap, 999.0);
        // base = mean(T) - alpha*mean(F) - beta1*mean(A)
        //      = 95.125 - 0.04*40 - 0.05*2.5 = 93.4
        assert!(
            (fit.base_time - 93.4).abs() < 1e-9,
            "base = {}",
            fit.base_time
        );
    }

    #[test]
    fn tier_n5_and_n9_fit_linear_without_cliff() {
        for n in [5_usize, 9] {
            let fit = fit_degradation_model(&linear_laps(n));
            assert_eq!(fit.beta_2, 0.0, "no cliff term below the full tier");
            assert_eq!(fit.cliff_lap, 999.0);
            assert!((fit.beta_1 - 0.05).abs() < 1e-6);
            // Constant tank: alpha is not identifiable, the prior pins it.
            assert!((fit.alpha - 0.04).abs() < 1e-9);
            assert!(
                (fit.base_time - 93.4).abs() < 1e-6,
                "n={n} base = {}",
                fit.base_time
            );
        }
    }

    #[test]
    fn tier_n10_fits_planted_cliff() {
        let fit = fit_degradation_model(&cliff_laps(10));
        assert_eq!(fit.cliff_lap, 8.0);
        assert!(
            fit.beta_2 > 0.25 && fit.beta_2 < 0.35,
            "beta2 = {}",
            fit.beta_2
        );
        assert!((fit.beta_1 - 0.05).abs() < 1e-6);
        // The hinge column is NOT centred, so the intercept absorbs
        // beta2 * mean(hinge): beta0 = 95.365 - 0.3 * 0.3 = 95.275, and
        // base = 95.275 - 0.04*40 - 0.05*5.5 = 93.4.
        assert!(
            (fit.base_time - 93.4).abs() < 1e-6,
            "base = {}",
            fit.base_time
        );
        assert!((fit.alpha - 0.04).abs() < 1e-9);
    }

    #[test]
    fn cliff_fit_is_deterministic() {
        let laps = cliff_laps(12);
        let a = fit_degradation_model(&laps);
        let b = fit_degradation_model(&laps);
        assert_eq!(a.base_time.to_bits(), b.base_time.to_bits());
        assert_eq!(a.alpha.to_bits(), b.alpha.to_bits());
        assert_eq!(a.beta_1.to_bits(), b.beta_1.to_bits());
        assert_eq!(a.beta_2.to_bits(), b.beta_2.to_bits());
        assert_eq!(a.cliff_lap.to_bits(), b.cliff_lap.to_bits());
        assert_eq!(a.cliff_lap, 8.0);
    }

    #[test]
    fn empty_and_invalid_input_fall_back_to_defaults() {
        let empty = fit_degradation_model(&[]);
        assert_eq!(empty.alpha, 0.04);
        assert_eq!(empty.cliff_lap, 999.0);
        assert!((empty.base_time - 95.0).abs() < 1e-12);

        // One usable lap plus a too-short lap and an invalid lap: tier 1.
        let laps = vec![
            lap(1, 40.0, 95.0),
            LapInput {
                lap_time_s: 5.0,
                fuel_start_l: 40.0,
                tyre_age_laps: 2,
                valid: true,
            },
            LapInput {
                lap_time_s: 95.0,
                fuel_start_l: 40.0,
                tyre_age_laps: 3,
                valid: false,
            },
        ];
        let fit = fit_degradation_model(&laps);
        assert_eq!(fit.alpha, 0.04);
        assert_eq!(fit.cliff_lap, 999.0);
        assert!(fit.base_time.is_finite());
    }
}
