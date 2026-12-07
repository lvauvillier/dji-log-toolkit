//! The settings window: the theme, the units, the map's imagery and the DJI API key

use egui::{CornerRadius, Frame, Margin, Ui};

use crate::key::{self, Stored};
use dji_log_viewer::panels::map::TileServer;
use dji_log_viewer::theme;
use dji_log_viewer::ui::icons::Icon;
use dji_log_viewer::ui::widgets::{self, Kind};
use dji_log_viewer::units::Units;

/// Where the key stands
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyState {
    Loading,
    Missing,
    Set(Stored),
    Failed(String),
}

#[derive(Default)]
pub struct Settings {
    pub open: bool,
    /// The key being typed
    pub draft: String,
    /// Why the window opened: a log waiting for its keys
    pub note: Option<String>,
    /// The imagery server being typed: its URL and its credit
    pub imagery_url: String,
    pub imagery_credit: String,
}

/// What the user asked for
pub enum Action {
    Save(String),
    Remove,
    /// Back to the layouts of the first launch
    ResetLayouts,
    /// The map's imagery from this server, or from the viewer's own with none
    Imagery(Option<TileServer>),
}

const DEVELOPER: &str = "https://developer.dji.com/user";

pub fn ui(
    settings: &mut Settings,
    key: &KeyState,
    imagery: Option<&TileServer>,
    units: &mut Units,
    choice: &mut theme::Choice,
    busy: bool,
    ctx: &egui::Context,
) -> Option<Action> {
    if !settings.open {
        return None;
    }
    let mut action = None;
    let response = egui::Modal::new(egui::Id::unique("settings"))
        .frame(widgets::dialog_frame())
        .show(ctx, |ui| {
            ui.set_width(440.0);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Settings")
                        .font(theme::semibold(16.0))
                        .color(theme::ink()),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::compact_icon_button(ui, Icon::Close, "Close (Esc)").clicked() {
                        ui.close();
                    }
                });
            });
            ui.add_space(16.0);
            widgets::section_label(ui, "Theme");
            ui.add_space(6.0);
            let labels = theme::Choice::ALL.map(theme::Choice::label);
            let selected = theme::Choice::ALL
                .iter()
                .position(|c| c == choice)
                .unwrap_or(0);
            if let Some(index) = widgets::segmented(ui, &labels, selected) {
                *choice = theme::Choice::ALL[index];
            }
            ui.add_space(20.0);
            widgets::section_label(ui, "Units");
            ui.add_space(6.0);
            let labels = Units::ALL.map(Units::label);
            let selected = Units::ALL.iter().position(|u| u == units).unwrap_or(0);
            if let Some(index) = widgets::segmented(ui, &labels, selected) {
                *units = Units::ALL[index];
            }
            ui.add_space(20.0);
            widgets::section_label(ui, "Layouts");
            ui.add_space(6.0);
            if widgets::button(ui, Kind::Secondary, None, "Restore the default layouts").clicked() {
                action = Some(Action::ResetLayouts);
            }
            ui.add_space(20.0);
            widgets::section_label(ui, "Map imagery");
            ui.add_space(6.0);
            if let Some(chosen) = imagery_ui(ui, settings, imagery) {
                action = Some(Action::Imagery(chosen));
            }
            ui.add_space(20.0);
            widgets::section_label(ui, "DJI API key");
            ui.add_space(8.0);
            if let Some(note) = &settings.note {
                notice(ui, note);
                ui.add_space(8.0);
            }
            ui.label(
                egui::RichText::new(
                    "Logs of version 13 and later, written by the recent DJI apps, are encrypted. \
                     Their keys come from DJI, fetched with an API key that DJI gives for free: \
                     create an app of type Open API on DJI Developer, then copy its App Key.",
                )
                .color(theme::ink_2()),
            );
            ui.hyperlink_to(
                egui::RichText::new("Open DJI Developer").color(theme::accent()),
                DEVELOPER,
            );
            ui.add_space(12.0);

            let input = ui.add(
                egui::TextEdit::singleline(&mut settings.draft)
                    .password(true)
                    .hint_text("App Key")
                    .font(theme::mono(13.0))
                    .margin(Margin::symmetric(10, 7))
                    .desired_width(f32::INFINITY),
            );
            let typed = key::clean(&settings.draft);
            let submitted = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(6.0);
            status(ui, key);
            ui.add_space(14.0);

            ui.horizontal(|ui| {
                ui.add_enabled_ui(typed.is_some() && !busy, |ui| {
                    if widgets::button(ui, Kind::Primary, None, "Save the key").clicked()
                        || submitted
                    {
                        action = typed.clone().map(Action::Save);
                    }
                });
                let removable = matches!(key, KeyState::Set(Stored::Keychain | Stored::Browser));
                if removable && widgets::button(ui, Kind::Quiet, None, "Remove the key").clicked() {
                    action = Some(Action::Remove);
                }
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(
                    "The key is personal: it stays on this device and goes to DJI only.",
                )
                .font(theme::body(12.0))
                .color(theme::ink_3()),
            );
        });
    if response.should_close() {
        settings.open = false;
        settings.note = None;
    }
    if action.is_some() {
        settings.draft.clear();
    }
    action
}

/// The imagery in use, and a server to use instead: `Some(None)` goes back to the viewer's own
fn imagery_ui(
    ui: &mut Ui,
    settings: &mut Settings,
    imagery: Option<&TileServer>,
) -> Option<Option<TileServer>> {
    let mut chosen = None;
    let current = match imagery {
        Some(server) => format!("From {}.", server.credit),
        None => "None: the land is drawn in a plain color.".to_owned(),
    };
    ui.label(egui::RichText::new(current).color(theme::ink_2()));
    ui.add_space(8.0);
    let field = |ui: &mut Ui, text: &mut String, hint: &str| {
        ui.add(
            egui::TextEdit::singleline(text)
                .hint_text(hint)
                .font(theme::mono(13.0))
                .margin(Margin::symmetric(10, 7))
                .desired_width(f32::INFINITY),
        );
    };
    field(ui, &mut settings.imagery_url, "https://…/{z}/{x}/{y}.jpg");
    ui.add_space(6.0);
    field(ui, &mut settings.imagery_credit, "Credit, as its terms ask");
    ui.add_space(8.0);
    let url = settings.imagery_url.trim();
    let valid = is_tile_url(url);
    ui.horizontal(|ui| {
        ui.add_enabled_ui(valid, |ui| {
            if widgets::button(ui, Kind::Secondary, None, "Use this imagery").clicked() {
                let credit = match settings.imagery_credit.trim() {
                    "" => host_of(url),
                    credit => credit.to_owned(),
                };
                chosen = Some(Some(TileServer::new(url, credit)));
            }
        });
        if widgets::button(ui, Kind::Quiet, None, "Back to the default").clicked() {
            chosen = Some(None);
        }
    });
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(
            "Raster tiles of 256 pixels in Web Mercator, with {z}, {x} and {y} in the URL.",
        )
        .font(theme::body(12.0))
        .color(theme::ink_3()),
    );
    if chosen.is_some() {
        settings.imagery_url.clear();
        settings.imagery_credit.clear();
    }
    chosen
}

/// A URL of map tiles: on the web, with the tile's zoom, column and row in it
fn is_tile_url(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://"))
        && ["{z}", "{x}", "{y}"].iter().all(|part| url.contains(part))
}

/// The host of a URL, the credit of a server given none
pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split('/').next().unwrap_or(rest).to_owned()
}

fn status(ui: &mut Ui, key: &KeyState) {
    let (text, color) = match key {
        KeyState::Loading => ("Reading the key…".to_owned(), theme::ink_3()),
        KeyState::Missing => ("No key is set.".to_owned(), theme::ink_3()),
        KeyState::Set(stored) => (format!("A key is set, kept in {stored}."), theme::success()),
        KeyState::Failed(error) => (
            format!("The key could not be read: {error}."),
            theme::error(),
        ),
    };
    ui.label(
        egui::RichText::new(text)
            .font(theme::body(12.0))
            .color(color),
    );
}

fn notice(ui: &mut Ui, text: &str) {
    Frame::new()
        .fill(theme::warning().gamma_multiply(0.12))
        .corner_radius(CornerRadius::same(theme::CONTROL_RADIUS))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(text).color(theme::warning()));
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_url_has_its_zoom_column_and_row_and_credits_its_host() {
        assert!(is_tile_url("https://tiles.example.org/{z}/{x}/{y}.jpg"));
        assert!(!is_tile_url("https://tiles.example.org/{z}/{x}.jpg"));
        assert!(!is_tile_url("file:///{z}/{x}/{y}.jpg"));
        assert_eq!(
            host_of("https://tiles.example.org/{z}/{x}/{y}.jpg"),
            "tiles.example.org"
        );
    }
}
