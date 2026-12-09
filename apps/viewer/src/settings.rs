//! The settings window: a page per subject, chosen in a sidebar. General: the theme, the units
//! and the layouts. Map: the hints over it and the imagery. DJI API key: what opens the encrypted
//! logs.

use egui::{Align, CornerRadius, Frame, Layout, Margin, Rect, Sense, Stroke, Ui, UiBuilder, Vec2};

use crate::key::{self, Stored};
use dji_log_viewer::panels::map::TileServer;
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
    /// Why the window opened: a log waiting for its keys
    pub note: Option<String>,
    /// The imagery's source chosen in the window, none for the one in use
    pub provider: Option<Provider>,
    /// The Mapbox token, kept between launches
    pub mapbox_token: String,
    /// The imagery server being typed: its URL and its credit
    pub imagery_url: String,
    pub imagery_credit: String,
}

/// Where the map's imagery comes from: the viewer's own, Mapbox with a token, or any server of
/// tiles
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Default,
    Mapbox,
    Custom,
}

impl Provider {
    const ALL: [Provider; 3] = [Provider::Default, Provider::Mapbox, Provider::Custom];

    fn label(self) -> &'static str {
        match self {
            Provider::Default => "Default",
            Provider::Mapbox => "Mapbox",
            Provider::Custom => "Custom",
        }
    }

    /// The source of the imagery in use, `custom` when the user chose it
    fn of(imagery: Option<&TileServer>, custom: bool) -> Provider {
        match imagery {
            _ if !custom => Provider::Default,
            Some(server) if server.url.starts_with(MAPBOX) => Provider::Mapbox,
            _ => Provider::Custom,
        }
    }
}

/// Where Mapbox's tiles come from
const MAPBOX: &str = "https://api.mapbox.com/";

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
const SIZE: Vec2 = Vec2::new(760.0, 520.0);
const SIDEBAR_WIDTH: f32 = 196.0;
/// The room around a page's contents
const PAGE_MARGIN: f32 = 24.0;
const HEADER_HEIGHT: f32 = 56.0;

/// What the window changes besides itself
pub struct Values<'a> {
    pub key: &'a KeyState,
    /// The imagery in use, and whether the user chose it rather than the viewer's own
    pub imagery: Option<&'a TileServer>,
    pub custom_imagery: bool,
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
                                Page::Map => map(
                                    ui,
                                    settings,
                                    values.imagery,
                                    values.custom_imagery,
                                    values.hints,
                                ),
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
    if action.is_some() {
        settings.draft.clear();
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

/// The imagery in use, and a server to use instead: `None` in the action goes back to the
/// viewer's own
fn map(
    ui: &mut Ui,
    settings: &mut Settings,
    imagery: Option<&TileServer>,
    custom: bool,
    hints: &mut bool,
) -> Option<Action> {
    let mut chosen = None;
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
    // One group: the source as three choices, the one in use first chosen, and what each needs
    let in_use = Provider::of(imagery, custom);
    let shown = settings.provider.unwrap_or(in_use);
    let field = |ui: &mut Ui, text: &mut String, hint: &str| {
        ui.add(
            egui::TextEdit::singleline(text)
                .hint_text(hint)
                .font(theme::mono(13.0))
                .margin(Margin::symmetric(10, 7))
                .desired_width(f32::INFINITY),
        );
    };
    group(ui, "Imagery", |ui| {
        let labels = Provider::ALL.map(Provider::label);
        let selected = Provider::ALL.iter().position(|p| *p == shown).unwrap_or(0);
        if let Some(index) = widgets::segmented(ui, &labels, selected) {
            let provider = Provider::ALL[index];
            settings.provider = Some(provider);
            // The default needs nothing: chosen at once
            if provider == Provider::Default && in_use != Provider::Default {
                chosen = Some(None);
            }
        }
        ui.add_space(12.0);
        if shown == in_use {
            let text = match imagery {
                Some(server) => format!("In use, from {}.", server.credit),
                None => "In use: the land is drawn in a plain color.".to_owned(),
            };
            ui.label(
                egui::RichText::new(text)
                    .font(theme::body(12.0))
                    .color(theme::success()),
            );
            ui.add_space(12.0);
        }
        match shown {
            Provider::Default => {}
            Provider::Mapbox => {
                caption(ui, "Access token");
                field(ui, &mut settings.mapbox_token, "pk.…");
                ui.add_space(12.0);
                let token = settings.mapbox_token.trim();
                let valid = !token.is_empty() && !token.contains(char::is_whitespace);
                ui.add_enabled_ui(valid, |ui| {
                    if widgets::button(ui, Kind::Secondary, None, "Use Mapbox Satellite").clicked()
                    {
                        chosen = Some(Some(TileServer::mapbox_satellite(token)));
                    }
                });
            }
            Provider::Custom => {
                caption(ui, "URL");
                field(ui, &mut settings.imagery_url, "https://…/{z}/{x}/{y}.jpg");
                ui.add_space(10.0);
                caption(ui, "Credit");
                field(ui, &mut settings.imagery_credit, "As its terms ask");
                ui.add_space(12.0);
                let url = settings.imagery_url.trim();
                ui.add_enabled_ui(is_tile_url(url), |ui| {
                    if widgets::button(ui, Kind::Secondary, None, "Use this imagery").clicked() {
                        let credit = match settings.imagery_credit.trim() {
                            "" => host_of(url),
                            credit => credit.to_owned(),
                        };
                        chosen = Some(Some(TileServer::new(url, credit)));
                    }
                });
            }
        }
    });
    footnote(
        ui,
        match shown {
            Provider::Default => "Esri World Imagery, free to use with its credit.",
            Provider::Mapbox => {
                "Mapbox Satellite, sharp down to the street. A public token (pk.…) of your \
                 Mapbox account: its tiles count on that account."
            }
            Provider::Custom => {
                "Raster tiles of 256 pixels in Web Mercator, with {z}, {x} and {y} in the URL."
            }
        },
    );
    if chosen.is_some() {
        // The choices follow the imagery in use again
        settings.provider = None;
        settings.imagery_url.clear();
        settings.imagery_credit.clear();
    }
    chosen.map(Action::Imagery)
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
        let typed = key::clean(&settings.draft);
        let submitted = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.add_space(6.0);
        status(ui, key);
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.add_enabled_ui(typed.is_some() && !busy, |ui| {
                if widgets::button(ui, Kind::Primary, None, "Save the key").clicked() || submitted {
                    action = typed.clone().map(Action::Save);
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

/// The name of a field, above it
fn caption(ui: &mut Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .font(theme::medium(12.0))
            .color(theme::ink_2()),
    );
    ui.add_space(4.0);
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
