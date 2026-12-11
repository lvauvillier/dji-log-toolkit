//! The dialog of an encrypted log that couldn't be opened: why, and the way to the App Key

use egui::{Align, Layout, RichText};

use dji_log_viewer::theme;
use dji_log_viewer::ui::widgets::{self, Kind};

/// What the dialog was answered
pub enum Answer {
    /// To the settings, to set the key: the log opens once it is
    Settings,
    /// Left as it is: the log won't open
    Cancel,
}

/// Shows the dialog while `reason` is some: why the log waits, or none when no key is set.
/// Esc or a click outside cancels.
pub fn ui(reason: Option<&str>, ctx: &egui::Context) -> Option<Answer> {
    let mut answer = None;
    let response = egui::Modal::new(egui::Id::unique("key_needed"))
        .frame(widgets::dialog_frame())
        .show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(
                RichText::new("App Key required")
                    .font(theme::semibold(15.0))
                    .color(theme::ink()),
            );
            ui.add_space(8.0);
            let text = reason.unwrap_or(
                "This log is encrypted. Add your DJI App Key in the settings to open it.",
            );
            ui.label(
                RichText::new(text)
                    .font(theme::body(13.5))
                    .color(theme::ink_2()),
            );
            ui.add_space(18.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::button(ui, Kind::Primary, None, "Open settings").clicked() {
                    answer = Some(Answer::Settings);
                }
                if widgets::button(ui, Kind::Quiet, None, "Cancel").clicked() {
                    answer = Some(Answer::Cancel);
                }
            });
        });
    if answer.is_none() && response.should_close() {
        answer = Some(Answer::Cancel);
    }
    answer
}
