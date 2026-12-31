//! Track maps: micro-sector indices grouped into corners, each corner naming
//! the dominant load wheel.
//!
//! Rust port of the Arena golden reference `src/lib/domain/trackmap.ts`
//! (1:1 data and lookup behaviour). Micro-sector arrays in the archive are 24
//! samples per lap (contract note D-11); the Le Mans map covers 9 corners.

use serde::{Deserialize, Serialize};

/// Micro-sectors per lap on the default map.
pub const DEFAULT_MICRO_SECTORS: usize = 24;

/// Wheel vector order is fixed everywhere (D-10): FL, FR, RL, RR.
pub const WHEEL_FL: usize = 0;
/// Front-right wheel index.
pub const WHEEL_FR: usize = 1;
/// Rear-left wheel index.
pub const WHEEL_RL: usize = 2;
/// Rear-right wheel index.
pub const WHEEL_RR: usize = 3;

/// Human labels for the wheel vector order.
pub const WHEEL_LABELS: [&str; 4] = ["FL", "FR", "RL", "RR"];

/// Track name of the generic fallback map.
pub const GENERIC_TRACK_NAME: &str = "Generic circuit";

/// One corner: a micro-sector index range plus the wheel that carries the
/// dominant load through it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CornerDef {
    /// Corner display name.
    pub name: String,
    /// First micro-sector index of the corner.
    pub from_ms: usize,
    /// Last micro-sector index of the corner (inclusive).
    pub to_ms: usize,
    /// Dominant load wheel: 0 FL, 1 FR, 2 RL, 3 RR.
    pub dominant_wheel: usize,
}

/// A track map: corner grouping over the micro-sector ring plus the
/// micro-sector indices at which sectors 2 and 3 begin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackMap {
    /// Track display name.
    pub track: String,
    /// Micro-sectors per lap for this track.
    pub micro_sectors: usize,
    /// Micro-sector index at which sector 2 and sector 3 start.
    pub sector_splits: [usize; 2],
    /// Corners in map order.
    pub corners: Vec<CornerDef>,
}

/// Circuit de la Sarthe (Le Mans): 9 corners over 24 micro-sectors.
///
/// Data is the Arena golden reference, kept index-for-index.
pub fn le_sarthe() -> TrackMap {
    TrackMap {
        track: "Circuit de la Sarthe".to_string(),
        micro_sectors: 24,
        sector_splits: [8, 16],
        corners: vec![
            CornerDef {
                name: "Dunlop".to_string(),
                from_ms: 0,
                to_ms: 1,
                dominant_wheel: WHEEL_FL,
            },
            CornerDef {
                name: "Forest Esses".to_string(),
                from_ms: 2,
                to_ms: 3,
                dominant_wheel: WHEEL_FR,
            },
            CornerDef {
                name: "Tertre Rouge".to_string(),
                from_ms: 4,
                to_ms: 4,
                dominant_wheel: WHEEL_RL,
            },
            CornerDef {
                name: "Mulsanne Corner".to_string(),
                from_ms: 7,
                to_ms: 7,
                dominant_wheel: WHEEL_FR,
            },
            CornerDef {
                name: "Indianapolis".to_string(),
                from_ms: 10,
                to_ms: 10,
                dominant_wheel: WHEEL_FR,
            },
            CornerDef {
                name: "Arnage".to_string(),
                from_ms: 13,
                to_ms: 13,
                dominant_wheel: WHEEL_FL,
            },
            CornerDef {
                name: "Porsche Curves 1".to_string(),
                from_ms: 16,
                to_ms: 17,
                dominant_wheel: WHEEL_FR,
            },
            CornerDef {
                name: "Porsche Curves 2".to_string(),
                from_ms: 19,
                to_ms: 20,
                dominant_wheel: WHEEL_FL,
            },
            CornerDef {
                name: "Ford Chicane".to_string(),
                from_ms: 22,
                to_ms: 23,
                dominant_wheel: WHEEL_FR,
            },
        ],
    }
}

/// Generic circuit fallback: eight evenly spread turns over 24 micro-sectors.
pub fn generic() -> TrackMap {
    generic_with_track(GENERIC_TRACK_NAME)
}

/// Generic geometry under a specific track name (matches the TS spread of
/// `{ ...GENERIC, track }` entries for Sebring, Monza, Spa and Fuji).
pub fn generic_with_track(track: &str) -> TrackMap {
    TrackMap {
        track: track.to_string(),
        micro_sectors: DEFAULT_MICRO_SECTORS,
        sector_splits: [8, 16],
        corners: vec![
            CornerDef {
                name: "Turn 1".to_string(),
                from_ms: 0,
                to_ms: 1,
                dominant_wheel: WHEEL_FR,
            },
            CornerDef {
                name: "Turn 2".to_string(),
                from_ms: 3,
                to_ms: 4,
                dominant_wheel: WHEEL_FL,
            },
            CornerDef {
                name: "Turn 3".to_string(),
                from_ms: 6,
                to_ms: 6,
                dominant_wheel: WHEEL_FR,
            },
            CornerDef {
                name: "Turn 4".to_string(),
                from_ms: 8,
                to_ms: 9,
                dominant_wheel: WHEEL_FL,
            },
            CornerDef {
                name: "Turn 5".to_string(),
                from_ms: 11,
                to_ms: 12,
                dominant_wheel: WHEEL_FR,
            },
            CornerDef {
                name: "Turn 6".to_string(),
                from_ms: 14,
                to_ms: 15,
                dominant_wheel: WHEEL_RL,
            },
            CornerDef {
                name: "Turn 7".to_string(),
                from_ms: 17,
                to_ms: 18,
                dominant_wheel: WHEEL_RR,
            },
            CornerDef {
                name: "Turn 8".to_string(),
                from_ms: 20,
                to_ms: 21,
                dominant_wheel: WHEEL_FR,
            },
        ],
    }
}

/// Named tracks with a mapped geometry; anything else falls back to the
/// generic map under the requested (or generic) name.
pub fn track_map(track: &str) -> TrackMap {
    match track {
        "Circuit de la Sarthe" => le_sarthe(),
        "Sebring International Raceway"
        | "Autodromo Nazionale Monza"
        | "Circuit de Spa-Francorchamps"
        | "Fuji Speedway" => generic_with_track(track),
        "" => generic(),
        other => generic_with_track(other),
    }
}

/// The corner covering a micro-sector index, if any (`None` for the straight
/// gaps between corner groups). First match in map order wins (TS `find`).
pub fn corner_at_micro_sector(map: &TrackMap, index: usize) -> Option<&CornerDef> {
    map.corners
        .iter()
        .find(|c| index >= c.from_ms && index <= c.to_ms)
}

/// The 1-based classic sector a micro-sector index belongs to
/// (1 until the first split, 2 until the second, 3 afterwards).
pub fn sector_of_micro_sector(map: &TrackMap, index: usize) -> u8 {
    if index < map.sector_splits[0] {
        return 1;
    }
    if index < map.sector_splits[1] {
        return 2;
    }
    3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_sarthe_has_nine_corners_over_24_micro_sectors() {
        let map = le_sarthe();
        assert_eq!(map.track, "Circuit de la Sarthe");
        assert_eq!(map.micro_sectors, 24);
        assert_eq!(map.corners.len(), 9);
        assert_eq!(map.sector_splits, [8, 16]);
        assert_eq!(map.corners[0].name, "Dunlop");
        assert_eq!(map.corners[0].dominant_wheel, WHEEL_FL);
        assert_eq!(map.corners[8].name, "Ford Chicane");
        assert_eq!(map.corners[8].from_ms, 22);
        assert_eq!(map.corners[8].to_ms, 23);
    }

    #[test]
    fn registry_maps_named_tracks() {
        assert_eq!(track_map("Circuit de la Sarthe"), le_sarthe());
        let sebring = track_map("Sebring International Raceway");
        assert_eq!(sebring.track, "Sebring International Raceway");
        assert_eq!(sebring.corners, generic().corners); // generic geometry
        assert_eq!(track_map("Autodromo Nazionale Monza").corners.len(), 8);
        assert_eq!(track_map("Circuit de Spa-Francorchamps").corners.len(), 8);
        assert_eq!(track_map("Fuji Speedway").corners.len(), 8);
    }

    #[test]
    fn unknown_tracks_fall_back_to_generic() {
        let map = track_map("Imola");
        assert_eq!(map.track, "Imola");
        assert_eq!(map.corners, generic().corners);
        assert_eq!(track_map("").track, GENERIC_TRACK_NAME);
    }

    #[test]
    fn corner_lookup_first_match_in_map_order() {
        let map = le_sarthe();
        assert_eq!(
            corner_at_micro_sector(&map, 0).map(|c| c.name.as_str()),
            Some("Dunlop")
        );
        assert_eq!(
            corner_at_micro_sector(&map, 1).map(|c| c.name.as_str()),
            Some("Dunlop")
        );
        assert_eq!(
            corner_at_micro_sector(&map, 4).map(|c| c.name.as_str()),
            Some("Tertre Rouge")
        );
        assert_eq!(
            corner_at_micro_sector(&map, 23).map(|c| c.name.as_str()),
            Some("Ford Chicane")
        );
        // Straight gaps between corner groups have no corner.
        assert!(corner_at_micro_sector(&map, 5).is_none());
        assert!(corner_at_micro_sector(&map, 9).is_none());
    }

    #[test]
    fn sector_splits_are_aligned_with_sector_summary() {
        let map = le_sarthe();
        assert_eq!(sector_of_micro_sector(&map, 0), 1);
        assert_eq!(sector_of_micro_sector(&map, 7), 1);
        assert_eq!(sector_of_micro_sector(&map, 8), 2);
        assert_eq!(sector_of_micro_sector(&map, 15), 2);
        assert_eq!(sector_of_micro_sector(&map, 16), 3);
        assert_eq!(sector_of_micro_sector(&map, 23), 3);
    }

    #[test]
    fn track_map_serializes_to_json() {
        let json = serde_json::to_string(&le_sarthe()).expect("serialize");
        let back: TrackMap = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, le_sarthe());
    }
}
