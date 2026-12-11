//! The settings window: a page per subject, chosen in a sidebar. General: the theme, the units
//! and the layouts. Map: the hints over it and the Mapbox token, whose imagery, map and buildings
//! it shows in place of the viewer's own. DJI API key: what opens the encrypted logs.

use egui::{Align, CornerRadius, Frame, Layout, Margin, Rect, Sense, Stroke, Ui, UiBuilder, Vec2};

use crate::key::{self, Stored};
use dji_log_viewer::panels::map::{MapSources, TileServer};
use dji_log_viewer::theme;
use dji_log_viewer::ui::icons::{self, Icon};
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

/// A page of the window
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Page {
    #[default]
    General,
    Map,
    Key,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Map => "Map",
            Page::Key => "DJI API key",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Page::General => Icon::Settings,
            Page::Map => Icon::Map,
            Page::Key => Icon::Key,
        }
    }
}

/// The pages under their headings, in the sidebar
const SIDEBAR: [(&str, &[Page]); 2] = [
    ("Preferences", &[Page::General, Page::Map]),
    ("Logs", &[Page::Key]),
];

#[derive(Default)]
pub struct Settings {
    pub open: bool,
    pub page: Page,
    /// The key being typed
    pub draft: String,
    /// Whether DJI is asked about the key typed, before it is kept
    pub key_checking: bool,
    /// Why the key typed wasn't kept
    pub key_problem: Option<String>,
    /// Why the window opened: a log waiting for its keys
    pub note: Option<String>,
    /// The Mapbox token, kept between launches: the map is Mapbox's with it, the viewer's own
    /// without
    pub mapbox: Option<String>,
    /// The token being typed
    pub token_draft: String,
    /// Whether a tile is being fetched with the token typed, before it is kept
    pub checking: bool,
    /// Why the token typed wasn't kept
    pub problem: Option<String>,
}

impl Settings {
    /// Where the map's tiles come from: Mapbox with a token, the viewer's own without
    pub fn map_sources(&self) -> MapSources {
        self.mapbox
            .as_deref()
            .map_or_else(MapSources::default, mapbox_sources)
    }
}

/// Mapbox's imagery, and its vector tiles for the map and the buildings; the viewer's own
/// elevation, sharper
pub fn mapbox_sources(token: &str) -> MapSources {
    MapSources {
        imagery: Some(TileServer::mapbox_satellite(token)),
        vector: Some(TileServer::mapbox_streets(token)),
        ..MapSources::default()
    }
}

/// A token as typed: one word
fn clean_token(typed: &str) -> Option<String> {
    let token = typed.trim();
    (!token.is_empty() && !token.contains(char::is_whitespace)).then(|| token.to_owned())
}

/// Whether Mapbox gives its tiles with a token: the one of the whole world, an image. The error
/// says why not.
pub async fn check(token: &str) -> Result<(), String> {
    let server = TileServer::mapbox_satellite(token);
    let url = server
        .url
        .replace("{z}", "0")
        .replace("{x}", "0")
        .replace("{y}", "0");
    let response = ehttp::fetch_async(ehttp::Request::get(url))
        .await
        .map_err(|error| format!("Mapbox can't be reached: {error}."))?;
    match response.status {
        401 | 403 => Err("Mapbox refused this token.".to_owned()),
        _ if !response.ok => Err(format!(
            "Mapbox answered {} {}.",
            response.status, response.status_text
        )),
        _ if !response
            .content_type()
            .is_some_and(|t| t.starts_with("image/")) =>
        {
            Err("Mapbox didn't answer with an image.".to_owned())
        }
        _ => Ok(()),
    }
}

/// What the user asked for
pub enum Action {
    Save(String),
    Remove,
    /// Back to the layouts of the first launch
    ResetLayouts,
    /// A Mapbox token typed: kept, and its imagery shown, once a tile came with it
    CheckToken(String),
    /// Back to the viewer's own imagery
    RemoveToken,
}

const DEVELOPER: &str = "https://developer.dji.com/user";
const SIZE: Vec2 = Vec2::new(760.0, 520.0);
const SIDEBAR_WIDTH: f32 = 196.0;
/// The room around a page's contents
const PAGE_MARGIN: f32 = 24.0;
const HEADER_HEIGHT: f32 = 56.0;

/// What the window changes besides itself
pub struct Values<'a> {
    pub key: &'a KeyState,
    pub units: &'a mut Units,
    pub theme: &'a mut theme::Choice,
    /// The parts over the map named on hover
    pub hints: &'a mut bool,
    pub busy: bool,
}

pub fn ui(settings: &mut Settings, values: Values<'_>, ctx: &egui::Context) -> Option<Action> {
    if !settings.open {
        return None;
    }
    let mut action = None;
    let response = egui::Modal::new(egui::Id::unique("settings"))
        .frame(widgets::dialog_frame().inner_margin(Margin::ZERO))
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(SIZE, Sense::hover());
            let (side, page) = rect.split_left_right_at_x(rect.left() + SIDEBAR_WIDTH);
            sidebar(ui, side, &mut settings.page);
            let mut page_ui = ui.new_child(UiBuilder::new().max_rect(page));
            if header(&mut page_ui, settings.page.title()) {
                ui.close();
            }
            let body = Rect::from_min_max(page.min + Vec2::new(0.0, HEADER_HEIGHT), page.max);
            let mut body_ui = ui.new_child(UiBuilder::new().max_rect(body));
            egui::ScrollArea::vertical()
                .id_salt(("settings page", settings.page))
                .auto_shrink(false)
                .show(&mut body_ui, |ui| {
                    Frame::new()
                        .inner_margin(Margin::same(PAGE_MARGIN as i8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let chosen = match settings.page {
                                Page::General => general(ui, values.units, values.theme),
                                Page::Map => map(ui, settings, values.hints),
                                Page::Key => key_page(ui, settings, values.key, values.busy),
                            };
                            if chosen.is_some() {
                                action = chosen;
                            }
                        });
                });
        });
    if response.should_close() {
        settings.open = false;
        settings.note = None;
    }
    action
}

/// The pages under their headings, the open one lit
fn sidebar(ui: &mut Ui, rect: Rect, page: &mut Page) {
    let radius = theme::PANEL_RADIUS;
    ui.painter().rect_filled(
        rect,
        CornerRadius {
            nw: radius,
            sw: radius,
            ne: 0,
            se: 0,
        },
        theme::chrome(),
    );
    ui.painter().vline(
        rect.right(),
        rect.y_range(),
        Stroke::new(1.0, theme::line()),
    );
    let mut ui = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(Vec2::new(10.0, 16.0)))
            .layout(Layout::top_down(Align::Min)),
    );
    ui.spacing_mut().item_spacing.y = 2.0;
    for (heading, pages) in SIDEBAR {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(heading)
                    .font(theme::body(11.5))
                    .color(theme::ink_3()),
            );
        });
        ui.add_space(4.0);
        for &item in pages {
            if sidebar_row(&mut ui, item, *page == item).clicked() {
                *page = item;
            }
        }
        ui.add_space(10.0);
    }
}

fn sidebar_row(ui: &mut Ui, page: Page, selected: bool) -> egui::Response {
    let size = Vec2::new(ui.available_width(), theme::CONTROL_HEIGHT);
    let (row, response) = ui.allocate_exact_size(size, Sense::click());
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, selected, page.title()));
    let painter = ui.painter();
    let radius = CornerRadius::same(theme::CONTROL_RADIUS);
    if selected {
        painter.rect_filled(row, radius, theme::wash_selected());
    } else if response.hovered() {
        painter.rect_filled(row, radius, theme::wash_hover());
    }
    let ink = if selected || response.hovered() {
        theme::ink()
    } else {
        theme::ink_2()
    };
    let icon = Rect::from_center_size(
        egui::pos2(row.left() + 8.0 + 7.0, row.center().y),
        Vec2::splat(14.0),
    );
    icons::paint(painter, icon, page.icon(), ink);
    let galley = painter.layout_no_wrap(page.title().to_owned(), theme::body(13.0), ink);
    painter.galley(
        egui::pos2(icon.right() + 10.0, row.center().y - galley.size().y / 2.0),
        galley,
        ink,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The page's title and the button that closes the window, over a line. Returns whether it was
/// clicked.
fn header(ui: &mut Ui, title: &str) -> bool {
    let rect = ui.max_rect();
    let bar = Rect::from_min_size(rect.min, Vec2::new(rect.width(), HEADER_HEIGHT));
    ui.painter()
        .hline(bar.x_range(), bar.bottom(), Stroke::new(1.0, theme::line()));
    let mut closed = false;
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(bar.shrink2(Vec2::new(PAGE_MARGIN - 4.0, 0.0)))
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(title)
                    .font(theme::semibold(16.0))
                    .color(theme::ink()),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                closed = widgets::compact_icon_button(ui, Icon::Close, "Close (Esc)").clicked();
            });
        },
    );
    closed
}

fn general(ui: &mut Ui, units: &mut Units, choice: &mut theme::Choice) -> Option<Action> {
    let mut action = None;
    group(ui, "Appearance", |ui| {
        row(ui, "Theme", "Light or dark, or as the system is.", |ui| {
            let labels = theme::Choice::ALL.map(theme::Choice::label);
            let selected = theme::Choice::ALL
                .iter()
                .position(|c| c == choice)
                .unwrap_or(0);
            if let Some(index) = widgets::segmented(ui, &labels, selected) {
                *choice = theme::Choice::ALL[index];
            }
        });
        gap(ui);
        row(
            ui,
            "Units",
            "Of the heights, distances and speeds, in the charts and the readouts.",
            |ui| {
                let labels = Units::ALL.map(Units::label);
                let selected = Units::ALL.iter().position(|u| u == units).unwrap_or(0);
                if let Some(index) = widgets::dropdown(ui, "settings units", &labels, selected) {
                    *units = Units::ALL[index];
                }
            },
        );
    });
    group(ui, "Layouts", |ui| {
        row(
            ui,
            "Default layouts",
            "The layouts of the first launch, in place of yours.",
            |ui| {
                if widgets::button(ui, Kind::Secondary, None, "Restore").clicked() {
                    action = Some(Action::ResetLayouts);
                }
            },
        );
    });
    action
}

/// The hints, and the Mapbox token: with it, the map is Mapbox's; without, the viewer's own. A
/// token typed is kept once a tile came with it, and stays in its field: it is public.
fn map(ui: &mut Ui, settings: &mut Settings, hints: &mut bool) -> Option<Action> {
    let mut action = None;
    group(ui, "Overlays", |ui| {
        row(
            ui,
            "Hints on hover",
            "Name each part over the map, with its values, as the pointer goes over it.",
            |ui| {
                if widgets::switch(ui, *hints, "Hints on hover", 18.0) {
                    *hints = !*hints;
                }
            },
        );
    });
    group(ui, "Mapbox", |ui| {
        ui.label(
            egui::RichText::new(
                "Use your own Mapbox access token for better imagery and buildings.",
            )
            .color(theme::ink_2()),
        );
        ui.add_space(12.0);
        let input = ui.add(
            egui::TextEdit::singleline(&mut settings.token_draft)
                .hint_text("pk.…")
                .font(theme::mono(13.0))
                .margin(Margin::symmetric(10, 7))
                .desired_width(f32::INFINITY),
        );
        if input.changed() {
            settings.problem = None;
        }
        let typed = clean_token(&settings.token_draft);
        let submitted = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.add_space(6.0);
        let (text, color) = match (&settings.problem, &settings.mapbox) {
            (Some(problem), _) => (problem.clone(), theme::error()),
            (None, Some(_)) => ("The map is Mapbox's.".to_owned(), theme::success()),
            (None, None) => ("No token is set.".to_owned(), theme::ink_3()),
        };
        ui.label(
            egui::RichText::new(text)
                .font(theme::body(12.0))
                .color(color),
        );
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            // A token typed, other than the one kept
            let ready = typed.is_some() && typed != settings.mapbox && !settings.checking;
            let label = if settings.checking {
                "Checking…"
            } else {
                "Save the token"
            };
            ui.add_enabled_ui(ready, |ui| {
                if widgets::button(ui, Kind::Primary, None, label).clicked() || submitted {
                    action = typed.clone().filter(|_| ready).map(Action::CheckToken);
                }
            });
            if settings.mapbox.is_some()
                && widgets::button(ui, Kind::Quiet, None, "Remove the token").clicked()
            {
                action = Some(Action::RemoveToken);
            }
        });
    });
    action
}

fn key_page(ui: &mut Ui, settings: &mut Settings, key: &KeyState, busy: bool) -> Option<Action> {
    let mut action = None;
    if let Some(note) = &settings.note {
        notice(ui, note);
        ui.add_space(16.0);
    }
    group(ui, "Encrypted logs", |ui| {
        ui.label(
            egui::RichText::new(
                "Logs of version 13 and later, written by the recent DJI apps, are encrypted. \
                 Their keys come from DJI, fetched with an API key that DJI gives for free: \
                 create an app of type Open API on DJI Developer, then copy its App Key.",
            )
            .color(theme::ink_2()),
        );
        ui.add_space(4.0);
        ui.hyperlink_to(
            egui::RichText::new("Open DJI Developer").color(theme::accent()),
            DEVELOPER,
        );
    });
    group(ui, "App Key", |ui| {
        let input = ui.add(
            egui::TextEdit::singleline(&mut settings.draft)
                .password(true)
                .hint_text("App Key")
                .font(theme::mono(13.0))
                .margin(Margin::symmetric(10, 7))
                .desired_width(f32::INFINITY),
        );
        if input.changed() {
            settings.key_problem = None;
        }
        let typed = key::clean(&settings.draft);
        let submitted = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.add_space(6.0);
        match &settings.key_problem {
            Some(problem) => {
                ui.label(
                    egui::RichText::new(problem)
                        .font(theme::body(12.0))
                        .color(theme::error()),
                );
            }
            None => status(ui, key),
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let ready = typed.is_some() && !busy && !settings.key_checking;
            let label = if settings.key_checking {
                "Checking…"
            } else {
                "Save the key"
            };
            ui.add_enabled_ui(ready, |ui| {
                if widgets::button(ui, Kind::Primary, None, label).clicked() || submitted {
                    action = typed.clone().filter(|_| ready).map(Action::Save);
                }
            });
            let removable = matches!(key, KeyState::Set(Stored::Keychain | Stored::Browser));
            if removable && widgets::button(ui, Kind::Quiet, None, "Remove the key").clicked() {
                action = Some(Action::Remove);
            }
        });
    });
    footnote(
        ui,
        "The key is personal: it stays on this device and goes to DJI only.",
    );
    action
}

/// Settings that belong together: their name over a card holding them
fn group(ui: &mut Ui, name: &str, add_contents: impl FnOnce(&mut Ui)) {
    widgets::section_label(ui, name);
    ui.add_space(8.0);
    Frame::new()
        .stroke(Stroke::new(1.0, theme::line()))
        .corner_radius(CornerRadius::same(theme::PANEL_RADIUS))
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
    ui.add_space(24.0);
}

/// The room between the rows of a card
fn gap(ui: &mut Ui) {
    ui.add_space(14.0);
}

/// A setting on a line: its name and what it does on the left, its control on the right
fn row(ui: &mut Ui, name: &str, detail: &str, control: impl FnOnce(&mut Ui)) {
    const CONTROL_ROOM: f32 = 170.0;
    let width = ui.available_width();
    let top = ui.cursor().min;
    let text = ui
        .scope_builder(
            UiBuilder::new()
                .max_rect(Rect::from_min_size(
                    top,
                    Vec2::new(width - CONTROL_ROOM - 16.0, f32::INFINITY),
                ))
                .layout(Layout::top_down(Align::Min)),
            |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.label(
                    egui::RichText::new(name)
                        .font(theme::medium(13.0))
                        .color(theme::ink()),
                );
                ui.label(
                    egui::RichText::new(detail)
                        .font(theme::body(12.0))
                        .color(theme::ink_3()),
                );
            },
        )
        .response
        .rect;
    let height = text.height().max(theme::CONTROL_HEIGHT);
    let line = Rect::from_min_size(top, Vec2::new(width, height));
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(line)
            .layout(Layout::right_to_left(Align::Center)),
        control,
    );
    ui.advance_cursor_after_rect(line);
}

/// A remark under a card, about its settings
fn footnote(ui: &mut Ui, text: &str) {
    ui.add_space(-16.0);
    ui.label(
        egui::RichText::new(text)
            .font(theme::body(12.0))
            .color(theme::ink_3()),
    );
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
    fn a_server_is_credited_to_its_host() {
        assert_eq!(
            host_of("https://tiles.example.org/{z}/{x}/{y}.jpg"),
            "tiles.example.org"
        );
    }

    #[test]
    fn a_token_is_one_word_and_shows_mapbox() {
        assert_eq!(clean_token("  pk.abc  "), Some("pk.abc".to_owned()));
        assert_eq!(clean_token("pk.a bc"), None);
        assert_eq!(clean_token(" "), None);
        let mut settings = Settings::default();
        assert_eq!(settings.map_sources(), MapSources::default());
        settings.mapbox = Some("pk.abc".to_owned());
        let mapbox = settings.map_sources();
        assert_eq!(mapbox.vector, Some(TileServer::mapbox_streets("pk.abc")));
        assert_eq!(mapbox.elevation, MapSources::default().elevation);
        assert_eq!(mapbox.imagery, Some(TileServer::mapbox_satellite("pk.abc")));
    }
}
