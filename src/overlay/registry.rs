// src/overlay/registry.rs
//! Panel registry runtime: `design/panels.json` is the SINGLE SOURCE OF
//! TRUTH (docs/UI-ARCH.md section 4). No panel list is hard-coded anywhere:
//! the shell, the settings surface and the view dispatch all iterate this
//! parsed registry. Adding a panel = one JSON entry + one view arm.

use serde::Deserialize;

use crate::error::AppError;

/// The embedded registry, loaded at compile time from the design contract.
pub const PANEL_REGISTRY_JSON: &str = include_str!("../../design/panels.json");

/// One registry entry (`design/panels.json` object, camelCase keys).
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PanelDef {
    /// Stable panel id used for dispatch, profiles and settings.
    pub id: String,
    /// Human display name.
    pub name: String,
    /// Lucide icon id (see `crate::overlay::icons`).
    pub icon: String,
    /// Settings grouping category.
    pub category: String,
    /// Surfaces the panel is registered for.
    pub surfaces: Vec<PanelSurface>,
    /// Default compact size on the overlay surface.
    pub size: PanelSize,
    /// Dashboard route that owns the detailed view.
    #[serde(rename = "drillDown")]
    pub drill_down: String,
    /// Declared state fields (documentation contract).
    pub state_schema: Vec<String>,
    /// Declared data dependencies (documentation contract).
    pub data_deps: Vec<String>,
    /// Declared refresh cadence in milliseconds (0 = on demand).
    pub refresh_ms: u64,
}

/// Surface a panel is registered on.
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PanelSurface {
    /// Compact in-game overlay surface.
    Overlay,
    /// Web dashboard surface.
    Dashboard,
}

/// Default overlay footprint of a panel.
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PanelSize {
    /// Single value strip.
    Sm,
    /// 3-4 value block.
    Md,
    /// Larger block (plots, timelines, tables).
    Lg,
}

impl PanelSize {
    /// Default inner size (egui points) of a window with this footprint.
    pub fn default_size(self) -> [f32; 2] {
        match self {
            PanelSize::Sm => [140.0, 52.0],
            PanelSize::Md => [210.0, 92.0],
            PanelSize::Lg => [300.0, 168.0],
        }
    }
}

/// Parsed registry root.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelRegistry {
    /// Registry entries in file order.
    pub panels: Vec<PanelDef>,
}

impl PanelRegistry {
    /// Parses registry JSON; failures are `AppError::Config` (R-04, R-05).
    pub fn parse(json: &str) -> Result<Self, AppError> {
        let raw: RawRegistry = serde_json::from_str(json)
            .map_err(|e| AppError::config(format!("panels.json parse: {e}")))?;
        if raw.panels.is_empty() {
            return Err(AppError::config("panels.json contains no panels"));
        }
        for (index, panel) in raw.panels.iter().enumerate() {
            if panel.id.is_empty() || panel.name.is_empty() {
                return Err(AppError::config(format!(
                    "panels.json entry {index} has an empty id or name"
                )));
            }
            if panel.surfaces.is_empty() {
                return Err(AppError::config(format!(
                    "panels.json entry {} has no surfaces",
                    panel.id
                )));
            }
        }
        Ok(PanelRegistry { panels: raw.panels })
    }

    /// Parses the embedded contract file.
    pub fn embedded() -> Result<Self, AppError> {
        Self::parse(PANEL_REGISTRY_JSON)
    }

    /// Panel definition by id.
    pub fn get(&self, id: &str) -> Option<&PanelDef> {
        self.panels.iter().find(|p| p.id == id)
    }

    /// Ordered ids (file order).
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.panels.iter().map(|p| p.id.as_str())
    }

    /// Panels registered for the overlay surface, in file order.
    pub fn overlay_panels(&self) -> impl Iterator<Item = &PanelDef> {
        self.panels
            .iter()
            .filter(|p| p.surfaces.contains(&PanelSurface::Overlay))
    }

    /// The requested panel order, falling back to registry order and
    /// skipping unknown ids (the runtime never hard-codes a panel list).
    pub fn resolve_order<'a>(&'a self, requested: &'a [String]) -> Vec<&'a PanelDef> {
        if requested.is_empty() {
            return self.panels.iter().collect();
        }
        requested
            .iter()
            .filter_map(|id| self.get(id))
            .collect::<Vec<_>>()
    }
}

/// Raw JSON root (the `$comment` key is ignored by serde).
#[derive(Deserialize, Debug, Clone, PartialEq)]
struct RawRegistry {
    panels: Vec<PanelDef>,
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// The embedded registry parses and carries the contract entries
    /// (id count matches the raw file so a registry edit is caught here).
    #[test]
    fn embedded_registry_parses_with_every_entry() {
        let registry = PanelRegistry::embedded().expect("embedded registry must parse");
        let raw_entries = PANEL_REGISTRY_JSON.matches("\"id\"").count();
        assert!(
            registry.panels.len() >= 20,
            "expected the full contract registry, got {}",
            registry.panels.len()
        );
        assert_eq!(
            registry.panels.len(),
            raw_entries,
            "parsed entries must match the raw file id count"
        );
        // Entries carry complete contract metadata.
        for panel in &registry.panels {
            assert!(!panel.category.is_empty(), "{}: category", panel.id);
            assert!(!panel.icon.is_empty(), "{}: icon", panel.id);
            assert!(!panel.state_schema.is_empty(), "{}: stateSchema", panel.id);
            assert!(!panel.data_deps.is_empty(), "{}: dataDeps", panel.id);
            assert!(
                panel.drill_down.starts_with('/'),
                "{}: drillDown route",
                panel.id
            );
        }
    }

    /// The strategy/pace/session families are registered with the expected
    /// surfaces (spot checks from docs/UI-ARCH.md section 4).
    #[test]
    fn registry_surface_flags_match_the_contract() {
        let registry = PanelRegistry::embedded().unwrap();
        let fuel = registry.get("fuel").expect("fuel registered");
        assert!(fuel.surfaces.contains(&PanelSurface::Overlay));
        assert_eq!(fuel.size, PanelSize::Md);
        assert_eq!(fuel.refresh_ms, 1000);

        let archive = registry.get("archive-table").expect("archive registered");
        assert!(!archive.surfaces.contains(&PanelSurface::Overlay));
        assert_eq!(archive.size, PanelSize::Lg);

        assert_eq!(registry.get("delta").unwrap().size, PanelSize::Sm);
        assert!(registry.overlay_panels().count() >= 15);
    }

    /// Resolve order keeps requested order, skips unknown ids and falls
    /// back to registry order for an empty request.
    #[test]
    fn resolve_order_handles_requested_unknown_and_empty() {
        let registry = PanelRegistry::embedded().unwrap();
        let requested = vec![
            "flag".to_string(),
            "fuel".to_string(),
            "not-a-panel".to_string(),
        ];
        let resolved = registry.resolve_order(&requested);
        let ids: Vec<&str> = resolved.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["flag", "fuel"]);

        let fallback = registry.resolve_order(&[]);
        assert_eq!(fallback.len(), registry.panels.len());
    }

    /// Malformed registries are `AppError::Config`, never a panic (R-04).
    #[test]
    fn malformed_registry_is_a_config_error() {
        assert!(PanelRegistry::parse("not json").is_err());
        assert!(PanelRegistry::parse("{\"panels\": []}").is_err());
        let no_surfaces = r#"{"panels": [{
            "id": "x", "name": "X", "icon": "flag", "category": "C",
            "surfaces": [], "size": "sm", "drillDown": "/x",
            "stateSchema": ["a"], "dataDeps": ["b"], "refreshMs": 1000
        }]}"#;
        assert!(PanelRegistry::parse(no_surfaces).is_err());
    }
}
