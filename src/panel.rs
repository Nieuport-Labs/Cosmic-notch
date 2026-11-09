// SPDX-License-Identifier: GPL-3.0-only

//! Where the top panel is, so the compact island sits inside it.

use cosmic::applet::cosmic_panel_config::{AutoHide, CosmicPanelOuput, PanelAnchor, PanelSize};
use cosmic::cosmic_config::{self, CosmicConfigEntry, cosmic_config_derive::CosmicConfigEntry};

pub const PANEL_CONFIG_ID: &str = "com.system76.CosmicPanel.Panel";

/// Gap between the panel edges and the compact island.
const INSET: u32 = 4;

/// The keys of the panel's config the island depends on. Read on their own
/// because cosmic-panel-config links a different cosmic-config than ours.
#[derive(Debug, Clone, PartialEq, CosmicConfigEntry)]
#[version = 1]
pub struct PanelKeys {
    pub anchor: PanelAnchor,
    pub anchor_gap: bool,
    pub margin: u16,
    pub size: PanelSize,
    pub padding: u32,
    pub output: CosmicPanelOuput,
    pub autohide: AutoHide,
    pub keep_style_on_maximize: bool,
}

impl Default for PanelKeys {
    fn default() -> Self {
        Self {
            anchor: PanelAnchor::Top,
            anchor_gap: false,
            margin: 0,
            size: PanelSize::S,
            padding: 0,
            output: CosmicPanelOuput::All,
            autohide: AutoHide::Never,
            keep_style_on_maximize: false,
        }
    }
}

impl PanelKeys {
    pub fn load() -> Self {
        crate::config::load(PANEL_CONFIG_ID, Self::VERSION)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PanelGeometry {
    /// Distance from the top of the output to the top of the island.
    pub top: u32,
    /// The same where a maximized window is in front: the panel then drops
    /// its gap to the edge (as cosmic-panel's `maximize` does).
    pub top_maximized: u32,
    /// Height of the compact island.
    pub compact_height: u32,
    /// Outputs the panel is shown on.
    pub output: CosmicPanelOuput,
}

impl PanelGeometry {
    pub fn load() -> Self {
        Self::from_keys(&PanelKeys::load())
    }

    pub fn from_keys(keys: &PanelKeys) -> Self {
        if !matches!(keys.anchor, PanelAnchor::Top) {
            // No top panel: hang the island from the top edge of the output.
            return Self {
                top: INSET,
                top_maximized: INSET,
                compact_height: 32,
                output: keys.output.clone(),
            };
        }
        let gap = if keys.anchor_gap {
            u32::from(keys.margin)
        } else {
            0
        };
        let thickness = keys.size.get_applet_icon_size_with_padding(true) + 2 * keys.padding;
        let compact_height = thickness.saturating_sub(2 * INSET).max(20);
        let inside = thickness.saturating_sub(compact_height) / 2;
        // An autohiding panel, or one told to, keeps its style over maximized windows.
        let keeps_style = keys.keep_style_on_maximize || !matches!(keys.autohide, AutoHide::Never);
        Self {
            top: gap + inside,
            top_maximized: if keeps_style { gap + inside } else { inside },
            compact_height,
            output: keys.output.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_panel_with_gap() {
        let g = PanelGeometry::from_keys(&PanelKeys {
            anchor_gap: true,
            margin: 4,
            ..PanelKeys::default()
        });
        // S panel: 20 px icon + 2 × 10 px padding = 40 px, island inset by 4 px.
        assert_eq!(g.compact_height, 32);
        assert_eq!(g.top, 8);
        // Over a maximized window the panel touches the edge, and the island moves up with it.
        assert_eq!(g.top_maximized, 4);
    }

    #[test]
    fn panel_keeping_its_style_keeps_the_gap() {
        let g = PanelGeometry::from_keys(&PanelKeys {
            anchor_gap: true,
            margin: 4,
            keep_style_on_maximize: true,
            ..PanelKeys::default()
        });
        assert_eq!(g.top_maximized, g.top);
    }

    #[test]
    fn bottom_panel_hangs_from_top_edge() {
        let g = PanelGeometry::from_keys(&PanelKeys {
            anchor: PanelAnchor::Bottom,
            ..PanelKeys::default()
        });
        assert_eq!(g.top, INSET);
    }
}
