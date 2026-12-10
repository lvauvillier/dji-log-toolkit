//! The states of the flight as lanes on the time axis of the charts: one lane per state, named
//! above its bar, its values as colored spans named inside when they fit

use egui::emath::{lerp, remap, remap_clamp};
use egui::{
    Color32, CornerRadius, FadeOut, HighlightState, Id, Painter, Rangef, Rect, Role, Sense, Shape,
    Ui, WidgetInfo,
};
use egui_plot::PlotTransform;
use flight_model::{Channel, Flag, FlightLog};

use crate::theme;

/// The states shown, in this order, then the flags that were on at least once
const CHANNELS: [Channel; 8] = [
    Channel::FlightMode,
    Channel::GoHomeStatus,
    Channel::OnGround,
    Channel::MotorsOn,
    Channel::RemoteModeSwitch,
    Channel::GimbalMode,
    Channel::PositionSource,
    Channel::RtkSolution,
];

/// Room between two lanes, and between two spans, in points
const LANE_GAP: f32 = 3.0;
const SPAN_GAP: f32 = 1.0;
/// The row of a lane's name above its bar, and the least height its bar keeps under it
const NAME_HEIGHT: f32 = 14.0;
const BAR_MIN: f32 = 4.0;
/// The least and most height of a lane, its name and bar: lanes that don't fit at the least
/// scroll, and those that would be higher than the most keep it, at the top
const LANE_MIN: f32 = 32.0;
const LANE_MAX: f32 = 40.0;

pub struct Lane {
    pub name: &'static str,
    pub spans: Vec<Span>,
}

pub struct Span {
    pub from: f64,
    pub to: f64,
    pub label: String,
    pub color: Color32,
}

/// The lanes of a flight: the states that have at least one value drawn
pub fn lanes(flight: &FlightLog) -> Vec<Lane> {
    let flags = flight
        .channels()
        .filter(|channel| matches!(channel, Channel::Flag(_)));
    let times = &flight.timeline.t;
    CHANNELS
        .into_iter()
        .chain(flags)
        .filter_map(|channel| {
            let states = flight.states(channel)?;
            let spans: Vec<Span> = states
                .runs(times.len())
                .filter_map(|(start, end, value)| {
                    let color = theme::state_color(channel, value)?;
                    Some(Span {
                        from: *times.get(start)?,
                        to: *times.get(end).or(times.last())?,
                        label: value.label.clone(),
                        color,
                    })
                })
                .collect();
            (!spans.is_empty()).then(|| Lane {
                name: name(channel),
                spans,
            })
        })
        .collect()
}

/// The name of a lane, above its bar
fn name(channel: Channel) -> &'static str {
    match channel {
        Channel::FlightMode => "Flight mode",
        Channel::GoHomeStatus => "Return home",
        Channel::OnGround => "Flight",
        Channel::MotorsOn => "Motors",
        Channel::RemoteModeSwitch => "Mode switch",
        Channel::GimbalMode => "Gimbal",
        Channel::PositionSource => "Position",
        Channel::RtkSolution => "RTK",
        Channel::Flag(flag) => match flag {
            Flag::CompassError => "Compass error",
            Flag::Vibrating => "Vibrating",
            Flag::OutOfLimit => "Out of limit",
            Flag::MotorBlocked => "Motor blocked",
            Flag::NotEnoughForce => "Not enough force",
            Flag::LowBattery => "Low battery",
            Flag::CriticalBattery => "Critical battery",
            Flag::AvoidingObstacle => "Avoid. obstacle",
            Flag::Braking => "Braking",
            Flag::NearDistanceLimit => "Near dist. limit",
            Flag::NearHeightLimit => "Near height limit",
        },
        _ => "",
    }
}

/// The value of the plot's y axis at the middle of a lane: the first lane is at the top
pub fn lane_center(index: usize, count: usize) -> f64 {
    (count - index) as f64 - 0.5
}

/// How many lanes of the y axis show in a plot `height` points high: as many as fit at their
/// least height when they don't all do; else all of them and room under them, so that none is
/// higher than the most
pub fn lanes_shown(height: f32, count: usize) -> f64 {
    let count = count.max(1) as f64;
    let fit = (height / LANE_MIN).floor().max(1.0) as f64;
    if fit < count {
        fit
    } else {
        count.max(f64::from(height / LANE_MAX))
    }
}

/// The lanes' scroll bar, when they don't all fit: drawn and handled as egui does those of its
/// scroll areas, with the style's scroll settings. Over the right side of the lanes, it shows
/// while the pointer is `over` them or they are `scrolling`, widens over it, and its handle is
/// dragged or the bar clicked to jump there. Returns the top of the lanes the user asks for.
pub fn scroll_bar(
    ui: &Ui,
    id: Id,
    transform: &PlotTransform,
    count: usize,
    over: bool,
    scrolling: bool,
) -> Option<f64> {
    let bounds = transform.bounds();
    let (count, top) = (count as f64, bounds.max()[1]);
    let shown = top - bounds.min()[1];
    let max_offset = count - shown;
    if max_offset <= 1e-6 {
        return None;
    }
    let frame = *transform.frame();
    let style = ui.spacing().scroll;
    let outer_hover_t = if style.floating {
        ui.delayed_highlight(
            id.with("outer_hover"),
            HighlightState::new(over, scrolling),
            FadeOut::Animated,
        )
    } else {
        1.0
    };
    let max_cross = frame.right() - style.bar_outer_margin;
    // The whole width senses the pointer, even while the bar is thin
    let bar = Rect::from_x_y_ranges(max_cross - style.bar_width..=max_cross, frame.y_range());
    let response = ui.interact(bar, id, Sense::CLICK | Sense::DRAG);
    response.widget_info(|| WidgetInfo::new(Role::ScrollBar));
    let pressed = response.is_pointer_button_down_on() || response.dragged();
    let hover_t = ui.delayed_highlight(
        response.id,
        HighlightState::new(response.hovered(), pressed),
        FadeOut::Animated,
    );
    let width = if style.floating {
        lerp(style.floating_width..=style.bar_width, hover_t)
    } else {
        style.bar_width
    };
    let cross = Rangef::new(max_cross - width, max_cross);
    let track = frame.y_range();
    let length = (track.span() * (shown / count) as f32)
        .max(style.handle_min_length)
        .min(track.span());
    let travel = track.min..=track.max - length;
    let handle_at = |top: f64| {
        let y = remap_clamp(
            (count - top) as f32,
            0.0..=max_offset as f32,
            travel.clone(),
        );
        Rect::from_x_y_ranges(cross, y..=y + length)
    };

    // Dragged by where the handle was grabbed, or by its middle from a click in the bar
    let grab_id = id.with("grab");
    let mut asked = None;
    if let Some(pointer) = response.interact_pointer_pos() {
        let handle = handle_at(top);
        let grab = ui.ctx().data_mut(|data| {
            *data.get_temp_mut_or_insert_with(grab_id, || {
                if handle.contains(pointer) {
                    pointer.y - handle.top()
                } else {
                    length / 2.0
                }
            })
        });
        let y = (pointer.y - grab).clamp(*travel.start(), *travel.end());
        let offset = if travel.end() > travel.start() {
            remap(y, travel.clone(), 0.0..=max_offset as f32)
        } else {
            0.0
        };
        asked = Some(count - f64::from(offset));
    } else {
        ui.ctx().data_mut(|data| data.remove::<f32>(grab_id));
    }

    // Where it is asked for, without waiting for the next frame
    let handle = handle_at(asked.unwrap_or(top));
    let widgets = &ui.visuals().widgets;
    let color_of = |visuals: &egui::style::WidgetVisuals| {
        if style.foreground_color {
            visuals.fg_stroke.color
        } else {
            visuals.bg_fill
        }
    };
    let over_handle = response.hovered()
        && ui.input(|i| i.pointer.latest_pos().is_some_and(|p| handle.contains(p)));
    let (visuals, color) = if response.is_pointer_button_down_on() {
        (&widgets.active, color_of(&widgets.active))
    } else if over_handle {
        let color = color_of(&widgets.inactive).lerp_to_gamma(color_of(&widgets.hovered), hover_t);
        (&widgets.hovered, color)
    } else {
        (&widgets.inactive, color_of(&widgets.inactive))
    };
    let (handle_opacity, background_opacity) = if style.floating {
        let handle = lerp(
            style.dormant_handle_opacity..=style.active_handle_opacity,
            outer_hover_t,
        );
        let background = lerp(
            style.dormant_background_opacity..=style.active_background_opacity,
            outer_hover_t,
        );
        (
            lerp(handle..=style.interact_handle_opacity, hover_t),
            lerp(background..=style.interact_background_opacity, hover_t),
        )
    } else {
        (1.0, 1.0)
    };
    let painter = ui.painter();
    painter.rect_filled(
        Rect::from_x_y_ranges(cross, track),
        visuals.corner_radius,
        ui.visuals()
            .extreme_bg_color
            .gamma_multiply(background_opacity),
    );
    painter.rect_filled(
        handle,
        visuals.corner_radius,
        color.gamma_multiply(handle_opacity),
    );
    asked
}

/// The lane at a value of the y axis
pub fn lane_at(y: f64, count: usize) -> Option<usize> {
    let from_top = count as f64 - y;
    (from_top >= 0.0 && from_top < count as f64).then_some(from_top as usize)
}

/// The rectangle of a lane in the plot
fn lane_rect(transform: &PlotTransform, index: usize, count: usize) -> Rect {
    let center = lane_center(index, count);
    let top = transform.position_from_point_y(center + 0.5);
    let bottom = transform.position_from_point_y(center - 0.5);
    let frame = transform.frame();
    Rect::from_x_y_ranges(
        frame.x_range(),
        (top + LANE_GAP / 2.0)..=(bottom - LANE_GAP / 2.0),
    )
}

/// The bar of a lane, under its name: the name takes what the bar can spare of the lane
fn bar_rect(transform: &PlotTransform, index: usize, count: usize) -> Rect {
    let mut lane = lane_rect(transform, index, count);
    lane.min.y += name_height(lane);
    lane
}

fn name_height(lane: Rect) -> f32 {
    NAME_HEIGHT.min(lane.height() - BAR_MIN).max(0.0)
}

/// The fills of the spans, to draw under the lines of the pointer and the playhead
pub fn fills(lanes: &[Lane], transform: &PlotTransform) -> Vec<Shape> {
    let frame = *transform.frame();
    let mut shapes = Vec::new();
    for (index, lane) in lanes.iter().enumerate() {
        let lane_rect = bar_rect(transform, index, lanes.len());
        for span in &lane.spans {
            let Some(rect) = span_rect(transform, lane_rect, span, frame) else {
                continue;
            };
            // Cut to the plot: lanes scrolled half out of it
            let rect = rect.intersect(frame);
            if rect.height() > 0.0 {
                shapes.push(Shape::rect_filled(rect, CornerRadius::same(2), span.color));
            }
        }
    }
    shapes
}

/// The names of the lanes above their bars, then those of the spans that fit in them, over the
/// lines
pub fn labels(painter: &Painter, lanes: &[Lane], transform: &PlotTransform) {
    let frame = *transform.frame();
    let name_font = theme::mono(10.5);
    for (index, lane) in lanes.iter().enumerate() {
        let whole = lane_rect(transform, index, lanes.len());
        let room = name_height(whole);
        if room >= 9.0 {
            let galley =
                painter.layout_no_wrap(lane.name.to_owned(), name_font.clone(), theme::ink_3());
            let at = egui::pos2(
                frame.left() + 2.0,
                whole.top() + (room - galley.size().y) / 2.0,
            );
            painter.galley(at, galley, theme::ink_3());
        }
        let lane_rect = bar_rect(transform, index, lanes.len());
        if lane_rect.height() < 10.0 {
            continue;
        }
        // As large as the lane allows, from 11.5 to 13 points
        let font = theme::body((lane_rect.height() * 0.8).clamp(11.5, 13.0));
        for span in &lane.spans {
            let Some(rect) = span_rect(transform, lane_rect, span, frame) else {
                continue;
            };
            let ink = ink_on(span.color);
            let galley = painter.layout_no_wrap(span.label.clone(), font.clone(), ink);
            if galley.size().x + 8.0 > rect.width() {
                continue;
            }
            let at = egui::pos2(rect.left() + 4.0, rect.center().y - galley.size().y / 2.0);
            painter.galley(at, galley, ink);
        }
    }
}

/// A span's rectangle in its lane, cut to the plot; None when out of it
fn span_rect(transform: &PlotTransform, lane: Rect, span: &Span, frame: Rect) -> Option<Rect> {
    let left = transform.position_from_point_x(span.from) + SPAN_GAP / 2.0;
    let right = transform.position_from_point_x(span.to) - SPAN_GAP / 2.0;
    let left = left.max(frame.left());
    let right = right.min(frame.right());
    // A span of a frame or two still shows
    (right > left - 3.0)
        .then(|| Rect::from_x_y_ranges(left..=right.max(left + 3.0), lane.y_range()))
}

/// Dark text on a light fill, light text on a dark one
fn ink_on(fill: Color32) -> Color32 {
    let [r, g, b, _] = fill.to_array();
    let luminance = 0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b);
    if luminance > 150.0 {
        theme::chrome()
    } else {
        theme::ink()
    }
}

/// The span under a time in a lane
pub fn span_at(lane: &Lane, t: f64) -> Option<&Span> {
    lane.spans.iter().find(|s| (s.from..s.to).contains(&t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lanes_that_dont_fit_at_their_least_height_scroll() {
        assert_eq!(lanes_shown(180.0, 5), 5.0);
        // No higher than the most, room left under them
        assert_eq!(lanes_shown(400.0, 5), 10.0);
        assert_eq!(lanes_shown(100.0, 5), 3.0);
        // One at least, in a plot too low even for it
        assert_eq!(lanes_shown(10.0, 5), 1.0);
    }
}
