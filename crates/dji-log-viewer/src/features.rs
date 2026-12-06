//! What a host switches off in a viewer, and the settings it fixes for its users

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::panels::map::Basemap;
use crate::theme;
use crate::units::Units;

/// A part of the viewer its host may switch off, by a stable name
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Feature {
    /// The tabs of the layouts
    LayoutTabs,
    /// Changing the layouts: adding, renaming, reordering and deleting them, and what is under
    /// it, the panels' members below
    LayoutEdit,
    PanelAdd,
    PanelClose,
    /// Dragging panels within a layout, and moving them to another one
    PanelMove,
    /// Showing a group of panels alone
    PanelMaximize,
    /// The playback controls and the time bar
    Timeline,
    /// The choice of the map's basemap
    BasemapSwitch,
    /// The `flight_export` command
    Export,
    /// The viewer's keys: they act only while it has the focus, and are free for the host
    /// without it
    Shortcuts,
    /// Messages over the viewer; without them, each is an [`crate::Event::Notified`] for the host
    /// to show
    Toasts,
}

impl Feature {
    pub const ALL: [Feature; 11] = [
        Feature::LayoutTabs,
        Feature::LayoutEdit,
        Feature::PanelAdd,
        Feature::PanelClose,
        Feature::PanelMove,
        Feature::PanelMaximize,
        Feature::Timeline,
        Feature::BasemapSwitch,
        Feature::Export,
        Feature::Shortcuts,
        Feature::Toasts,
    ];

    /// The group that switches it off with the others of its group
    pub fn group(self) -> Option<Feature> {
        match self {
            Feature::PanelAdd
            | Feature::PanelClose
            | Feature::PanelMove
            | Feature::PanelMaximize => Some(Feature::LayoutEdit),
            _ => None,
        }
    }
}

/// The features switched off; every one is on by default
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Features {
    pub disabled: BTreeSet<Feature>,
}

impl Features {
    /// Every feature but these
    pub fn without(disabled: impl IntoIterator<Item = Feature>) -> Self {
        Features {
            disabled: disabled.into_iter().collect(),
        }
    }

    /// Whether it is on: neither it nor its group is off
    pub fn has(&self, feature: Feature) -> bool {
        !self.disabled.contains(&feature)
            && feature
                .group()
                .is_none_or(|group| !self.disabled.contains(&group))
    }
}

/// Settings the host chose for its users: a value given here wins over the saved state, and
/// leaves the viewer's controls and the settings
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fixed {
    pub theme: Option<theme::Choice>,
    pub units: Option<Units>,
    pub basemap: Option<Basemap>,
    pub sticks: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_switches_its_members_off() {
        let features = Features::without([Feature::LayoutEdit]);
        assert!(!features.has(Feature::LayoutEdit));
        assert!(!features.has(Feature::PanelClose));
        assert!(features.has(Feature::LayoutTabs));
    }

    #[test]
    fn a_member_goes_alone() {
        let features = Features::without([Feature::PanelClose]);
        assert!(!features.has(Feature::PanelClose));
        assert!(features.has(Feature::PanelAdd));
        assert!(features.has(Feature::LayoutEdit));
    }

    #[test]
    fn features_are_named_in_snake_case() {
        let features: Features =
            serde_json::from_str(r#"{"disabled": ["layout_edit", "basemap_switch"]}"#).unwrap();
        assert_eq!(
            features,
            Features::without([Feature::LayoutEdit, Feature::BasemapSwitch])
        );
    }
}
