//! The flight log viewer as a widget that an app embeds: the panels, the layouts, the timeline
//! and the theme, drawn with egui. It opens no window and no file, keeps no key and saves nothing:
//! its host gives it a session and options, draws its parts where it wants them, commands it, and
//! reads what happened in it with [`Viewer::events`]. The work of its commands (opening a log, an
//! export) runs off the UI thread by itself.

pub mod commands;
pub mod features;
pub mod jobs;
pub mod layouts;
pub mod panels;
mod shortcuts;
pub mod theme;
mod timeline;
mod toasts;
pub mod ui;
pub mod units;
mod viewer;

pub use features::{Feature, Features, Fixed};
pub use shortcuts::{shortcut_keys, shortcut_tip, NEW_LAYOUT};
pub use timeline::clock;
pub use viewer::{flight_title, title, Event, Viewer, ViewerOptions, ViewerState};
/// Gives the map its renderers, in 2D and in 3D: once, before the first viewer, with the render
/// state of egui's wgpu backend
///
/// # Panics
///
/// Without a render state: egui doesn't draw with wgpu.
pub fn install_map_renderer(render_state: Option<&egui_wgpu::RenderState>) {
    walkers::install_renderer(render_state);
    if let Some(render_state) = render_state {
        panels::scene::install_renderer(render_state);
    }
}
