//! The options a page gives, as JSON, turned into the viewer's

use dji_log_viewer::layouts::LayoutSpec;
use dji_log_viewer::panels::map::MapSources;
use dji_log_viewer::panels::{Pane, Template};
use dji_log_viewer::theme::{self, Palette, Palettes};
use dji_log_viewer::{Feature, Features, Fixed, ViewerOptions, ViewerState};
use egui::Color32;
use serde::Deserialize;
use serde_json::Value;

/// What a page gives to `createViewer`, but the callbacks, which are read apart
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct PageOptions {
    /// What `viewer.state()` gave earlier
    pub state: Option<Value>,
    pub disabled_features: Vec<Feature>,
    pub fixed: Fixed,
    pub layouts: Option<Vec<LayoutSpec>>,
    pub templates: Option<Vec<Template>>,
    pub panels: Option<Vec<Pane>>,
    pub map: Option<MapSources>,
    pub theme: Theme,
    pub dji_api: Option<DjiApi>,
}

/// The DJI API, with a key, and another URL for a proxy: browsers get no answer from the DJI API
/// itself (CORS)
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DjiApi {
    pub api_key: String,
    pub endpoint: Option<String>,
}

/// Colors over the viewer's own, by theme
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    pub dark: Tokens,
    pub light: Tokens,
}

/// Colors as `#rrggbb` or `#rrggbbaa`, each over the palette's own
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tokens {
    pub accent: Option<String>,
    pub chrome: Option<String>,
    pub bg: Option<String>,
    pub panel: Option<String>,
    pub controls: Option<String>,
    pub sunken: Option<String>,
    /// Four levels, the strongest first
    pub ink: Option<[String; 4]>,
    pub line: Option<String>,
    pub wash: Option<String>,
    pub warning: Option<String>,
    pub error: Option<String>,
    pub success: Option<String>,
}

impl Tokens {
    fn over(&self, mut palette: Palette) -> Result<Palette, String> {
        let pairs = [
            (&self.accent, &mut palette.accent),
            (&self.chrome, &mut palette.chrome),
            (&self.bg, &mut palette.bg),
            (&self.panel, &mut palette.panel),
            (&self.controls, &mut palette.controls),
            (&self.sunken, &mut palette.sunken),
            (&self.line, &mut palette.line),
            (&self.wash, &mut palette.wash),
            (&self.warning, &mut palette.warning),
            (&self.error, &mut palette.error),
            (&self.success, &mut palette.success),
        ];
        for (token, color) in pairs {
            if let Some(token) = token {
                *color = hex(token)?;
            }
        }
        if let Some(ink) = &self.ink {
            for (token, color) in ink.iter().zip(&mut palette.ink) {
                *color = hex(token)?;
            }
        }
        Ok(palette)
    }
}

/// `#rrggbb` or `#rrggbbaa`
fn hex(text: &str) -> Result<Color32, String> {
    let invalid = || format!("`{text}` is not a color: #rrggbb or #rrggbbaa");
    let digits = text.strip_prefix('#').ok_or_else(invalid)?;
    if !matches!(digits.len(), 6 | 8) || !digits.is_ascii() {
        return Err(invalid());
    }
    let byte = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).map_err(|_| invalid());
    let alpha = if digits.len() == 8 { byte(6)? } else { 255 };
    Ok(Color32::from_rgba_unmultiplied(
        byte(0)?,
        byte(2)?,
        byte(4)?,
        alpha,
    ))
}

impl PageOptions {
    pub fn from_json(json: Value) -> Result<Self, String> {
        serde_json::from_value(json).map_err(|error| format!("invalid options: {error}"))
    }

    /// The viewer's options. A state of another shape is left out: the viewer starts afresh.
    pub fn viewer(&self) -> Result<ViewerOptions, String> {
        let state = self
            .state
            .clone()
            .and_then(|state| serde_json::from_value::<ViewerState>(state).ok())
            .unwrap_or_default();
        Ok(ViewerOptions {
            palettes: Palettes {
                dark: self.theme.dark.over(theme::DARK)?,
                light: self.theme.light.over(theme::LIGHT)?,
            },
            state,
            features: Features::without(self.disabled_features.iter().copied()),
            fixed: self.fixed,
            layouts: self.layouts.clone(),
            templates: self.templates.clone(),
            panels: self.panels.clone(),
            map: self.map.clone().unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_page_sets_the_viewer() {
        let options = PageOptions::from_json(json!({
            "disabledFeatures": ["layout_edit", "export"],
            "fixed": { "units": "imperial", "theme": "dark" },
            "layouts": [{ "template": "battery" }, { "name": "Map", "panels": "map" }],
            "panels": ["map", "chart_height"],
            "map": { "vector": null, "elevation": null, "satellite": null },
            "theme": { "dark": { "accent": "#ff8800", "ink": ["#ffffff", "#ffffffcc", "#ffffff99", "#ffffff66"] } },
            "djiApi": { "apiKey": "key", "endpoint": "/keychains" },
        }))
        .unwrap();
        let viewer = options.viewer().unwrap();
        assert!(!viewer.features.has(Feature::PanelAdd));
        assert_eq!(viewer.layouts.as_ref().map(Vec::len), Some(2));
        assert_eq!(viewer.map, MapSources::none());
        assert_eq!(
            viewer.palettes.dark.accent,
            Color32::from_rgb(0xff, 0x88, 0x00)
        );
        assert_eq!(viewer.palettes.light.accent, theme::LIGHT.accent);
        assert_eq!(
            options.dji_api.unwrap().endpoint.as_deref(),
            Some("/keychains")
        );
    }

    #[test]
    fn a_mistake_is_told() {
        let error = PageOptions::from_json(json!({ "disabledFeature": [] })).unwrap_err();
        assert!(error.contains("disabledFeature"), "{error}");
        let Err(error) =
            PageOptions::from_json(json!({ "theme": { "dark": { "accent": "blue" } } }))
                .unwrap()
                .viewer()
        else {
            panic!("blue is not a color");
        };
        assert!(error.contains("blue"), "{error}");
    }

    #[test]
    fn a_state_of_another_shape_starts_afresh() {
        let options = PageOptions::from_json(json!({ "state": { "units": 42 } })).unwrap();
        assert!(options.viewer().unwrap().state.layouts.is_none());
    }
}
