//! The settings window: a page per subject, chosen in a sidebar. General: the theme, the units
//! and the layouts. Map: the hints over it and the imagery. DJI API key: what opens the encrypted
//! logs.

use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, Rect, Sense, Stroke, Ui, UiBuilder, Vec2,
};

use crate::key::{self, Stored};
use dji_log_viewer::panels::map::TileServer;
use dji_log_viewer::theme;
use dji_log_viewer::ui::icons::{self, Icon};
use dji_log_viewer::ui::widgets::{self, Kind};
use dji_log_viewer::units::Units;
use serde::{Deserialize, Serialize};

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
    /// The sources of imagery set up, kept between launches; the viewer's own is always there
    pub sources: Vec<ImagerySource>,
    /// A source being added or edited, under the list or under its row
    pub form: Option<SourceForm>,
}

impl Settings {
    /// The form closed, what was typed dropped
    pub fn close_form(&mut self) {
        self.form = None;
    }

    /// Keeps a source that answered: in place of the one edited, or after the others
    pub fn keep(&mut self, source: ImagerySource, edited: Option<usize>) {
        match edited.and_then(|index| self.sources.get_mut(index)) {
            Some(kept) => *kept = source,
            None => self.sources.push(source),
        }
        self.form = None;
    }

    /// The source of this server, as its index
    pub fn source_of(&self, imagery: Option<&TileServer>) -> Option<usize> {
        let imagery = imagery?;
        self.sources.iter().position(|s| s.server() == *imagery)
    }
}

/// A source of imagery set up in the settings
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ImagerySource {
    /// Mapbox Satellite, with the user's token
    Mapbox { token: String },
    /// Any server of raster tiles, under a name
    Custom { name: String, server: TileServer },
}

impl ImagerySource {
    pub fn server(&self) -> TileServer {
        match self {
            ImagerySource::Mapbox { token } => TileServer::mapbox_satellite(token),
            ImagerySource::Custom { server, .. } => server.clone(),
        }
    }

    fn kind(&self) -> SourceKind {
        match self {
            ImagerySource::Mapbox { .. } => SourceKind::Mapbox,
            ImagerySource::Custom { .. } => SourceKind::Custom,
        }
    }

    fn name(&self) -> &str {
        match self {
            ImagerySource::Mapbox { .. } => "Mapbox",
            ImagerySource::Custom { name, .. } => name,
        }
    }

    fn detail(&self) -> String {
        match self {
            ImagerySource::Mapbox { token } => {
                format!("Satellite, with the token {}", masked(token))
            }
            ImagerySource::Custom { server, .. } => {
                format!("{}, from {}", server.credit, host_of(&server.url))
            }
        }
    }
}

/// The kinds of sources that can be added
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SourceKind {
    #[default]
    Mapbox,
    Custom,
}

/// A source being typed: its kind and what it needs
#[derive(Debug, Default)]
pub struct SourceForm {
    /// The source edited, by its index; none for a new one
    pub edited: Option<usize>,
    pub kind: SourceKind,
    pub token: String,
    pub name: String,
    pub url: String,
    pub credit: String,
    /// Whether a tile of it is being fetched, before it is kept
    pub checking: bool,
    /// Why it wasn't kept
    pub problem: Option<String>,
}

impl SourceForm {
    fn edit(index: usize, source: &ImagerySource) -> Self {
        let mut form = SourceForm {
            edited: Some(index),
            kind: source.kind(),
            ..SourceForm::default()
        };
        match source {
            ImagerySource::Mapbox { token } => form.token = token.clone(),
            ImagerySource::Custom { name, server } => {
                form.name = name.clone();
                form.url = server.url.clone();
                form.credit = server.credit.clone();
            }
        }
        form
    }

    /// The source typed, once it is complete
    fn source(&self) -> Option<ImagerySource> {
        match self.kind {
            SourceKind::Mapbox => {
                let token = self.token.trim();
                (!token.is_empty() && !token.contains(char::is_whitespace)).then(|| {
                    ImagerySource::Mapbox {
                        token: token.to_owned(),
                    }
                })
            }
            SourceKind::Custom => {
                let url = self.url.trim();
                is_tile_url(url).then(|| {
                    let credit = match self.credit.trim() {
                        "" => host_of(url),
                        credit => credit.to_owned(),
                    };
                    let name = match self.name.trim() {
                        "" => host_of(url),
                        name => name.to_owned(),
                    };
                    ImagerySource::Custom {
                        name,
                        server: TileServer::new(url, credit),
                    }
                })
            }
        }
    }
}

/// Whether a source gives its tiles: the one of the whole world, an image. The error says why not.
pub async fn check(source: &ImagerySource) -> Result<(), String> {
    let server = source.server();
    let url = server
        .url
        .replace("{z}", "0")
        .replace("{x}", "0")
        .replace("{y}", "0");
    let response = ehttp::fetch_async(ehttp::Request::get(url))
        .await
        .map_err(|error| format!("The server can't be reached: {error}."))?;
    match response.status {
        401 | 403 if matches!(source, ImagerySource::Mapbox { .. }) => {
            Err("Mapbox refused this token.".to_owned())
        }
        _ if !response.ok => Err(format!(
            "The server answered {} {}.",
            response.status, response.status_text
        )),
        _ if !response
            .content_type()
            .is_some_and(|t| t.starts_with("image/")) =>
        {
            Err("The server didn't answer with an image.".to_owned())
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
    /// The map's imagery from this server, or from the viewer's own with none
    Imagery(Option<TileServer>),
    /// A source typed, in place of the one of this index or new: kept once a tile of it came
    CheckImagery(ImagerySource, Option<usize>),
    /// A source dropped, by its index: the viewer's own imagery if it was in use
    RemoveImagery(usize),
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
    /// The source of the imagery in use, by its index; none for the viewer's own
    pub imagery: Option<usize>,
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
                                Page::Map => map(ui, settings, values.imagery, values.hints),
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
    // Over the settings, once they are drawn
    if settings.open {
        if let Some(typed) = source_dialog(ctx, settings) {
            action = Some(typed);
        }
    } else {
        settings.close_form();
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

/// The sources of imagery, the one in use checked: choosing one uses it at once. The viewer's own
/// first, then those set up, each edited or removed on its row; more added under them, kept and
/// chosen once a tile of them came.
fn map(
    ui: &mut Ui,
    settings: &mut Settings,
    in_use: Option<usize>,
    hints: &mut bool,
) -> Option<Action> {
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
    group(ui, "Imagery", |ui| {
        if source_row(
            ui,
            "Default",
            "Esri World Imagery, free to use with its credit",
            in_use.is_none(),
            |_| {},
        ) && in_use.is_some()
        {
            action = Some(Action::Imagery(None));
        }
        let mut edit = None;
        for index in 0..settings.sources.len() {
            gap(ui);
            let source = &settings.sources[index];
            let checked = in_use == Some(index);
            let chosen = source_row(ui, source.name(), &source.detail(), checked, |ui| {
                if widgets::button(ui, Kind::Quiet, None, "Remove").clicked() {
                    action = Some(Action::RemoveImagery(index));
                }
                if widgets::button(ui, Kind::Quiet, None, "Edit").clicked() {
                    edit = Some(index);
                }
            });
            if chosen && !checked {
                action = Some(Action::Imagery(Some(source.server())));
            }
        }
        if let Some(index) = edit {
            settings.form = Some(SourceForm::edit(index, &settings.sources[index]));
        }
    });
    // Under the card, on the right: + adds a source
    ui.add_space(-16.0);
    let size = Vec2::new(ui.available_width(), theme::CONTROL_HEIGHT);
    let add = ui
        .allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
            widgets::button(ui, Kind::Quiet, Some(Icon::Add), "Add source")
        })
        .inner;
    if add.clicked() {
        let has_mapbox = settings
            .sources
            .iter()
            .any(|s| s.kind() == SourceKind::Mapbox);
        settings.form = Some(SourceForm {
            kind: if has_mapbox {
                SourceKind::Custom
            } else {
                SourceKind::Mapbox
            },
            ..SourceForm::default()
        });
    }
    action
}

/// The source added or edited, in a dialog over the settings: closed by Save once a tile of it
/// came, by Cancel or Escape, not by a click beside it, which would lose what was typed
fn source_dialog(ctx: &egui::Context, settings: &mut Settings) -> Option<Action> {
    let editing = settings.form.as_ref()?.edited.is_some();
    // Mapbox once: a token is all it takes
    let has_mapbox = settings
        .sources
        .iter()
        .any(|s| s.kind() == SourceKind::Mapbox);
    let response = egui::Modal::new(egui::Id::unique("imagery source"))
        .frame(widgets::dialog_frame().inner_margin(Margin::same(PAGE_MARGIN as i8)))
        .show(ctx, |ui| {
            ui.set_width(SOURCE_DIALOG_WIDTH);
            ui.label(
                egui::RichText::new(if editing { "Edit source" } else { "New source" })
                    .font(theme::semibold(16.0))
                    .color(theme::ink()),
            );
            ui.add_space(16.0);
            form(ui, settings, !editing && !has_mapbox)
        });
    if response.should_close() && !response.backdrop_response.clicked() {
        settings.close_form();
    }
    response.inner
}

const SOURCE_DIALOG_WIDTH: f32 = 420.0;

/// The form of a source: its kind when it can be chosen, what it needs, and Save, which fetches a
/// tile of it first
fn form(ui: &mut Ui, settings: &mut Settings, choose_kind: bool) -> Option<Action> {
    let field = |ui: &mut Ui, text: &mut String, hint: &str| {
        ui.add(
            egui::TextEdit::singleline(text)
                .hint_text(hint)
                .font(theme::mono(13.0))
                .margin(Margin::symmetric(10, 7))
                .desired_width(f32::INFINITY),
        );
    };
    let form = settings.form.as_mut()?;
    let mut action = None;
    let mut cancel = false;
    if choose_kind {
        let kinds = [SourceKind::Mapbox, SourceKind::Custom];
        let selected = kinds.iter().position(|k| *k == form.kind).unwrap_or(0);
        if let Some(index) = widgets::segmented(ui, &["Mapbox", "Custom"], selected) {
            form.kind = kinds[index];
            form.problem = None;
        }
        ui.add_space(12.0);
    }
    match form.kind {
        SourceKind::Mapbox => {
            caption(ui, "Access token");
            field(ui, &mut form.token, "pk.…");
        }
        SourceKind::Custom => {
            caption(ui, "Name");
            field(ui, &mut form.name, "Source Name");
            ui.add_space(10.0);
            caption(ui, "URL");
            field(ui, &mut form.url, "https://…/{z}/{x}/{y}.jpg");
            ui.add_space(10.0);
            caption(ui, "Credit");
            field(ui, &mut form.credit, "© OpenStreetMap contributors");
            help(
                ui,
                "Raster tiles of 256 pixels in Web Mercator, with {z}, {x} and {y} in the URL.",
            );
        }
    }
    if let Some(problem) = &form.problem {
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(problem)
                .font(theme::body(12.0))
                .color(theme::error()),
        );
    }
    ui.add_space(20.0);
    // Save on the right, the dialog's way
    let size = Vec2::new(ui.available_width(), theme::CONTROL_HEIGHT);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        let typed = form.source();
        let ready = typed.is_some() && !form.checking;
        let label = if form.checking { "Checking…" } else { "Save" };
        let save = ui
            .add_enabled_ui(ready, |ui| widgets::button(ui, Kind::Primary, None, label))
            .inner;
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        if let Some(typed) = typed.filter(|_| ready && (save.clicked() || enter)) {
            form.problem = None;
            action = Some(Action::CheckImagery(typed, form.edited));
        }
        cancel = widgets::button(ui, Kind::Quiet, None, "Cancel").clicked();
    });
    if cancel {
        settings.close_form();
    }
    action
}

/// The room of a source's radio button, left of its name
const RADIO_ROOM: f32 = 28.0;

/// A source on a line: a radio button, checked when in use, its name and what it is, and its
/// buttons on the right. Returns whether it was chosen.
fn source_row(
    ui: &mut Ui,
    name: &str,
    detail: &str,
    checked: bool,
    control: impl FnOnce(&mut Ui),
) -> bool {
    const CONTROL_ROOM: f32 = 170.0;
    let width = ui.available_width();
    let top = ui.cursor().min;
    let text = ui
        .scope_builder(
            UiBuilder::new()
                .max_rect(Rect::from_min_size(
                    top + Vec2::new(RADIO_ROOM, 0.0),
                    Vec2::new(width - RADIO_ROOM - CONTROL_ROOM - 16.0, f32::INFINITY),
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
    // The radio button and the text choose; the buttons are apart
    let target = Rect::from_min_max(line.min, egui::pos2(text.right(), line.bottom()));
    let response = ui
        .interact(
            target,
            ui.scope_id().with(("imagery source", name)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, checked, name));
    let center = egui::pos2(line.left() + 8.0, top.y + 9.0);
    let painter = ui.painter();
    if checked {
        painter.circle_filled(center, 8.0, theme::accent());
        painter.circle_filled(center, 3.0, Color32::WHITE);
    } else {
        let ink = if response.hovered() {
            theme::ink_2()
        } else {
            theme::ink_3()
        };
        painter.circle_stroke(center, 7.5, Stroke::new(1.5, ink));
    }
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(line)
            .layout(Layout::right_to_left(Align::Center)),
        control,
    );
    ui.advance_cursor_after_rect(line);
    response.clicked()
}

/// A token shown by its start and its last characters
fn masked(token: &str) -> String {
    let head: String = token.chars().take(6).collect();
    let count = token.chars().count();
    let tail: String = token.chars().skip(count.saturating_sub(4).max(6)).collect();
    format!("{head}…{tail}")
}

/// What a field takes, under it
fn help(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(
        egui::RichText::new(text)
            .font(theme::body(12.0))
            .color(theme::ink_3()),
    );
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
