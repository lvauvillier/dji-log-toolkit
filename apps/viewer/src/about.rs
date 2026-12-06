//! The about window: the app's mark and what it is, then who made it and how this copy was built

use egui::{Align, CornerRadius, Layout, RichText, Sense, Stroke, Ui, Vec2};

use dji_log_viewer::theme;
use dji_log_viewer::ui::icons::Icon;
use dji_log_viewer::ui::widgets;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const LICENSE: &str = env!("CARGO_PKG_LICENSE");
const AUTHORS: &str = env!("CARGO_PKG_AUTHORS");
/// Written by `build.rs`
const COMMIT: &str = env!("VIEWER_COMMIT");
const BUILT: &str = env!("VIEWER_BUILT");
const TARGET: &str = env!("VIEWER_TARGET");
const COMPILER: &str = env!("VIEWER_COMPILER");

const TAGLINE: &str = "Advanced Flight Log Analysis & Forensics";
const PITCH: &str = "Explore and reconstruct DJI flights with synchronized maps, telemetry, \
                     battery data and flight events.";
const REACH: &str = "Open source · Desktop & Web";
/// The name says which logs the app reads, not who makes it
const NOT_AFFILIATED: &str = "Not affiliated with or endorsed by DJI.";

/// Above the title, and between it and the line below
const TITLE_MARGIN: i8 = 8;

/// Shows the window while `open`, which a close, Esc or a click outside clears. `renderer` names
/// what draws the app, as the GPU's API and name.
pub fn ui(open: &mut bool, renderer: &str, ctx: &egui::Context) {
    if !*open {
        return;
    }
    let response = egui::Modal::new(egui::Id::unique("about"))
        // A compact title bar: less margin above the title than around the content
        .frame(widgets::dialog_frame().inner_margin(egui::Margin {
            top: TITLE_MARGIN,
            ..widgets::dialog_frame().inner_margin
        }))
        .show(ctx, |ui| {
            ui.set_width(480.0);
            header(ui);
            ui.add_space(16.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                let (tile, _) = ui.allocate_exact_size(Vec2::splat(72.0), Sense::hover());
                ui.painter()
                    .rect_filled(tile, CornerRadius::same(16), crate::logo::ICON_FILL);
                crate::logo::paint(ui.painter(), tile.shrink(10.0), crate::logo::ICON_INK);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(TAGLINE)
                            .font(theme::semibold(15.0))
                            .color(theme::ink()),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(PITCH)
                            .font(theme::body(13.5))
                            .color(theme::ink_2()),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(REACH)
                            .font(theme::body(13.5))
                            .color(theme::ink_2()),
                    );
                    ui.add_space(4.0);
                    let shown = REPOSITORY.trim_start_matches("https://");
                    ui.hyperlink_to(
                        RichText::new(format!("Source at {shown}"))
                            .font(theme::body(13.5))
                            .color(theme::accent()),
                        REPOSITORY,
                    );
                });
            });
            ui.add_space(18.0);
            let version = if COMMIT.is_empty() {
                VERSION.to_owned()
            } else {
                format!("{VERSION} ({COMMIT})")
            };
            let rows = [
                ("Author", author(AUTHORS)),
                ("Version", version),
                ("Built", BUILT.to_owned()),
                ("Platform", TARGET.to_owned()),
                ("Compiler", COMPILER.to_owned()),
                ("License", LICENSE.to_owned()),
                ("Renderer", renderer.to_owned()),
            ];
            egui::Grid::new("about_rows")
                .num_columns(2)
                .spacing(Vec2::new(16.0, 8.0))
                // Rows of text: as tall as their text, not as a control
                .min_row_height(18.0)
                .show(ui, |ui| {
                    for (name, value) in rows.iter().filter(|(_, v)| !v.is_empty()) {
                        ui.label(
                            RichText::new(*name)
                                .font(theme::body(13.0))
                                .color(theme::ink_3()),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(value)
                                    .font(theme::body(13.0))
                                    .color(theme::ink()),
                            )
                            .selectable(true),
                        );
                        ui.end_row();
                    }
                });
            ui.add_space(14.0);
            ui.label(
                RichText::new(NOT_AFFILIATED)
                    .font(theme::body(12.0))
                    .color(theme::ink_3()),
            );
        });
    if response.should_close() {
        *open = false;
    }
}

/// The title and the close button, a line across the window below
fn header(ui: &mut Ui) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("About {}", crate::TITLE))
                .font(theme::semibold(14.0))
                .color(theme::ink()),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::compact_icon_button(ui, Icon::Close, "Close (Esc)").clicked() {
                ui.close();
            }
        });
    });
    ui.add_space(f32::from(TITLE_MARGIN));
    // From edge to edge of the window, through its margin
    let margin = f32::from(widgets::dialog_frame().inner_margin.left);
    let (line, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(
        (line.left() - margin)..=(line.right() + margin),
        line.center().y,
        Stroke::new(1.0, theme::line()),
    );
}

/// The authors' names, without their emails: `Name <email>:Other` as Cargo gives them
fn author(authors: &str) -> String {
    authors
        .split(':')
        .map(|a| a.split('<').next().unwrap_or(a).trim())
        .filter(|a| !a.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// What draws the app: the graphics API, then the GPU when the system names it
pub fn renderer(state: Option<&eframe::egui_wgpu::RenderState>) -> String {
    let Some(state) = state else {
        return String::new();
    };
    let info = state.adapter.get_info();
    let api = match info.backend {
        eframe::egui_wgpu::wgpu::Backend::Vulkan => "Vulkan".to_owned(),
        eframe::egui_wgpu::wgpu::Backend::Metal => "Metal".to_owned(),
        eframe::egui_wgpu::wgpu::Backend::Dx12 => "DirectX 12".to_owned(),
        eframe::egui_wgpu::wgpu::Backend::Gl if cfg!(target_arch = "wasm32") => "WebGL".to_owned(),
        eframe::egui_wgpu::wgpu::Backend::Gl => "OpenGL".to_owned(),
        eframe::egui_wgpu::wgpu::Backend::BrowserWebGpu => "WebGPU".to_owned(),
        other => format!("{other:?}"),
    };
    if info.name.is_empty() {
        api
    } else {
        format!("{api}, {}", info.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authors_lose_their_emails() {
        assert_eq!(author("Ann Lee <ann@example.com>"), "Ann Lee");
        assert_eq!(author("Ann Lee <a@b.c>:Bo"), "Ann Lee, Bo");
        assert_eq!(author(""), "");
    }
}
