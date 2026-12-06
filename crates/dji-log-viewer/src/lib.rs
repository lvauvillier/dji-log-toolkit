//! The flight log viewer as a widget that an app embeds: the panels, the layouts, the timeline
//! and the theme, drawn with egui. It opens no window and no file, keeps no key and saves nothing:
//! its host gives it a session and options, draws its parts where it wants them, and runs the
//! work its commands start.

pub mod export;
pub mod layouts;
pub mod panels;
mod shortcuts;
pub mod theme;
mod timeline;
mod toasts;
pub mod ui;
pub mod units;
mod viewer;

pub use shortcuts::{shortcut_keys, shortcut_tip, NEW_LAYOUT};
pub use timeline::clock;
pub use viewer::{flight_title, title, Started, Viewer, ViewerOptions};
/// Gives the map its renderer: once, before the first viewer, with the render state of egui's
/// wgpu backend
pub use walkers::install_renderer as install_map_renderer;
