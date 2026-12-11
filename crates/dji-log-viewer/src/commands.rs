//! The viewer's own commands, beside the session's: its layouts, theme, units and map imagery. A host
//! runs them as it runs the session's, with [`crate::Viewer::execute`].

use flight_session::{CommandSpec, Effects, Requires};
use serde_json::{json, Value};

const VIEW: Effects = Effects::VIEW.union(Effects::IDEMPOTENT);

fn choice(name: &str, values: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": { name: { "type": "string", "enum": values } },
        "required": [name],
    })
}

/// What may show over the map, by its name in `map_view_set`
pub(crate) const MAP_OVERLAYS: [&str; 8] = [
    "status",
    "values",
    "attitude",
    "battery",
    "obstacles",
    "gimbal",
    "traffic",
    "sticks",
];

pub(crate) static COMMANDS: [CommandSpec; 7] = [
    CommandSpec {
        id: "layout_list",
        title: "List the layouts",
        summary: "The layouts, by name and template, and the index of the open one.",
        effects: Effects::IDEMPOTENT,
        requires: Requires::Nothing,
        params: || json!({ "type": "object", "properties": {} }),
    },
    CommandSpec {
        id: "layout_open",
        title: "Open a layout",
        summary: "Opens the layout at `index`, as layout_list gives them.",
        effects: VIEW,
        requires: Requires::Nothing,
        params: || {
            json!({
                "type": "object",
                "properties": { "index": { "type": "integer", "minimum": 0 } },
                "required": ["index"],
            })
        },
    },
    CommandSpec {
        id: "layout_add",
        title: "Add a layout",
        summary: "Adds a layout after the others and opens it: a template, panels, or both, the \
                  template to reset them to. Gives its index.",
        effects: Effects::VIEW,
        requires: Requires::Nothing,
        params: || {
            json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "template": {
                        "type": "string",
                        "enum": ["flight", "battery", "controls", "navigation"],
                    },
                    "panels": {
                        "description": "A panel by its id (\"map\"), or a group: \
                                        {\"row\": [...], \"shares\": [3, 1]}, \
                                        {\"column\": [...]}, {\"tabs\": [...]}, {\"grid\": [...]}",
                    },
                },
            })
        },
    },
    CommandSpec {
        id: "theme_set",
        title: "Set the theme",
        summary: "Dark, light, or the system's.",
        effects: VIEW,
        requires: Requires::Nothing,
        params: || choice("theme", &["dark", "light", "system"]),
    },
    CommandSpec {
        id: "units_set",
        title: "Set the units",
        summary: "Metric, metric with speeds in km/h, or imperial.",
        effects: VIEW,
        requires: Requires::Nothing,
        params: || choice("units", &["metric", "kmh", "imperial"]),
    },
    CommandSpec {
        id: "map_imagery_set",
        title: "Set the map's imagery",
        summary: "The tile server of the imagery draped on the land: `url` with {z}, {x} and {y} \
                  in it, `credit` and `credit_url` as its terms ask, `tile_size` (256) and \
                  `max_zoom` (19); null for none, the land in a plain color. The land is \
                  fetched again.",
        effects: VIEW,
        requires: Requires::Nothing,
        params: || {
            json!({
                "type": "object",
                "properties": {
                    "imagery": {
                        "type": ["object", "null"],
                        "properties": {
                            "url": { "type": "string" },
                            "credit": { "type": "string" },
                            "credit_url": { "type": "string" },
                            "tile_size": { "type": "integer", "minimum": 1 },
                            "max_zoom": { "type": "integer", "minimum": 0, "maximum": 24 },
                        },
                        "required": ["url", "credit"],
                    },
                },
                "required": ["imagery"],
            })
        },
    },
    CommandSpec {
        id: "map_view_set",
        title: "Set the map's view",
        summary: "In 3D or in 2D (`three_d`), its camera (`camera`), and what shows over it: the \
                  status bar, the values, the attitude, the battery, the obstacles, the gimbal, \
                  the air traffic and the sticks. What is not given stays as it is.",
        effects: VIEW,
        requires: Requires::Nothing,
        params: || {
            let mut properties = serde_json::Map::new();
            properties.insert("three_d".into(), json!({ "type": "boolean" }));
            properties.insert(
                "camera".into(),
                json!({ "type": "string", "enum": ["free", "follow", "fpv", "pilot"] }),
            );
            for overlay in MAP_OVERLAYS {
                properties.insert(overlay.into(), json!({ "type": "boolean" }));
            }
            json!({ "type": "object", "properties": properties })
        },
    },
];

/// Every command a host can run on a viewer: the session's, then the viewer's
pub fn commands() -> impl Iterator<Item = &'static CommandSpec> {
    flight_session::commands().chain(COMMANDS.iter())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn ids_are_unique_and_in_snake_case() {
        let ids: Vec<&str> = commands().map(|spec| spec.id).collect();
        let unique: BTreeSet<&str> = ids.iter().copied().collect();
        assert_eq!(ids.len(), unique.len());
        for id in ids {
            assert!(
                id.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                "{id}"
            );
        }
    }
}
