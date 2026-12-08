//! The window around the app, which the top bar stands for. On macOS the top bar is the title
//! bar: the content goes under it, and the system's buttons sit over its left end, centered on
//! its height. Elsewhere the system keeps its title bar, and on the web the page has none.
//! Dragging an empty place of the top bar moves the window, a double click zooms it, and the
//! window's title names the open flight.

use egui::{Context, Rect, Response, Sense, Ui, ViewportCommand};

/// The width the system's window buttons take at the left of the top bar: on macOS, out of full
/// screen, where they hide with the menu bar
pub fn buttons_width(ctx: &Context) -> f32 {
    let full_screen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
    if cfg!(target_os = "macos") && !full_screen {
        BUTTONS_WIDTH
    } else {
        0.0
    }
}

/// From the window's left edge to the end of its zoom button, with room after it: the buttons
/// as far from the left edge as from the top, 20 points apart and 14 wide
const BUTTONS_WIDTH: f32 = 96.0;

/// The empty places of the top bar, `rect`, move and zoom the window as a title bar does. Called
/// before the bar's controls are added, which take the pointer over it.
pub fn title_bar(ui: &mut Ui, rect: Rect) -> Response {
    let response = ui.interact(
        rect,
        ui.scope_id().with("title_bar"),
        Sense::click_and_drag(),
    );
    if cfg!(not(target_arch = "wasm32")) {
        if response.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if response.double_clicked() {
            let zoomed = ui.input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::Maximized(!zoomed));
        }
    }
    response
}

/// Names the window, or on the web the page's tab, after `title`
pub fn set_title(ctx: &Context, title: &str) {
    #[cfg(not(target_arch = "wasm32"))]
    ctx.send_viewport_cmd(ViewportCommand::Title(title.to_owned()));
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ctx;
        if let Some(document) = web_sys::window().and_then(|window| window.document()) {
            document.set_title(title);
        }
    }
}

/// Centers the system's window buttons on the height of the top bar, `center` points from the
/// window's top, and as far from the window's left edge as from its top, as in the system's apps
/// with a tall toolbar. The system puts them back at its own place when the window resizes:
/// called every frame, it moves them only when they moved.
#[cfg(target_os = "macos")]
pub fn place_buttons(frame: &eframe::Frame, ctx: &Context, center: f32) {
    use objc2_app_kit::{NSView, NSWindowButton};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    // In full screen they are in the menu bar, which shows over the content
    if ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
        return;
    }
    let Ok(handle) = frame.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: the handle's view is the window's content view, alive while the frame is drawn,
    // and the app draws on the main thread
    let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    let Some(window) = view.window() else {
        return;
    };
    let buttons = [
        NSWindowButton::CloseButton,
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ]
    .map(|kind| window.standardWindowButton(kind));
    let Some(close) = &buttons[0] else {
        return;
    };
    // The buttons are in the title bar's view, in its container: the container grows to twice
    // the center, so that the buttons centered in it are centered on the top bar
    // SAFETY: views of the window, read and moved on the main thread
    let Some(container) = (unsafe { close.superview().and_then(|bar| bar.superview()) }) else {
        return;
    };
    let height = f64::from(center) * 2.0;
    let mut rect = container.frame();
    let bottom = window.frame().size.height - height;
    if (rect.size.height - height).abs() > 0.5 || (rect.origin.y - bottom).abs() > 0.5 {
        rect.size.height = height;
        rect.origin.y = bottom;
        container.setFrame(rect);
    }
    let top = (height - close.frame().size.height) / 2.0;
    // Their spacing is the system's: kept from the first two
    let spacing = match &buttons[1] {
        Some(next) => next.frame().origin.x - close.frame().origin.x,
        None => 20.0,
    };
    for (index, button) in buttons.iter().enumerate() {
        let Some(button) = button else {
            continue;
        };
        let mut origin = button.frame().origin;
        let x = top + index as f64 * spacing;
        if (origin.x - x).abs() > 0.5 || (origin.y - top).abs() > 0.5 {
            origin.x = x;
            origin.y = top;
            button.setFrameOrigin(origin);
        }
    }
}
