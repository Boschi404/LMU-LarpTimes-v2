// src/telemetry/shm.rs
//! Struct-complete LMU/rF2 shared-memory telemetry adapter.
//!
//! This module is the ONLY place that knows about raw telemetry bytes.
//! It maps the simulator's named file mapping onto the same D-10 logical
//! [`TelemetryFrame`] the synthetic source produces, so no downstream
//! consumer can tell the sources apart.
//!
//! PORT RECONCILIATION POINT (docs/PORT.md): the offset table below is
//! the single place to reconcile with the LMU SDK `TelemInfoV01` /
//! `ScoringInfoV01` headers -- change numbers here, nowhere else. Offsets
//! and struct size are byte-identical to the TS golden `shm.ts` layout;
//! the value semantics of the byte fields are SIM-NATIVE units (speed
//! m/s, temperatures Kelvin, fuel litres) and every unit conversion is
//! applied through `crate::units` only (R-03).
//!
//! `encode_shm_frame` exists so the layout is testable without the game
//! running: byte buffer -> frame -> byte buffer round-trips every
//! logical field.

#[cfg(windows)]
use windows_sys::Win32::Foundation::{GetLastError, HANDLE};
#[cfg(windows)]
use windows_sys::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS,
};

use crate::domain::types::{
    AppState, Compound, PitState, SessionType, TelemetryFrame, Wheels, WHEEL_COUNT,
};
use crate::error::{AppError, AppResult};
use crate::telemetry::frame::TelemetrySource;
use crate::units::{
    celsius_to_kelvin, fuel_litres, kelvin_to_celsius, temps_celsius_to_kelvin,
    temps_kelvin_to_celsius,
};

// ---------------------------------------------------------------------------
// Byte layout: the single reconciliation point with the SDK headers
// ---------------------------------------------------------------------------

/// Layout version stamped into the block.
pub const SHM_VERSION: i32 = 1;
/// Total byte length of the telemetry block.
pub const SHM_STRUCT_SIZE: usize = 320;
/// Default name of the simulator's file mapping (rF2/LMU plugin).
pub const DEFAULT_SHM_MAP_NAME: &str = "$rFactor2SharedMemoryMap$";

/// Byte offsets of every field in the block (little-endian, 32-bit
/// aligned). Reserved fields exist in the SDK layout but carry no D-10
/// logical mapping yet; they are written as zero.
pub mod offsets {
    /// i32 layout version.
    pub const VERSION: usize = 0;
    /// u8 session code: 1 practice, 2 qualifying, 3 race.
    pub const SESSION_TYPE: usize = 4;
    /// i32 current lap number (`TelemInfoV01::mLapNumber`).
    pub const LAP_NUMBER: usize = 8;
    /// i16 1-based race position (`ScoringInfoV01::mPlace`).
    pub const POSITION: usize = 12;
    /// u8 0-based sector index.
    pub const SECTOR_INDEX: usize = 14;
    /// u8 in-pit flag (`mInPits`).
    pub const IN_PIT: usize = 15;
    /// u8 pit lane state (0 none, 1 entering, 2 stopped, 3 exiting).
    pub const PIT_STATE: usize = 16;
    /// u8 reserved: flag state (`ScoringInfoV01::mSession`); not in D-10.
    pub const FLAG_STATE: usize = 17;
    /// u8 compound code (0 Soft, 1 Medium, 2 Hard, 3 Wet, 4 Intermediate).
    pub const COMPOUND: usize = 18;
    /// f64 epoch milliseconds at which the current lap started.
    pub const LAP_START_ET: usize = 24;
    /// f32 seconds elapsed in the current lap.
    pub const CURRENT_LAP_TIME: usize = 32;
    /// f32 completed lap time (`mLapTime`).
    pub const LAST_LAP_TIME: usize = 36;
    /// f32 reserved: lap progress; derivable, not in D-10.
    pub const LAP_PROGRESS: usize = 40;
    /// f32 fuel remaining (litres, `mFuel`).
    pub const FUEL_L: usize = 44;
    /// f32 ground speed (m/s, sim-native `mLocalVel`; the TS golden stored
    /// km/h at this offset -- semantics reconciled here only).
    pub const SPEED_MS: usize = 48;
    /// f32 track surface temperature (Kelvin, sim-native `mTrackTemp`).
    pub const TRACK_TEMP_K: usize = 52;
    /// f32 ambient air temperature (Kelvin, sim-native `mAmbientTemp`).
    pub const AMBIENT_TEMP_K: usize = 56;
    /// f32 wetness (`mRaining`, 0..1).
    pub const WETNESS: usize = 60;
    /// f32[4] tread fraction per corner, 1.0 = new (FL FR RL RR).
    pub const WEAR: usize = 64;
    /// f32[4] tyre temperature per corner (Kelvin, sim-native).
    pub const TEMP: usize = 80;
    /// f32[4] damper deflection per corner (sim passthrough).
    pub const DAMPER: usize = 96;
    /// 32-byte NUL-terminated track name (`ScoringInfoV01::mTrackName`).
    pub const TRACK_NAME: usize = 112;
    /// 32-byte NUL-terminated car name (`mVehicleName`).
    pub const CAR_NAME: usize = 144;
    /// f64 reserved: source timestamp; not in D-10.
    pub const SOURCE_TIME_MS: usize = 176;
    /// Byte length of the track-name field.
    pub const TRACK_NAME_LEN: usize = 32;
    /// Byte length of the car-name field.
    pub const CAR_NAME_LEN: usize = 32;
}

/// Session-type wire codes (SDK `mSession` families).
const SESSION_TYPE_PRACTICE: u8 = 1;
/// Session-type wire codes (SDK `mSession` families).
const SESSION_TYPE_QUALIFYING: u8 = 2;
/// Session-type wire codes (SDK `mSession` families).
const SESSION_TYPE_RACE: u8 = 3;

/// Compound wire codes, canonical order.
const COMPOUND_CODES: [Compound; 5] = [
    Compound::Soft,
    Compound::Medium,
    Compound::Hard,
    Compound::Wet,
    Compound::Intermediate,
];

/// Pit-state wire codes, canonical order (0 none .. 3 exiting).
const PIT_STATE_CODES: [PitState; 4] = [
    PitState::None,
    PitState::Entering,
    PitState::Stopped,
    PitState::Exiting,
];

// ---------------------------------------------------------------------------
// Little-endian primitives (no unsafe, bounds-checked against the buffer)
// ---------------------------------------------------------------------------

fn put_i32(buf: &mut [u8], offset: usize, value: i32) {
    buf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_i16(buf: &mut [u8], offset: usize, value: i16) {
    buf[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_f32(buf: &mut [u8], offset: usize, value: f32) {
    buf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_f64(buf: &mut [u8], offset: usize, value: f64) {
    buf[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn put_str(buf: &mut [u8], offset: usize, len: usize, value: &str) {
    let bytes = value.as_bytes();
    let writable = bytes.len().min(len);
    buf[offset..offset + writable].copy_from_slice(&bytes[..writable]);
    // Remaining bytes stay zero (NUL padding).
}

fn get_i32(buf: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap_or_default())
}

fn get_i16(buf: &[u8], offset: usize) -> i16 {
    i16::from_le_bytes(buf[offset..offset + 2].try_into().unwrap_or_default())
}

fn get_f32(buf: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap_or_default())
}

fn get_f64(buf: &[u8], offset: usize) -> f64 {
    f64::from_le_bytes(buf[offset..offset + 8].try_into().unwrap_or_default())
}

fn get_str(buf: &[u8], offset: usize, len: usize) -> String {
    let end = buf[offset..offset + len]
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(len);
    String::from_utf8_lossy(&buf[offset..offset + end]).into_owned()
}

// ---------------------------------------------------------------------------
// Enum code mapping (unknown codes fall back defensively, D-03)
// ---------------------------------------------------------------------------

fn session_type_code(session_type: SessionType) -> u8 {
    match session_type {
        SessionType::Practice => SESSION_TYPE_PRACTICE,
        SessionType::Qualifying => SESSION_TYPE_QUALIFYING,
        SessionType::Race => SESSION_TYPE_RACE,
    }
}

fn session_type_from_code(code: u8) -> SessionType {
    match code {
        SESSION_TYPE_QUALIFYING => SessionType::Qualifying,
        SESSION_TYPE_RACE => SessionType::Race,
        _ => SessionType::Practice,
    }
}

fn compound_code(compound: Compound) -> u8 {
    COMPOUND_CODES
        .iter()
        .position(|candidate| *candidate == compound)
        .map_or(1, |index| index as u8)
}

fn compound_from_code(code: u8) -> Compound {
    COMPOUND_CODES
        .get(code as usize)
        .copied()
        // D-03: unknown compound falls back to Medium.
        .unwrap_or(Compound::Medium)
}

fn pit_state_code(pit_state: PitState) -> u8 {
    PIT_STATE_CODES
        .iter()
        .position(|candidate| *candidate == pit_state)
        .unwrap_or(0) as u8
}

fn pit_state_from_code(code: u8) -> PitState {
    PIT_STATE_CODES
        .get(code as usize)
        .copied()
        .unwrap_or(PitState::None)
}

// ---------------------------------------------------------------------------
// Encode / decode (raw bytes <-> logical D-10 frame)
// ---------------------------------------------------------------------------

/// Packs a logical frame into the shared-memory byte layout (little-endian).
/// Used by tests and by a future replay writer; infallible.
///
/// Sim-native units (R-03): temperatures Kelvin via `crate::units`, fuel
/// litres via `crate::units`, speed m/s. `session_state` has no byte home
/// (client-side concept) and reserved fields are written as zero.
pub fn encode_shm_frame(frame: &TelemetryFrame) -> [u8; SHM_STRUCT_SIZE] {
    let mut buf = [0u8; SHM_STRUCT_SIZE];
    put_i32(&mut buf, offsets::VERSION, SHM_VERSION);
    buf[offsets::SESSION_TYPE] = session_type_code(frame.session_type);
    put_i32(&mut buf, offsets::LAP_NUMBER, frame.lap_number);
    put_i16(
        &mut buf,
        offsets::POSITION,
        frame.position.min(i16::MAX as u32) as i16,
    );
    buf[offsets::SECTOR_INDEX] = frame.sector_index.clamp(0, u8::MAX as i32) as u8;
    buf[offsets::IN_PIT] = u8::from(frame.in_pit);
    buf[offsets::PIT_STATE] = pit_state_code(frame.pit_state);
    buf[offsets::FLAG_STATE] = 0; // reserved
    buf[offsets::COMPOUND] = compound_code(frame.compound);
    put_f64(&mut buf, offsets::LAP_START_ET, frame.lap_start_et as f64);
    put_f32(
        &mut buf,
        offsets::CURRENT_LAP_TIME,
        frame.current_lap_time as f32,
    );
    put_f32(&mut buf, offsets::LAST_LAP_TIME, frame.last_lap_time as f32);
    put_f32(&mut buf, offsets::LAP_PROGRESS, 0.0); // reserved
    put_f32(
        &mut buf,
        offsets::FUEL_L,
        fuel_litres(frame.fuel_level_l) as f32,
    );
    put_f32(&mut buf, offsets::SPEED_MS, frame.speed as f32);
    put_f32(
        &mut buf,
        offsets::TRACK_TEMP_K,
        celsius_to_kelvin(frame.track_temp_c) as f32,
    );
    put_f32(
        &mut buf,
        offsets::AMBIENT_TEMP_K,
        celsius_to_kelvin(frame.ambient_temp_c) as f32,
    );
    put_f32(&mut buf, offsets::WETNESS, frame.wetness as f32);
    let temps_k = temps_celsius_to_kelvin(frame.temp);
    for i in 0..WHEEL_COUNT {
        put_f32(&mut buf, offsets::WEAR + i * 4, frame.wear[i] as f32);
        put_f32(&mut buf, offsets::TEMP + i * 4, temps_k[i] as f32);
        put_f32(&mut buf, offsets::DAMPER + i * 4, frame.damper[i] as f32);
    }
    put_str(
        &mut buf,
        offsets::TRACK_NAME,
        offsets::TRACK_NAME_LEN,
        &frame.track_name,
    );
    put_str(
        &mut buf,
        offsets::CAR_NAME,
        offsets::CAR_NAME_LEN,
        &frame.car_name,
    );
    put_f64(&mut buf, offsets::SOURCE_TIME_MS, 0.0); // reserved
    buf
}

/// Unpacks the shared-memory byte layout into the logical D-10 frame.
///
/// Unit conversion happens here and ONLY through `crate::units` (R-03):
/// Kelvin tyre/track/ambient temps to Celsius, fuel passthrough, speed
/// already m/s. Errors per R-04: short buffers and unknown layout
/// versions are `AppError::Telemetry`, never a panic.
pub fn decode_shm_frame(bytes: &[u8]) -> AppResult<TelemetryFrame> {
    if bytes.len() < SHM_STRUCT_SIZE {
        return Err(AppError::telemetry(format!(
            "shared memory block too short: got {} bytes, need {SHM_STRUCT_SIZE}",
            bytes.len()
        )));
    }
    let version = get_i32(bytes, offsets::VERSION);
    if version != SHM_VERSION {
        return Err(AppError::telemetry(format!(
            "unsupported shared memory layout version: {version}"
        )));
    }
    let mut wear: Wheels = [0.0; WHEEL_COUNT];
    let mut temp_raw: Wheels = [0.0; WHEEL_COUNT];
    let mut damper: Wheels = [0.0; WHEEL_COUNT];
    for i in 0..WHEEL_COUNT {
        wear[i] = get_f32(bytes, offsets::WEAR + i * 4) as f64;
        temp_raw[i] = get_f32(bytes, offsets::TEMP + i * 4) as f64;
        damper[i] = get_f32(bytes, offsets::DAMPER + i * 4) as f64;
    }
    // R-03: the only unit conversion in the pipeline, via crate::units.
    let temp = temps_kelvin_to_celsius(temp_raw);
    Ok(TelemetryFrame {
        session_type: session_type_from_code(bytes[offsets::SESSION_TYPE]),
        // Client-side concept; a live mapping is by definition live.
        session_state: AppState::Live,
        car_name: get_str(bytes, offsets::CAR_NAME, offsets::CAR_NAME_LEN),
        track_name: get_str(bytes, offsets::TRACK_NAME, offsets::TRACK_NAME_LEN),
        lap_number: get_i32(bytes, offsets::LAP_NUMBER),
        lap_start_et: get_f64(bytes, offsets::LAP_START_ET) as u64,
        current_lap_time: get_f32(bytes, offsets::CURRENT_LAP_TIME) as f64,
        last_lap_time: get_f32(bytes, offsets::LAST_LAP_TIME) as f64,
        fuel_level_l: fuel_litres(get_f32(bytes, offsets::FUEL_L) as f64),
        wear,
        temp,
        damper,
        compound: compound_from_code(bytes[offsets::COMPOUND]),
        track_temp_c: kelvin_to_celsius(get_f32(bytes, offsets::TRACK_TEMP_K) as f64),
        ambient_temp_c: kelvin_to_celsius(get_f32(bytes, offsets::AMBIENT_TEMP_K) as f64),
        wetness: get_f32(bytes, offsets::WETNESS) as f64,
        in_pit: bytes[offsets::IN_PIT] == 1,
        pit_state: pit_state_from_code(bytes[offsets::PIT_STATE]),
        position: (get_i16(bytes, offsets::POSITION).max(0)) as u32,
        // Sim-native m/s (R-03 domain unit); km/h only for display via
        // `crate::units::speed_kmh`.
        speed: get_f32(bytes, offsets::SPEED_MS) as f64,
        sector_index: bytes[offsets::SECTOR_INDEX] as i32,
    })
}

// ---------------------------------------------------------------------------
// Live adapter: named file mapping via windows-sys (never panics, R-04)
// ---------------------------------------------------------------------------

/// Live reader for the simulator's named shared-memory mapping.
///
/// Opens `$rFactor2SharedMemoryMap$` (or a custom name) read-only and
/// copies one telemetry block per read. Mapping absence is an
/// [`AppError::Telemetry`], never a panic (R-04). Closing happens on
/// [`Drop`]. On non-Windows targets every open/read fails with a
/// telemetry error (the game only runs on Windows).
#[derive(Debug)]
pub struct ShmTelemetry {
    map_name: String,
    #[cfg(windows)]
    mapping_handle: HANDLE,
    #[cfg(windows)]
    view: *mut core::ffi::c_void,
}

impl ShmTelemetry {
    /// Opens the named mapping read-only and maps a view of it.
    pub fn open(map_name: &str) -> AppResult<Self> {
        #[cfg(windows)]
        {
            // Windows converts \ to / and drops the prefix by default
            // (RtlIsDosDeviceName_U); Local\ names are literal here, so
            // use the plain plugin name as-is.
            let wide: Vec<u16> = map_name.encode_utf16().chain(std::iter::once(0)).collect();
            let handle = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, wide.as_ptr()) };
            if handle.is_null() {
                let win32_error = unsafe { GetLastError() };
                return Err(AppError::telemetry(format!(
                    "shared memory mapping '{map_name}' not found (win32 error {win32_error})"
                )));
            }
            let view = unsafe { MapViewOfFile(handle, FILE_MAP_READ, 0, 0, 0) };
            if view.Value.is_null() {
                let win32_error = unsafe { GetLastError() };
                unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
                return Err(AppError::telemetry(format!(
                    "failed to map view of '{map_name}' (win32 error {win32_error})"
                )));
            }
            Ok(ShmTelemetry {
                map_name: map_name.to_string(),
                mapping_handle: handle,
                view: view.Value,
            })
        }

        #[cfg(not(windows))]
        {
            let _ = map_name;
            Err(AppError::telemetry(
                "LMU shared memory telemetry requires Windows",
            ))
        }
    }

    /// The mapping name this reader was opened with.
    pub fn map_name(&self) -> &str {
        &self.map_name
    }

    /// Copies one telemetry block from the mapped view and decodes it.
    /// Returns `Ok(None)` semantics via error only for hard failures;
    /// a mapped reader always yields a frame while the section lives.
    pub fn read_frame(&mut self) -> AppResult<Option<TelemetryFrame>> {
        #[cfg(windows)]
        {
            if self.view.is_null() {
                return Err(AppError::telemetry("shared memory view is not mapped"));
            }
            // The plugin section is sized far above SHM_STRUCT_SIZE; the
            // copy is bounded by the constant block length.
            let mut bytes = [0u8; SHM_STRUCT_SIZE];
            unsafe {
                std::ptr::copy_nonoverlapping(
                    self.view as *const u8,
                    bytes.as_mut_ptr(),
                    SHM_STRUCT_SIZE,
                );
            }
            Ok(Some(decode_shm_frame(&bytes)?))
        }

        #[cfg(not(windows))]
        Err(AppError::telemetry(
            "LMU shared memory telemetry requires Windows",
        ))
    }
}

impl Drop for ShmTelemetry {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            if !self.view.is_null() {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.view });
                self.view = std::ptr::null_mut();
            }
            if !self.mapping_handle.is_null() {
                windows_sys::Win32::Foundation::CloseHandle(self.mapping_handle);
                self.mapping_handle = std::ptr::null_mut();
            }
        }
    }
}

impl TelemetrySource for ShmTelemetry {
    fn next_frame(&mut self) -> AppResult<Option<TelemetryFrame>> {
        self.read_frame()
    }
}

// ---------------------------------------------------------------------------
// Tests: byte-buffer round trip mirroring the Arena shm.ts round-trip test
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use crate::domain::types::{AppState, SessionType};

    use super::*;

    /// f32 precision tolerance for converted/round-tripped float fields.
    const F32_TOLERANCE: f64 = 1e-3;
    /// A distinctive frame covering every logical field.
    fn sample_frame() -> TelemetryFrame {
        TelemetryFrame {
            session_type: SessionType::Race,
            session_state: AppState::Live,
            car_name: "Porsche 963".to_string(),
            track_name: "Sebring".to_string(),
            lap_number: 42,
            lap_start_et: 1_711_000_000_000,
            current_lap_time: 45.5,
            last_lap_time: 95.25,
            fuel_level_l: 42.5,
            wear: [0.98, 0.97, 0.96, 0.95],
            temp: [90.0, 91.0, 92.0, 93.0],
            damper: [8.5, 5.2, -2.1, -4.9],
            compound: Compound::Medium,
            track_temp_c: 38.0,
            ambient_temp_c: 26.0,
            wetness: 0.25,
            in_pit: true,
            pit_state: PitState::Entering,
            position: 3,
            speed: 72.5,
            sector_index: 1,
        }
    }

    /// Byte-buffer round trip preserving every logical field (mirror of
    /// the Arena shm.ts round-trip test; f32 fields carry a small
    /// documented tolerance, everything else is exact).
    #[test]
    fn roundtrip_preserves_every_logical_field() {
        let frame = sample_frame();
        let bytes = encode_shm_frame(&frame);
        assert_eq!(bytes.len(), SHM_STRUCT_SIZE);
        let decoded = decode_shm_frame(&bytes).expect("decode must succeed");

        assert_eq!(decoded.session_type, frame.session_type);
        assert_eq!(decoded.session_state, AppState::Live);
        assert_eq!(decoded.car_name, frame.car_name);
        assert_eq!(decoded.track_name, frame.track_name);
        assert_eq!(decoded.lap_number, frame.lap_number);
        assert_eq!(decoded.lap_start_et, frame.lap_start_et);
        assert!((decoded.current_lap_time - frame.current_lap_time).abs() < F32_TOLERANCE);
        assert!((decoded.last_lap_time - frame.last_lap_time).abs() < F32_TOLERANCE);
        assert!((decoded.fuel_level_l - frame.fuel_level_l).abs() < F32_TOLERANCE);
        for i in 0..WHEEL_COUNT {
            assert!(
                (decoded.wear[i] - frame.wear[i]).abs() < F32_TOLERANCE,
                "wear corner {i}"
            );
            assert!(
                (decoded.temp[i] - frame.temp[i]).abs() < F32_TOLERANCE,
                "temp corner {i}"
            );
            assert!(
                (decoded.damper[i] - frame.damper[i]).abs() < F32_TOLERANCE,
                "damper corner {i}"
            );
        }
        assert_eq!(decoded.compound, frame.compound);
        assert!((decoded.track_temp_c - frame.track_temp_c).abs() < F32_TOLERANCE);
        assert!((decoded.ambient_temp_c - frame.ambient_temp_c).abs() < F32_TOLERANCE);
        assert!((decoded.wetness - frame.wetness).abs() < F32_TOLERANCE);
        assert_eq!(decoded.in_pit, frame.in_pit);
        assert_eq!(decoded.pit_state, frame.pit_state);
        assert_eq!(decoded.position, frame.position);
        assert!((decoded.speed - frame.speed).abs() < F32_TOLERANCE);
        assert_eq!(decoded.sector_index, frame.sector_index);
    }

    /// Unit conversion goes through `crate::units` only: the raw block
    /// stores Kelvin, decode returns Celsius (R-03).
    #[test]
    fn decode_converts_kelvin_via_units() {
        let frame = sample_frame();
        let bytes = encode_shm_frame(&frame);
        // Raw bytes hold Kelvin (sim-native).
        let raw_track_k = get_f32(&bytes, offsets::TRACK_TEMP_K) as f64;
        assert!((raw_track_k - celsius_to_kelvin(38.0)).abs() < F32_TOLERANCE);
        // Decode returns Celsius.
        let decoded = decode_shm_frame(&bytes).expect("decode must succeed");
        assert!((decoded.track_temp_c - 38.0).abs() < F32_TOLERANCE);
        assert!((decoded.ambient_temp_c - 26.0).abs() < F32_TOLERANCE);
        assert!((decoded.temp[0] - 90.0).abs() < F32_TOLERANCE);
    }

    /// Strings are NUL-terminated and truncated at the field length.
    #[test]
    fn strings_are_nul_terminated_and_truncated() {
        let mut frame = sample_frame();
        frame.track_name = "Circuit de la Sarthe 24 Heures du Mans LongName".to_string();
        frame.car_name = "".to_string();
        let bytes = encode_shm_frame(&frame);
        let decoded = decode_shm_frame(&bytes).expect("decode must succeed");
        assert_eq!(decoded.track_name.len(), offsets::TRACK_NAME_LEN);
        assert!(decoded.track_name.starts_with("Circuit de la Sarthe"));
        assert_eq!(decoded.car_name, "");
    }

    /// Short buffers and unknown versions are telemetry errors (R-04).
    #[test]
    fn decode_rejects_short_and_unknown_buffers() {
        let short = [0u8; SHM_STRUCT_SIZE - 1];
        assert!(decode_shm_frame(&short).is_err());
        let mut bytes = encode_shm_frame(&sample_frame());
        put_i32(&mut bytes, offsets::VERSION, 99);
        match decode_shm_frame(&bytes) {
            Err(AppError::Telemetry(message)) => {
                assert!(message.contains("version"), "message: {message}");
            }
            other => panic!("expected telemetry error, got {other:?}"),
        }
    }

    /// Unknown enum codes decode defensively (practice / Medium / none).
    #[test]
    fn unknown_enum_codes_fall_back_defensively() {
        let mut bytes = encode_shm_frame(&sample_frame());
        bytes[offsets::SESSION_TYPE] = 250;
        bytes[offsets::COMPOUND] = 250;
        bytes[offsets::PIT_STATE] = 250;
        bytes[offsets::IN_PIT] = 7; // only ==1 is true
        let decoded = decode_shm_frame(&bytes).expect("decode must succeed");
        assert_eq!(decoded.session_type, SessionType::Practice);
        assert_eq!(decoded.compound, Compound::Medium);
        assert_eq!(decoded.pit_state, PitState::None);
        assert!(!decoded.in_pit);
    }

    /// Reserved fields are written as zero and never leak garbage.
    #[test]
    fn reserved_fields_are_zero() {
        let bytes = encode_shm_frame(&sample_frame());
        assert_eq!(bytes[offsets::FLAG_STATE], 0);
        assert_eq!(get_f32(&bytes, offsets::LAP_PROGRESS), 0.0);
        assert_eq!(get_f64(&bytes, offsets::SOURCE_TIME_MS), 0.0);
    }

    /// Default mapping name matches the rF2/LMU plugin constant.
    #[test]
    fn default_map_name_matches_plugin() {
        assert_eq!(DEFAULT_SHM_MAP_NAME, "$rFactor2SharedMemoryMap$");
    }

    /// A missing mapping is an `AppError::Telemetry`, never a panic (R-04).
    /// Windows-only: OpenFileMappingW does not exist elsewhere.
    #[cfg(windows)]
    #[test]
    fn mapping_absent_returns_telemetry_error() {
        let result = ShmTelemetry::open("lmu-larptimes-test-mapping-absent");
        match result {
            Err(AppError::Telemetry(message)) => {
                assert!(message.contains("not found"), "message: {message}");
            }
            other => panic!("expected telemetry error, got {other:?}"),
        }
    }
}
