//! The frame of the app around the viewer: the top bar with the app's menu, the inset content
//! with the viewer's panels or the empty state, the viewer's timeline at the bottom, and what
//! floats over them (the settings, the about window, the drop target).

use dji_log_viewer::ui::icons::Icon;
use dji_log_viewer::ui::widgets::{self, Kind};
use dji_log_viewer::{theme, Feature};
use egui::{
    Align, Align2, Color32, CornerRadius, Frame, Layout, Margin, Order, Rect, Sense, Stroke,
    StrokeKind, Ui, Vec2,
};
use flight_export::Format as Export;
use flight_model::FlightLog;

use crate::app::ViewerApp;

pub fn ui(app: &mut ViewerApp, ui: &mut Ui) {
    let chrome = Frame::new().fill(theme::chrome());
    // No margin below: the open layout's tab reaches down to the content's frame
    egui::Panel::top("top_bar")
        .frame(chrome.inner_margin(Margin {
            left: theme::PANEL_GAP,
            right: theme::PANEL_GAP,
            top: BAR_TOP,
            bottom: 0,
        }))
        .show_separator_line(false)
        .show(ui, |ui| top_bar(app, ui));
    egui::Panel::bottom("timeline")
        .frame(chrome.inner_margin(Margin::symmetric(theme::PANEL_GAP, 8)))
        .show_separator_line(false)
        .show(ui, |ui| app.viewer.timeline(ui));
    egui::CentralPanel::no_frame()
        .frame(chrome.inner_margin(Margin::symmetric(theme::PANEL_GAP, 0)))
        .show(ui, |ui| {
            Frame::new()
                .fill(theme::bg())
                .stroke(Stroke::new(1.0, theme::line()))
                .corner_radius(CornerRadius::same(theme::PANEL_RADIUS))
                .inner_margin(0)
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    if app.viewer.session.flight().is_some() {
                        app.viewer.panels(ui);
                    } else {
                        empty_state(app, ui);
                    }
                });
        });
    // Drawn after the frame: the open layout's tab joined to it
    app.viewer.join_layout_tab(ui);
    let busy = app.is_busy();
    let (mut units, mut choice) = (app.viewer.units(), app.viewer.theme());
    let imagery = app.viewer.map_imagery().cloned();
    let values = crate::settings::Values {
        key: &app.key,
        imagery: imagery.as_ref(),
        custom_imagery: app.imagery.is_some(),
        units: &mut units,
        theme: &mut choice,
        busy,
    };
    let action = crate::settings::ui(&mut app.settings, values, ui.ctx());
    app.viewer.set_units(units);
    app.viewer.set_theme(choice);
    if let Some(action) = action {
        app.settings_action(action);
    }
    crate::about::ui(&mut app.about, &app.renderer, ui.ctx());
    drop_target(ui);
    app.viewer.toasts(ui);
}

/// Where the top bar's controls are centered, from the window's top: the system's window buttons
/// are placed there too
#[cfg(target_os = "macos")]
pub const BAR_CENTER: f32 = BAR_TOP as f32 + dji_log_viewer::layouts::TAB_HEIGHT / 2.0;
/// Above the layouts' tabs, which reach down to the content's frame
const BAR_TOP: i8 = 6;
/// Between the groups of the top bar
const BAR_GAP: f32 = 12.0;

fn top_bar(app: &mut ViewerApp, ui: &mut Ui) {
    let flight = app.viewer.session.flight().cloned();
    // The whole bar, its margins included, is the window's title bar
    let bar = ui
        .max_rect()
        .expand2(Vec2::new(f32::from(theme::PANEL_GAP), 0.0));
    let bar = bar.with_min_y(bar.top() - f32::from(BAR_TOP));
    crate::window::title_bar(ui, bar);
    ui.horizontal(|ui| {
        ui.set_height(dji_log_viewer::layouts::TAB_HEIGHT);
        // After the system's window buttons, the app's menu: its mark, and on the web, where no
        // window names it, its name
        let buttons = crate::window::buttons_width(ui.ctx());
        if buttons > 0.0 {
            ui.add_space(buttons - f32::from(theme::PANEL_GAP));
        }
        app_menu(app, ui, flight.as_deref());
        // The layouts: the main navigation
        if flight.is_some() {
            divider(ui);
        }
        let max_width = ui.available_width() - RIGHT_ROOM;
        app.viewer.layout_bar(ui, max_width);
        // What the content is about, and what to do with it, on the right
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            // The settings are in the app's menu
            ui.add_space(BAR_EDGE);
            if let Some(flight) = &flight {
                dji_log_viewer::flight_title(ui, flight);
            }
            if let Some(activity) = &app.activity {
                ui.add_space(BAR_GAP);
                // A throttled indicator: egui's spinner would repaint every frame
                let time = ui.input(|i| i.time);
                let dots = ".".repeat((time * 3.0) as usize % 3 + 1);
                ui.label(
                    egui::RichText::new(format!("{activity}{dots:<3}"))
                        .font(theme::mono(12.0))
                        .color(theme::ink_3()),
                );
                ui.ctx().request_repaint_after_secs(1.0 / 3.0);
            }
        });
    });
}

/// The room the right of the top bar keeps from the layouts' tabs: the flight's name and date
/// take what is left
const RIGHT_ROOM: f32 = 16.0;

/// From the window's right edge to the flight's name
const BAR_EDGE: f32 = 6.0;

/// A thin line between the app's menu and the layouts' tabs
fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(BAR_GAP, 16.0), Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        Stroke::new(1.0, theme::line()),
    );
}

/// The app's menu, under its mark: open a log, export the open one, the settings, about the app. On the web the
/// app's name follows the mark.
fn app_menu(app: &mut ViewerApp, ui: &mut Ui, flight: Option<&FlightLog>) {
    const PAD: f32 = 6.0;
    const MARK: f32 = 22.0;
    const CHEVRON: f32 = 7.0;
    let name = cfg!(target_arch = "wasm32").then(|| {
        ui.painter()
            .layout_no_wrap(crate::TITLE.to_owned(), theme::semibold(13.0), theme::ink())
    });
    let name_width = name.as_ref().map_or(0.0, |name| name.size().x + 6.0);
    let size = Vec2::new(
        PAD + MARK + name_width + 4.0 + CHEVRON + PAD,
        widgets::COMPACT_HEIGHT,
    );
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Menu"));
    let popup = ui.make_persistent_id("app_menu");
    let open = egui::Popup::is_id_open(ui.ctx(), popup);
    let painter = ui.painter();
    if response.hovered() || open {
        painter.rect_filled(
            rect,
            CornerRadius::same(theme::CONTROL_RADIUS),
            theme::wash_hover(),
        );
    }
    let mark = Rect::from_center_size(
        egui::pos2(rect.left() + PAD + MARK / 2.0, rect.center().y),
        Vec2::splat(MARK),
    );
    crate::logo::paint(painter, mark, theme::ink());
    let mut x = mark.right() + 4.0;
    if let Some(name) = name {
        x += 2.0;
        let top = rect.center().y - name.size().y / 2.0;
        let width = name.size().x;
        painter.galley(egui::pos2(x, top), name, theme::ink());
        x += width + 4.0;
    }
    widgets::chevron(
        painter,
        egui::pos2(x + CHEVRON / 2.0, rect.center().y + 1.0),
        theme::ink_3(),
    );
    let response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Menu");

    let open_keys = dji_log_viewer::shortcut_keys(ui.ctx(), &crate::app::OPEN);
    let settings_keys = dji_log_viewer::shortcut_keys(ui.ctx(), &crate::app::SETTINGS);
    let mut action = None;
    egui::Popup::menu(&response)
        .id(popup)
        .gap(2.0)
        .width(200.0)
        .align(egui::RectAlign::BOTTOM_START)
        .frame(widgets::popup_frame())
        .show(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
            if widgets::menu_shortcut_row(ui, Some(Icon::Open), "Open…", &open_keys).clicked() {
                action = Some(MenuAction::Open);
            }
            if flight.is_some() && app.viewer.has(Feature::Export) {
                let chosen = widgets::submenu_row(ui, Some(Icon::Export), "Export", |ui| {
                    ui.set_width(280.0);
                    Export::ALL.into_iter().find(|format| {
                        widgets::menu_row(ui, None, format.title(), Some(format.detail()), false)
                            .clicked()
                    })
                });
                if let Some(format) = chosen.flatten() {
                    action = Some(MenuAction::Export(format));
                }
            }
            widgets::menu_separator(ui);
            if widgets::menu_shortcut_row(ui, Some(Icon::Settings), "Settings…", &settings_keys)
                .clicked()
            {
                action = Some(MenuAction::Settings);
            }
            widgets::menu_separator(ui);
            let about = format!("About {}", crate::TITLE);
            if widgets::menu_row(ui, Some(Icon::Info), &about, None, false).clicked() {
                action = Some(MenuAction::About);
            }
            if action.is_some() {
                ui.close();
            }
        });
    match action {
        Some(MenuAction::Open) => app.pick(),
        Some(MenuAction::Export(format)) => app.export(format),
        Some(MenuAction::Settings) => app.open_settings(),
        Some(MenuAction::About) => app.about = true,
        None => {}
    }
}

/// What the app's menu was asked
enum MenuAction {
    About,
    Open,
    Export(Export),
    Settings,
}

fn empty_state(app: &mut ViewerApp, ui: &mut Ui) {
    let rect = ui.available_rect_before_wrap();
    let painter = ui.painter();
    let center = rect.center();
    crate::logo::paint(
        painter,
        Rect::from_center_size(center - Vec2::new(0.0, 84.0), Vec2::splat(72.0)),
        theme::ink(),
    );
    painter.text(
        center - Vec2::new(0.0, 20.0),
        Align2::CENTER_CENTER,
        "Open a flight log",
        theme::semibold(20.0),
        theme::ink(),
    );
    painter.text(
        center + Vec2::new(0.0, 8.0),
        Align2::CENTER_CENTER,
        "Drop a DJI flight record (.txt) here, or choose one.",
        theme::body(14.0),
        theme::ink_3(),
    );
    let button = Rect::from_center_size(
        center + Vec2::new(0.0, 52.0),
        Vec2::new(160.0, theme::CONTROL_HEIGHT),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(button)
            .layout(Layout::top_down(Align::Center)),
    );
    child.add_enabled_ui(!app.is_busy(), |ui| {
        if widgets::button(ui, Kind::Primary, Some(Icon::Open), "Choose a file").clicked() {
            app.pick();
        }
    });
}

/// While files are dragged over the window
fn drop_target(ui: &Ui) {
    let ctx = ui.ctx();
    if ctx.input(|i| i.raw.hovered_files.is_empty()) {
        return;
    }
    let screen = ctx.content_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(
        Order::Foreground,
        egui::Id::unique("drop_target"),
    ));
    painter.rect_filled(screen, 0, Color32::from_black_alpha(170));
    painter.rect_stroke(
        screen.shrink(16.0),
        CornerRadius::same(theme::PANEL_RADIUS),
        Stroke::new(2.0, theme::accent()),
        StrokeKind::Inside,
    );
    painter.text(
        screen.center(),
        Align2::CENTER_CENTER,
        "Drop to open the flight",
        theme::body(20.0),
        theme::ink(),
    );
}
