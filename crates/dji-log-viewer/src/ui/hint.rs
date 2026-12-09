//! What a part of the map's overlays is, said at once when the pointer is over it: the part
//! outlined, and under it, in the frame of the layers' panel, its name in capitals, its values
//! each on a line, and a sentence about it where they need one.

use egui::{vec2, Pos2, Rect, RectAlign, Response, Stroke, Ui};

use crate::theme;
use crate::ui::widgets;

/// What a part is
pub struct Hint {
    pub title: &'static str,
    /// Its values, each named
    pub values: Vec<(&'static str, String)>,
    /// A sentence about it, where its values need one
    pub detail: Option<&'static str>,
}

/// How a part is outlined while the pointer is over it
pub enum Outline {
    Rect(Rect),
    Circle(Pos2, f32),
}

impl Outline {
    fn rect(&self) -> Rect {
        match *self {
            Outline::Rect(rect) => rect,
            Outline::Circle(at, r) => Rect::from_center_size(at, egui::Vec2::splat(2.0 * r)),
        }
    }
}

/// Where the hint opens from its part
#[derive(Clone, Copy)]
pub enum Side {
    Below,
    Above,
    Left,
    Right,
}

/// Where the context keeps whether hints are shown, as the viewer sets it each frame
const SHOWN: &str = "dji_log_viewer_hints_shown";

/// Shows the hints, or not, from this frame on
pub fn set_shown(ctx: &egui::Context, shown: bool) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique(SHOWN), shown));
}

/// Whether the pointer is over `area`: a hover only, the map under it still dragged. Never while
/// the hints are off.
pub fn hovered(ui: &Ui, area: Rect, id: &str) -> Option<(Response, Pos2)> {
    let shown = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(egui::Id::unique(SHOWN)))
        .unwrap_or(true);
    if !shown {
        return None;
    }
    let response = ui.interact(area, ui.scope_id().with(("hint", id)), egui::Sense::hover());
    let pointer = response.hover_pos()?;
    Some((response, pointer))
}

/// Outlines a part and shows its hint at once, not after the pointer rests as egui's tooltips
/// do, on `side` of the part, `gap` points away
pub fn show(ui: &Ui, response: &Response, outline: Outline, side: Side, gap: f32, hint: Hint) {
    let painter = ui.painter();
    let stroke = Stroke::new(1.0, theme::ink().gamma_multiply(0.7));
    match outline {
        Outline::Rect(rect) => {
            painter.rect_stroke(rect, 3.0, stroke, egui::StrokeKind::Outside);
        }
        Outline::Circle(at, r) => {
            painter.circle_stroke(at, r, stroke);
        }
    }
    let rect = outline.rect();
    let (at, align) = match side {
        Side::Below => (rect.center_bottom() + vec2(0.0, gap), RectAlign::BOTTOM),
        Side::Above => (rect.center_top() - vec2(0.0, gap), RectAlign::TOP),
        Side::Left => (rect.left_center() - vec2(gap, 0.0), RectAlign::LEFT),
        Side::Right => (rect.right_center() + vec2(gap, 0.0), RectAlign::RIGHT),
    };
    let mut tooltip = egui::Tooltip::for_widget(response);
    tooltip.popup = tooltip
        .popup
        .at_position(at)
        .align(align)
        .align_alternatives(&[])
        .frame(widgets::popup_frame().inner_margin(egui::Margin::symmetric(10, 8)));
    tooltip.show(|ui| {
        const WIDTH: f32 = 200.0;
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
        ui.label(widgets::caps(hint.title, theme::mono(10.0), theme::ink_2()));
        ui.add_space(4.0);
        for (name, value) in &hint.values {
            let (line, _) = ui.allocate_exact_size(vec2(WIDTH, 20.0), egui::Sense::hover());
            let painter = ui.painter();
            painter.text(
                line.left_center(),
                egui::Align2::LEFT_CENTER,
                *name,
                theme::mono(12.0),
                theme::ink_3(),
            );
            painter.text(
                line.right_center(),
                egui::Align2::RIGHT_CENTER,
                value,
                theme::mono(12.0),
                theme::ink(),
            );
        }
        if let Some(detail) = hint.detail {
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(detail)
                        .font(theme::mono(11.0))
                        .color(theme::ink_3()),
                )
                .wrap(),
            );
        }
    });
}
