// src/units.rs
//! Unit conversions. THE ONLY place unit conversion happens (R-03).
//!
//! Raw telemetry arrives in simulator units (Kelvin tyre temps); domain
//! types, storage and display consume SI-ish values per R-03 (Celsius,
//! m/s internally, litres, seconds). Every conversion factor lives here
//! as a named constant, and every conversion is a pure function.

/// Absolute-zero offset: 0 degrees Celsius equals 273.15 Kelvin.
pub const KELVIN_ZERO_CELSIUS: f64 = 273.15;
/// Speed factor: 1 metre per second equals exactly 3.6 km/h.
pub const M_PER_S_TO_KMH: f64 = 3.6;

/// Converts one tyre temperature from Kelvin to degrees Celsius.
pub fn kelvin_to_celsius(kelvin: f64) -> f64 {
    kelvin - KELVIN_ZERO_CELSIUS
}

/// Converts one tyre temperature from degrees Celsius back to Kelvin.
pub fn celsius_to_kelvin(celsius: f64) -> f64 {
    celsius + KELVIN_ZERO_CELSIUS
}

/// Converts a per-wheel tyre temperature vector from Kelvin to Celsius
/// (order FL, FR, RL, RR, unchanged).
pub fn temps_kelvin_to_celsius(kelvin: [f64; 4]) -> [f64; 4] {
    [
        kelvin_to_celsius(kelvin[0]),
        kelvin_to_celsius(kelvin[1]),
        kelvin_to_celsius(kelvin[2]),
        kelvin_to_celsius(kelvin[3]),
    ]
}

/// Inverse of [`temps_kelvin_to_celsius`]: per-wheel Celsius to Kelvin.
pub fn temps_celsius_to_kelvin(celsius: [f64; 4]) -> [f64; 4] {
    [
        celsius_to_kelvin(celsius[0]),
        celsius_to_kelvin(celsius[1]),
        celsius_to_kelvin(celsius[2]),
        celsius_to_kelvin(celsius[3]),
    ]
}

/// Converts ground speed from metres per second (domain unit, R-03) to
/// km/h (display unit).
pub fn speed_kmh(m_per_s: f64) -> f64 {
    m_per_s * M_PER_S_TO_KMH
}

/// Converts ground speed from km/h (display unit) back to metres per
/// second (domain unit, R-03).
pub fn speed_ms(kmh: f64) -> f64 {
    kmh / M_PER_S_TO_KMH
}

/// Fuel passthrough: litres are already the project unit (R-03).
///
/// Kept as an explicit function so unit intent stays visible at every
/// telemetry boundary; call sites read `units::fuel_litres(raw)` instead
/// of raw assignments.
pub fn fuel_litres(litres: f64) -> f64 {
    litres
}

// ---------------------------------------------------------------------------
// Tests: known values + round trips
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Absolute tolerance for round-trip float comparisons.
    const ROUNDTRIP_TOLERANCE: f64 = 1e-9;

    /// Known Kelvin -> Celsius points, including absolute zero.
    #[test]
    fn kelvin_to_celsius_known_values() {
        assert!((kelvin_to_celsius(0.0) - (-273.15)).abs() < ROUNDTRIP_TOLERANCE);
        assert!((kelvin_to_celsius(KELVIN_ZERO_CELSIUS) - 0.0).abs() < ROUNDTRIP_TOLERANCE);
        assert!((kelvin_to_celsius(373.15) - 100.0).abs() < ROUNDTRIP_TOLERANCE);
        assert!((kelvin_to_celsius(363.15) - 90.0).abs() < ROUNDTRIP_TOLERANCE);
    }

    /// Kelvin -> Celsius -> Kelvin round trip over typical tyre temps.
    #[test]
    fn kelvin_celsius_roundtrip() {
        for kelvin in [250.0, 273.15, 300.0, 313.15, 333.15, 363.15, 400.0] {
            let celsius = kelvin_to_celsius(kelvin);
            let back = celsius_to_kelvin(celsius);
            assert!(
                (back - kelvin).abs() < ROUNDTRIP_TOLERANCE,
                "round trip failed for {kelvin}"
            );
        }
    }

    /// Per-wheel vectors convert element-wise and round-trip.
    #[test]
    fn temps_vector_conversion_roundtrip() {
        let kelvin = [300.15, 301.15, 302.15, 303.15];
        let celsius = temps_kelvin_to_celsius(kelvin);
        let expected = [27.0, 28.0, 29.0, 30.0];
        for (got, want) in celsius.iter().zip(expected.iter()) {
            assert!((got - want).abs() < ROUNDTRIP_TOLERANCE);
        }
        let back = temps_celsius_to_kelvin(celsius);
        for (got, want) in back.iter().zip(kelvin.iter()) {
            assert!((got - want).abs() < ROUNDTRIP_TOLERANCE);
        }
    }

    /// Known speed conversions plus the m/s <-> km/h round trip.
    #[test]
    fn speed_conversion_known_values_and_roundtrip() {
        assert!((speed_kmh(0.0) - 0.0).abs() < ROUNDTRIP_TOLERANCE);
        assert!((speed_kmh(1.0) - 3.6).abs() < ROUNDTRIP_TOLERANCE);
        assert!((speed_kmh(50.0) - 180.0).abs() < ROUNDTRIP_TOLERANCE);
        assert!((speed_ms(180.0) - 50.0).abs() < ROUNDTRIP_TOLERANCE);
        for m_per_s in [0.0, 1.0, 13.89, 27.78, 55.55, 100.0] {
            let back = speed_ms(speed_kmh(m_per_s));
            assert!(
                (back - m_per_s).abs() < ROUNDTRIP_TOLERANCE,
                "round trip failed for {m_per_s}"
            );
        }
    }

    /// Fuel passthrough is the identity function.
    #[test]
    fn fuel_litres_passthrough_identity() {
        for litres in [0.0, 3.2, 42.5, 110.0] {
            assert_eq!(fuel_litres(litres), litres);
        }
    }
}
