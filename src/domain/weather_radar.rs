//! Weather radar — rain-risk extrapolation and pit timing advice.
//!
//! Two donors, merged per the Wave-1 contract:
//! - Arena check A-5 (golden reference `src/lib/domain/weather.ts`): linear
//!   wetness/temperature trend over session samples, risk levels `dry` /
//!   `damp` / `wet` at the 0.25 / 0.6 wetness thresholds, minutes until the
//!   trend crosses the damp threshold, and compound advice pointing at
//!   Intermediate (damp) or Wet (standing water).
//! - v1 donor `analysis/weather_radar.py`: rain windows from the current
//!   rain intensity (or a structured forecast) and the human-readable pit
//!   recommendation. The v1 emoji prefixes are dropped (icon rules); the
//!   wording and decision thresholds are unchanged.
//!
//! Pure and deterministic: no clock, no randomness.

use serde::{Deserialize, Serialize};

use crate::domain::types::Compound;

// ── A-5 forecast (weather.ts parity) ───────────────────────────────────────

/// One weather observation, e.g. sampled once per lap from telemetry.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WeatherSample {
    /// Minutes since session start.
    pub minute: f64,
    /// Track temperature, Celsius.
    pub track_temp_c: f64,
    /// Ambient temperature, Celsius.
    pub ambient_temp_c: f64,
    /// Track wetness, 0 = dry, 1 = standing water.
    pub wetness: f64,
}

/// Wetness at/above this level counts as `damp` (A-5 threshold).
pub const WETNESS_DAMP_THRESHOLD: f64 = 0.25;
/// Wetness above this level counts as `wet` (A-5 threshold).
pub const WETNESS_WET_THRESHOLD: f64 = 0.6;
/// Samples fed into the trend fit (weather.ts slices the last 24).
pub const RECENT_SAMPLE_WINDOW: usize = 24;
/// Default forecast horizon, minutes.
pub const DEFAULT_HORIZON_MIN: f64 = 30.0;
/// Wetness trend above this (per minute) counts as rising.
pub const WETNESS_TREND_EPSILON: f64 = 1e-4;
/// Track-temp trend above this (per minute) counts as "heating".
pub const TRACK_TREND_WARMING: f64 = 0.02;
/// Track-temp trend below this (per minute) counts as "cooling".
pub const TRACK_TREND_COOLING: f64 = -0.02;
/// Track temperature clamp for the extrapolated value, Celsius.
pub const TRACK_TEMP_CLAMP: (f64, f64) = (-10.0, 70.0);
/// Ambient temperature clamp for the extrapolated value, Celsius.
pub const AMBIENT_TEMP_CLAMP: (f64, f64) = (-20.0, 60.0);
/// Wetness clamp for the extrapolated value.
pub const WETNESS_CLAMP: (f64, f64) = (0.0, 1.0);
/// Denominator epsilon of the least-squares slope fit.
pub const SLOPE_DEN_EPSILON: f64 = 1e-9;
/// Seconds in one minute (minutes <-> laps conversion).
pub const SECONDS_PER_MINUTE: f64 = 60.0;

/// Rain risk band of the forecast.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RainRisk {
    /// Dry conditions expected.
    #[serde(rename = "dry")]
    Dry,
    /// Damp: intermediates territory.
    #[serde(rename = "damp")]
    Damp,
    /// Standing water: wet tyres territory.
    #[serde(rename = "wet")]
    Wet,
}

/// Weather forecast over a horizon (A-5 / weather.ts `WeatherForecast`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeatherForecast {
    /// False when fewer than two samples were available.
    pub available: bool,
    /// Number of samples consumed.
    pub samples: usize,
    /// Most recent observation.
    pub now: WeatherSample,
    /// Extrapolated track temperature at the horizon, Celsius.
    pub track_temp_c: f64,
    /// Extrapolated ambient temperature at the horizon, Celsius.
    pub ambient_temp_c: f64,
    /// Extrapolated wetness at the horizon, 0-1.
    pub wetness: f64,
    /// Fitted track temperature trend, Celsius per minute.
    pub track_trend_per_min: f64,
    /// Fitted ambient temperature trend, Celsius per minute.
    pub ambient_trend_per_min: f64,
    /// Fitted wetness trend per minute.
    pub wetness_trend_per_min: f64,
    /// Forecast horizon that was applied, minutes.
    pub horizon_min: f64,
    /// Risk band at the horizon.
    pub rain_risk: RainRisk,
    /// Minutes until the wetness trend crosses the damp threshold, when it
    /// is rising and the track is not damp yet.
    pub crossing_minutes: Option<u64>,
    /// Same crossing expressed in laps at the caller-supplied average lap
    /// time (round to nearest; `None` without a usable lap time).
    pub crossing_laps: Option<u64>,
    /// Human-readable advice (v2 wording, weather.ts parity).
    pub advice: String,
}

/// Least-squares slope of the (x, y) points; 0.0 when the fit degenerates
/// (weather.ts `slope`).
fn slope(points: &[(f64, f64)]) -> f64 {
    if points.len() < 2 {
        return 0.0;
    }
    let n = points.len() as f64;
    let mx = points.iter().map(|p| p.0).sum::<f64>() / n;
    let my = points.iter().map(|p| p.1).sum::<f64>() / n;
    let mut num = 0.0;
    let mut den = 0.0;
    for (x, y) in points {
        num += (x - mx) * (y - my);
        den += (x - mx) * (x - mx);
    }
    if den > SLOPE_DEN_EPSILON {
        num / den
    } else {
        0.0
    }
}

/// Clamp a value into an inclusive range (types.ts `clamp` parity).
fn clamp(value: f64, lo: f64, hi: f64) -> f64 {
    value.min(hi).max(lo)
}

/// Risk band of a wetness value (A-5 thresholds; "dry" includes everything
/// at or below the damp threshold).
fn rain_risk_of(wetness: f64) -> RainRisk {
    if wetness > WETNESS_WET_THRESHOLD {
        RainRisk::Wet
    } else if wetness > WETNESS_DAMP_THRESHOLD {
        RainRisk::Damp
    } else {
        RainRisk::Dry
    }
}

/// Wet-weather compound advice for a wetness value (weather.ts
/// `recommendedWetCompound`): Wet above 0.6, Intermediate above 0.25,
/// nothing below.
pub fn recommended_wet_compound(wetness: f64) -> Option<Compound> {
    if wetness > WETNESS_WET_THRESHOLD {
        Some(Compound::Wet)
    } else if wetness > WETNESS_DAMP_THRESHOLD {
        Some(Compound::Intermediate)
    } else {
        None
    }
}

/// Laps until a crossing that is `crossing_minutes` away, given an average
/// lap time in seconds (round to nearest; `None` without a usable lap time).
pub fn crossing_laps(crossing_minutes: Option<u64>, lap_time_avg_s: f64) -> Option<u64> {
    let minutes = crossing_minutes?;
    if lap_time_avg_s <= 0.0 {
        return None;
    }
    let minutes_per_lap = lap_time_avg_s / SECONDS_PER_MINUTE;
    Some((minutes as f64 / minutes_per_lap).round() as u64)
}

/// Forecast the weather `DEFAULT_HORIZON_MIN` minutes ahead
/// (weather.ts `forecastWeather` default horizon), without a lap time.
pub fn forecast_weather(samples: &[WeatherSample]) -> WeatherForecast {
    forecast_weather_with(samples, DEFAULT_HORIZON_MIN, 0.0)
}

/// Forecast the weather over an explicit horizon and compute the
/// crossing-in-N-laps estimate against `lap_time_avg_s`
/// (pass 0.0 to skip the laps estimate).
pub fn forecast_weather_with(
    samples: &[WeatherSample],
    horizon_min: f64,
    lap_time_avg_s: f64,
) -> WeatherForecast {
    // Sort by minute: the trend is fit in observation order.
    let mut ordered: Vec<WeatherSample> = samples.to_vec();
    ordered.sort_by(|a, b| a.minute.total_cmp(&b.minute));
    let now: WeatherSample = match ordered.last() {
        Some(last) => *last,
        None => WeatherSample {
            minute: 0.0,
            track_temp_c: 20.0,
            ambient_temp_c: 20.0,
            wetness: 0.0,
        },
    };

    if ordered.len() < 2 {
        // weather.ts early return: no trend, risk read from the latest sample.
        return WeatherForecast {
            available: !ordered.is_empty(),
            samples: ordered.len(),
            now,
            track_temp_c: now.track_temp_c,
            ambient_temp_c: now.ambient_temp_c,
            wetness: now.wetness,
            track_trend_per_min: 0.0,
            ambient_trend_per_min: 0.0,
            wetness_trend_per_min: 0.0,
            horizon_min,
            rain_risk: rain_risk_of(now.wetness),
            crossing_minutes: None,
            crossing_laps: None,
            advice: "Not enough session weather samples for a trend".to_string(),
        };
    }

    let recent_start = ordered.len().saturating_sub(RECENT_SAMPLE_WINDOW);
    let recent = &ordered[recent_start..];
    let track_trend = slope(
        &recent
            .iter()
            .map(|s| (s.minute, s.track_temp_c))
            .collect::<Vec<_>>(),
    );
    let ambient_trend = slope(
        &recent
            .iter()
            .map(|s| (s.minute, s.ambient_temp_c))
            .collect::<Vec<_>>(),
    );
    let wet_trend = slope(
        &recent
            .iter()
            .map(|s| (s.minute, s.wetness))
            .collect::<Vec<_>>(),
    );

    let track_temp_c = clamp(
        now.track_temp_c + track_trend * horizon_min,
        TRACK_TEMP_CLAMP.0,
        TRACK_TEMP_CLAMP.1,
    );
    let ambient_temp_c = clamp(
        now.ambient_temp_c + ambient_trend * horizon_min,
        AMBIENT_TEMP_CLAMP.0,
        AMBIENT_TEMP_CLAMP.1,
    );
    let wetness = clamp(
        now.wetness + wet_trend * horizon_min,
        WETNESS_CLAMP.0,
        WETNESS_CLAMP.1,
    );
    let rain_risk = rain_risk_of(wetness);

    // Minutes until the wetness trend crosses the damp threshold, when rising.
    let crossing_minutes: Option<u64> =
        if wet_trend > WETNESS_TREND_EPSILON && now.wetness < WETNESS_DAMP_THRESHOLD {
            Some(
                ((WETNESS_DAMP_THRESHOLD - now.wetness) / wet_trend)
                    .round()
                    .max(0.0) as u64,
            )
        } else {
            None
        };

    let advice = match rain_risk {
        RainRisk::Wet => "Wet compound territory; grip circle is dominated by water clearance",
        RainRisk::Damp => "Intermediates; watch the wetness trend before the next stop",
        RainRisk::Dry if track_trend > TRACK_TREND_WARMING => {
            "Track is heating; wear rate climbs with the D-04 temperature factor"
        }
        RainRisk::Dry if track_trend < TRACK_TREND_COOLING => {
            "Track is cooling; expect a longer tyre life and a slower warm-up"
        }
        RainRisk::Dry => "Stable conditions; degrade projection holds",
    };

    WeatherForecast {
        available: true,
        samples: ordered.len(),
        now,
        track_temp_c,
        ambient_temp_c,
        wetness,
        track_trend_per_min: track_trend,
        ambient_trend_per_min: ambient_trend,
        wetness_trend_per_min: wet_trend,
        horizon_min,
        rain_risk,
        crossing_minutes,
        crossing_laps: crossing_laps(crossing_minutes, lap_time_avg_s),
        advice: advice.to_string(),
    }
}

// ── v1 donor port (weather_radar.py) ───────────────────────────────────────

/// Rain intensity at/above which rain is considered active.
pub const ACTIVE_RAIN_THRESHOLD: f64 = 0.3;
/// Rain intensity at/above which an active window is "heavy".
pub const HEAVY_RAIN_THRESHOLD: f64 = 0.7;
/// Rain intensity above which light rain is possible.
pub const LIGHT_RAIN_THRESHOLD: f64 = 0.05;
/// Probability of a currently active rain window.
pub const ACTIVE_PROBABILITY: f64 = 0.9;
/// Probability of a possible light-rain window.
pub const POSSIBLE_PROBABILITY: f64 = 0.4;
/// Residual probability reported for dry conditions.
pub const DRY_PROBABILITY: f64 = 0.1;
/// Start offset of the possible light-rain window, minutes from now.
pub const POSSIBLE_START_MIN: u32 = 5;
/// Duration of the possible light-rain window, minutes.
pub const POSSIBLE_DURATION_MIN: u32 = 10;
/// Windows below this probability are ignored by the pit advice.
pub const ADVICE_PROBABILITY_FLOOR: f64 = 0.3;
/// "Rain incoming" horizon, minutes.
pub const ADVICE_IMMEDIATE_MIN: u32 = 5;
/// "Plan a pit stop" horizon, minutes.
pub const ADVICE_PLAN_MIN: u32 = 15;
/// Probability at/above which an active window means "rain is here".
pub const ADVICE_HERE_PROBABILITY: f64 = 0.5;
/// Probability at/above which an active window confirms "you're on wets".
pub const ADVICE_ACTIVE_PROBABILITY: f64 = 0.7;

/// Intensity class of a rain window (v1 tokens).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RainIntensity {
    /// Light drizzle.
    #[serde(rename = "light")]
    Light,
    /// Moderate rain.
    #[serde(rename = "moderate")]
    Moderate,
    /// Heavy rain.
    #[serde(rename = "heavy")]
    Heavy,
}

/// One rain window (v1 `RainWindow`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RainWindow {
    /// Rain probability, 0-1.
    pub probability: f64,
    /// Expected start, minutes from now (`None` = unknown).
    pub expected_start_min: Option<u32>,
    /// Expected duration, minutes (`None` = open-ended).
    pub expected_duration_min: Option<u32>,
    /// Intensity class.
    pub intensity: RainIntensity,
    /// Human-readable recommendation (v1 wording, emoji dropped).
    pub recommendation: String,
}

/// A caller-supplied forecast point (v1 `forecast_data` rows).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ForecastPoint {
    /// Rain probability 0-1 (0.0 default).
    pub probability: f64,
    /// Expected start, minutes from now.
    pub expected_start_min: Option<u32>,
    /// Expected duration, minutes.
    pub expected_duration_min: Option<u32>,
    /// Intensity class token ("light"/"moderate"/"heavy"); anything else
    /// reads as light (v1 `.get("intensity", "light")` parity).
    pub intensity: Option<String>,
    /// Recommendation override.
    pub recommendation: Option<String>,
}

/// Analyze rain risk and return rain windows with recommendations
/// (v1 `analyze_rain_risk`; without structured forecast data the windows are
/// estimated from the current rain intensity).
pub fn analyze_rain_risk(
    rain_intensity: f64,
    forecast_data: Option<&[ForecastPoint]>,
) -> Vec<RainWindow> {
    let Some(points) = forecast_data else {
        // v1 heuristic from current conditions only.
        if rain_intensity > ACTIVE_RAIN_THRESHOLD {
            return vec![RainWindow {
                probability: ACTIVE_PROBABILITY,
                expected_start_min: Some(0),
                expected_duration_min: None,
                intensity: if rain_intensity > HEAVY_RAIN_THRESHOLD {
                    RainIntensity::Heavy
                } else {
                    RainIntensity::Moderate
                },
                recommendation: "Wet tyres required — pit now if on slicks".to_string(),
            }];
        }
        if rain_intensity > LIGHT_RAIN_THRESHOLD {
            return vec![RainWindow {
                probability: POSSIBLE_PROBABILITY,
                expected_start_min: Some(POSSIBLE_START_MIN),
                expected_duration_min: Some(POSSIBLE_DURATION_MIN),
                intensity: RainIntensity::Light,
                recommendation: "Light rain possible — monitor conditions".to_string(),
            }];
        }
        return vec![RainWindow {
            probability: DRY_PROBABILITY,
            expected_start_min: None,
            expected_duration_min: None,
            intensity: RainIntensity::Light,
            recommendation: "Dry conditions — no rain expected".to_string(),
        }];
    };

    // Structured forecast points pass through with the v1 defaults.
    points
        .iter()
        .map(|point| RainWindow {
            probability: point.probability,
            expected_start_min: point.expected_start_min,
            expected_duration_min: point.expected_duration_min,
            intensity: match point.intensity.as_deref() {
                Some("moderate") => RainIntensity::Moderate,
                Some("heavy") => RainIntensity::Heavy,
                _ => RainIntensity::Light, // v1 default token
            },
            recommendation: point
                .recommendation
                .clone()
                .unwrap_or_else(|| "Monitor weather".to_string()),
        })
        .collect()
}

/// True when the compound name is a wet-weather tyre (v1 substring rule:
/// "Wet", "Intermediate" or "Inter" appear in the name).
fn is_wet_tyre_name(compound: &str) -> bool {
    compound.contains("Wet") || compound.contains("Intermediate") || compound.contains("Inter")
}

/// Human-readable pit recommendation based on the weather windows
/// (v1 `get_pit_recommendation`; emoji prefixes dropped, decision order and
/// thresholds unchanged).
pub fn get_pit_recommendation(rain_windows: &[RainWindow], current_compound: &str) -> String {
    if rain_windows.is_empty() {
        return "No weather data — assume dry".to_string();
    }

    for window in rain_windows {
        if window.probability < ADVICE_PROBABILITY_FLOOR {
            continue;
        }
        if is_wet_tyre_name(current_compound) {
            continue;
        }
        if matches!(window.expected_start_min, Some(m) if m <= ADVICE_IMMEDIATE_MIN) {
            return "RAIN INCOMING — Pit now for wet tyres!".to_string();
        }
        if matches!(window.expected_start_min, Some(m) if m <= ADVICE_PLAN_MIN) {
            return format!(
                "Rain in ~{}min — plan pit for wets soon",
                window.expected_start_min.unwrap_or(0)
            );
        }
    }

    let here = rain_windows
        .iter()
        .any(|w| w.expected_start_min == Some(0) && w.probability > ADVICE_HERE_PROBABILITY);
    if here && !is_wet_tyre_name(current_compound) {
        return "RAIN IS HERE — PIT NOW for wet tyres!".to_string();
    }

    // Currently raining and on wets: no action needed.
    let active = rain_windows
        .iter()
        .any(|w| w.expected_start_min == Some(0) && w.probability > ADVICE_ACTIVE_PROBABILITY);
    if active && is_wet_tyre_name(current_compound) {
        return "Rain active — you're on the right tyres".to_string();
    }

    "No weather concerns — stay on current tyres".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Arena check A-5 fixture: 20 samples over 38 minutes with a steadily
    /// rising wetness (0.012 per minute) and cooling temperatures.
    fn a5_samples() -> Vec<WeatherSample> {
        (0..20)
            .map(|i| {
                let i = i as f64;
                WeatherSample {
                    minute: i * 2.0,
                    track_temp_c: 30.0 - i * 0.15,
                    ambient_temp_c: 22.0 - i * 0.05,
                    wetness: i * 0.012,
                }
            })
            .collect()
    }

    #[test]
    fn a5_extrapolates_wetness_and_points_at_intermediates() {
        let forecast = forecast_weather_with(&a5_samples(), 30.0, 214.5);
        assert!(forecast.available);
        assert_eq!(forecast.samples, 20);
        assert!(forecast.rain_risk != RainRisk::Dry);
        assert_eq!(forecast.rain_risk, RainRisk::Damp);
        // Wetness rises 0.012 per sample with samples every 2 minutes, i.e.
        // 0.006 per minute: 0.228 + 0.006 * 30 = 0.408 (still damp, not wet).
        assert!(
            (forecast.wetness - 0.408).abs() < 1e-6,
            "wetness = {}",
            forecast.wetness
        );
        assert!(forecast.wetness > forecast.now.wetness);
        assert_eq!(
            forecast.advice,
            "Intermediates; watch the wetness trend before the next stop"
        );
        // Crossing the 0.25 damp threshold from 0.228 at 0.006/min = 3.67 min.
        assert_eq!(forecast.crossing_minutes, Some(4));
        // 4 minutes at a 214.5 s lap (3.575 min) -> 1.12 laps -> rounds to 1.
        assert_eq!(forecast.crossing_laps, Some(1));
        // Temperatures cool along the trend.
        assert!(forecast.track_temp_c < forecast.now.track_temp_c);
    }

    #[test]
    fn slope_recovers_exact_linear_trends() {
        let points: Vec<(f64, f64)> = (0..5).map(|i| (i as f64, 3.0 * i as f64 + 1.0)).collect();
        assert!((slope(&points) - 3.0).abs() < 1e-12);
        assert_eq!(slope(&[(1.0, 2.0)]), 0.0);
        assert_eq!(slope(&[]), 0.0);
    }

    #[test]
    fn too_few_samples_yield_an_unavailable_trend() {
        let empty = forecast_weather(&[]);
        assert!(!empty.available);
        assert_eq!(empty.rain_risk, RainRisk::Dry);
        assert!(empty.crossing_minutes.is_none());
        assert_eq!(
            empty.advice,
            "Not enough session weather samples for a trend"
        );

        let single = forecast_weather(&[WeatherSample {
            minute: 4.0,
            track_temp_c: 25.0,
            ambient_temp_c: 18.0,
            wetness: 0.7,
        }]);
        assert!(single.available);
        assert_eq!(single.rain_risk, RainRisk::Wet);
        assert_eq!(single.now.wetness, 0.7);
    }

    #[test]
    fn wetness_thresholds_band_the_risk_levels() {
        assert_eq!(rain_risk_of(0.0), RainRisk::Dry);
        assert_eq!(rain_risk_of(0.25), RainRisk::Dry); // boundary is strict
        assert_eq!(rain_risk_of(0.26), RainRisk::Damp);
        assert_eq!(rain_risk_of(0.6), RainRisk::Damp);
        assert_eq!(rain_risk_of(0.61), RainRisk::Wet);
    }

    #[test]
    fn compound_advice_switches_intermediate_then_wet() {
        assert_eq!(recommended_wet_compound(0.10), None);
        assert_eq!(recommended_wet_compound(0.25), None);
        assert_eq!(recommended_wet_compound(0.30), Some(Compound::Intermediate));
        assert_eq!(recommended_wet_compound(0.60), Some(Compound::Intermediate));
        assert_eq!(recommended_wet_compound(0.61), Some(Compound::Wet));
    }

    #[test]
    fn crossing_laps_convert_minutes_to_laps() {
        assert_eq!(crossing_laps(Some(2), 214.5), Some(1));
        assert_eq!(crossing_laps(Some(30), 100.0), Some(18)); // 30 / 1.667
        assert_eq!(crossing_laps(Some(5), 0.0), None); // no usable lap time
        assert_eq!(crossing_laps(None, 214.5), None);
    }

    #[test]
    fn rain_windows_follow_the_v1_intensity_ladder() {
        let heavy = analyze_rain_risk(0.8, None);
        assert_eq!(heavy.len(), 1);
        assert!((heavy[0].probability - 0.9).abs() < 1e-12);
        assert_eq!(heavy[0].intensity, RainIntensity::Heavy);
        assert_eq!(heavy[0].expected_start_min, Some(0));
        assert_eq!(
            heavy[0].recommendation,
            "Wet tyres required — pit now if on slicks"
        );

        let moderate = analyze_rain_risk(0.5, None);
        assert_eq!(moderate[0].intensity, RainIntensity::Moderate);

        let light = analyze_rain_risk(0.06, None);
        assert!((light[0].probability - 0.4).abs() < 1e-12);
        assert_eq!(light[0].expected_start_min, Some(5));
        assert_eq!(light[0].expected_duration_min, Some(10));
        assert_eq!(light[0].intensity, RainIntensity::Light);

        let dry = analyze_rain_risk(0.01, None);
        assert!((dry[0].probability - 0.1).abs() < 1e-12);
        assert_eq!(dry[0].recommendation, "Dry conditions — no rain expected");
    }

    #[test]
    fn structured_forecast_points_pass_through_with_defaults() {
        let windows = analyze_rain_risk(
            0.0,
            Some(&[ForecastPoint {
                probability: 0.75,
                expected_start_min: Some(12),
                expected_duration_min: Some(8),
                intensity: Some("moderate".to_string()),
                recommendation: None,
            }]),
        );
        assert_eq!(windows.len(), 1);
        assert!((windows[0].probability - 0.75).abs() < 1e-12);
        assert_eq!(windows[0].intensity, RainIntensity::Moderate);
        assert_eq!(windows[0].recommendation, "Monitor weather"); // v1 default
    }

    #[test]
    fn pit_recommendation_covers_every_v1_branch() {
        let incoming = analyze_rain_risk(0.8, None);
        assert_eq!(
            get_pit_recommendation(&incoming, "Soft"),
            "RAIN INCOMING — Pit now for wet tyres!"
        );
        assert_eq!(
            get_pit_recommendation(&incoming, "Wet"),
            "Rain active — you're on the right tyres"
        );
        assert_eq!(
            get_pit_recommendation(&incoming, "Inter"),
            "Rain active — you're on the right tyres"
        );

        let soon = analyze_rain_risk(0.06, None); // start 5 min, prob 0.4
        assert_eq!(
            get_pit_recommendation(&soon, "Medium"),
            "RAIN INCOMING — Pit now for wet tyres!"
        );

        let planned = vec![RainWindow {
            probability: 0.4,
            expected_start_min: Some(12),
            expected_duration_min: Some(10),
            intensity: RainIntensity::Light,
            recommendation: String::new(),
        }];
        assert_eq!(
            get_pit_recommendation(&planned, "Medium"),
            "Rain in ~12min — plan pit for wets soon"
        );

        let far = vec![RainWindow {
            probability: 0.5,
            expected_start_min: Some(40),
            expected_duration_min: None,
            intensity: RainIntensity::Light,
            recommendation: String::new(),
        }];
        assert_eq!(
            get_pit_recommendation(&far, "Medium"),
            "No weather concerns — stay on current tyres"
        );
        assert_eq!(
            get_pit_recommendation(&far, "Intermediate"),
            "No weather concerns — stay on current tyres"
        );

        // Low-probability windows are skipped by the advice loop.
        let unlikely = vec![RainWindow {
            probability: 0.2,
            expected_start_min: Some(1),
            expected_duration_min: None,
            intensity: RainIntensity::Light,
            recommendation: String::new(),
        }];
        assert_eq!(
            get_pit_recommendation(&unlikely, "Soft"),
            "No weather concerns — stay on current tyres"
        );
        assert_eq!(
            get_pit_recommendation(&[], "Soft"),
            "No weather data — assume dry"
        );
    }

    #[test]
    fn forecast_serializes_to_json() {
        let json = serde_json::to_string(&forecast_weather_with(&a5_samples(), 30.0, 214.5))
            .expect("serialize");
        let back: WeatherForecast = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back.rain_risk, RainRisk::Damp);
    }
}
