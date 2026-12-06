//! The toasts: short messages over the viewer, which go away by themselves

use egui::{Align2, CornerRadius, Frame, Margin, Order, Sense, Stroke, Ui, Vec2};

use crate::layouts::Removed;
use crate::theme;
use crate::ui::icons::Icon;
use crate::ui::widgets::{self, Kind, Tone};

pub struct Toast {
    pub message: String,
    pub tone: Tone,
    /// `egui` time when it goes away
    pub until: f64,
    /// What its Undo button puts back
    pub undo: Option<Removed>,
}

/// What the user did to a toast, by its index
pub enum Action {
    Undo(usize),
    Close(usize),
}

/// Gives each new toast its time, and drops those whose time is over
pub fn expire(toasts: &mut Vec<Toast>, ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    for toast in toasts.iter_mut() {
        if toast.until.is_nan() {
            let seconds = if toast.tone == Tone::Error { 10.0 } else { 5.0 };
            toast.until = now + seconds;
        }
    }
    toasts.retain(|toast| toast.until > now);
    if let Some(next) = toasts.iter().map(|t| t.until).reduce(f64::min) {
        ctx.request_repaint_after_secs((next - now) as f32);
    }
}

/// Draws the toasts over the viewer, and gives what the user did to one
pub fn ui(toasts: &[Toast], ui: &Ui) -> Option<Action> {
    if toasts.is_empty() {
        return None;
    }
    let mut closed = None;
    let mut undone = None;
    egui::Area::new(egui::Id::unique("toasts"))
        .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-16.0, -64.0))
        .order(Order::Foreground)
        .show(ui.ctx(), |ui| {
            for (index, toast) in toasts.iter().enumerate() {
                Frame::new()
                    .fill(theme::panel())
                    .stroke(Stroke::new(1.0, theme::line()))
                    .corner_radius(CornerRadius::same(theme::CONTROL_RADIUS))
                    .shadow(theme::shadow())
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_max_width(360.0);
                        ui.horizontal(|ui| {
                            let color = match toast.tone {
                                Tone::Error => theme::error(),
                                Tone::Warning => theme::warning(),
                                Tone::Accent => theme::accent(),
                                Tone::Neutral => theme::ink_3(),
                            };
                            let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                            ui.painter().circle_filled(dot.center(), 4.0, color);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&toast.message).color(theme::ink()),
                                )
                                .wrap(),
                            );
                            if toast.undo.is_some()
                                && widgets::button(ui, Kind::Quiet, None, "Undo").clicked()
                            {
                                undone = Some(index);
                            }
                            if widgets::icon_button(ui, Icon::Close, "Dismiss").clicked() {
                                closed = Some(index);
                            }
                        });
                    });
                ui.add_space(8.0);
            }
        });
    undone.map(Action::Undo).or(closed.map(Action::Close))
}
