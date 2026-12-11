//! How a flight looks in the scene: the scene's colors in the theme, and the aircraft and the
//! home point at a time.

use egui::Color32;
use flight_model::{Angle, Channel, FlightLog};
use flight_scene::geo::{mercator, Local};
use flight_scene::{Pose, Sky, Style, Track};

use crate::panels::attitude;
use crate::theme;

/// How much of the background the imagery takes in the dark theme, out of 255
const IMAGERY_DIM: u8 = 40;

fn rgba(color: Color32) -> [u8; 4] {
    color.to_srgba_unmultiplied()
}

/// The sky over the imagery: a hazy horizon, blue above, a little quieter in the dark theme
pub(super) fn sky() -> Sky {
    if theme::palette().dark {
        Sky {
            horizon: [0xa4, 0xb4, 0xc6, 0xff],
            zenith: [0x3a, 0x66, 0x9c, 0xff],
        }
    } else {
        Sky {
            horizon: [0xc9, 0xd7, 0xe6, 0xff],
            zenith: [0x56, 0x8a, 0xc8, 0xff],
        }
    }
}

/// The scene in the theme's colors
pub(super) fn style(pixels_per_point: f32) -> Style {
    Style {
        background: rgba(theme::bg()),
        sky: None,
        ground: rgba(theme::panel()),
        // Quieter in the dark theme, so that the track stands out on the imagery
        imagery_tint: {
            let [r, g, b, _] = rgba(theme::bg());
            [
                r,
                g,
                b,
                if theme::palette().dark {
                    IMAGERY_DIM
                } else {
                    0
                },
            ]
        },
        // The imagery is dark and busy in both themes, like the satellite map
        casing: rgba(theme::DARK.sunken),
        // The aircraft and its camera as the attitude panel draws them
        aircraft: attitude::aircraft_colors(),
        camera: rgba(theme::accent()),
        home: rgba(theme::warning()),
        stem: [0xf4, 0xf5, 0xf7, 0xb0],
        line_width: 3.5 * pixels_per_point,
        curtain: 0.32,
        curtain_shown: 1.0,
        track_shown: 1.0,
        model_pixels: 24.0 * pixels_per_point,
    }
}

/// The aircraft at a time, in the frame of the view: on the track, smoothed as it is; a ghost
/// where the log lost it, between the points around the break. `takeoff` is the height of the
/// takeoff above the sea, and `land` the land's at a place of the world.
pub(super) fn pose_at(
    local: &Local,
    track: &Track,
    takeoff: f32,
    land: &dyn Fn([f64; 2]) -> f32,
    flight: &FlightLog,
    t: f64,
) -> Option<Pose> {
    // Where the log lost the aircraft: on the dashes across the break, its angles guessed too
    let located = track.locate(t);
    let ghost = located.is_some_and(|(_, lost)| lost.is_some());
    let value = |channel| {
        if ghost {
            flight.value_guessed_at(channel, t)
        } else {
            flight.value_at(channel, t)
        }
        .filter(|v| !v.is_nan())
    };
    let (position, floor) = match located {
        Some((position, _)) => {
            let world = track
                .origin
                .to_world(f64::from(position[0]), f64::from(position[1]));
            let placed = local.place(&track.origin).apply(position);
            (placed, land(world))
        }
        None => {
            let (lat, lon) = (value(Channel::Latitude)?, value(Channel::Longitude)?);
            let (x, y) = mercator(lat, lon);
            let floor = land([x, y]);
            let height = value(Channel::HeightAboveTakeoff)
                .map_or(floor, |h| takeoff + h as f32);
            (local.position(lat, lon, height), floor)
        }
    };
    let angle = |a| value(Channel::Attitude(a)).map_or(0.0, |v| (v as f32).to_radians());
    Some(Pose {
        position,
        floor,
        yaw: angle(Angle::Yaw),
        pitch: angle(Angle::Pitch),
        roll: angle(Angle::Roll),
        gimbal: value(Channel::Gimbal(Angle::Pitch))
            .zip(value(Channel::Gimbal(Angle::Yaw)))
            .map(|(pitch, yaw)| ((pitch as f32).to_radians(), (yaw as f32).to_radians())),
        ghost,
        obstacles: [None; 4],
    })
}

/// The obstacles within 10 m on each side, in front, on the right, behind and on the left:
/// amber, red within 4 m
pub(super) fn obstacles_at(flight: &FlightLog, t: f64) -> [Option<(f64, Color32)>; 4] {
    use flight_model::Direction;
    [
        Direction::Front,
        Direction::Right,
        Direction::Back,
        Direction::Left,
    ]
    .map(|direction| {
        let distance = flight
            .value_at(Channel::Obstacle(direction), t)
            .filter(|d| d.is_finite() && *d <= OBSTACLE_NEAR)?;
        let color = if distance <= OBSTACLE_CLOSE {
            theme::error()
        } else {
            theme::warning()
        };
        Some((distance, color))
    })
}

/// Meters within which an obstacle shows around the aircraft, and turns red
const OBSTACLE_NEAR: f64 = 10.0;
const OBSTACLE_CLOSE: f64 = 4.0;

/// The home point at a time, on the ground, in the frame of the view
pub(super) fn home_at(
    local: &Local,
    land: &dyn Fn([f64; 2]) -> f32,
    flight: &FlightLog,
    t: f64,
) -> Option<[f32; 3]> {
    let value = |channel| flight.value_at(channel, t).filter(|v| !v.is_nan());
    let (lat, lon) = (
        value(Channel::HomeLatitude)?,
        value(Channel::HomeLongitude)?,
    );
    let (x, y) = mercator(lat, lon);
    Some(local.position(lat, lon, land([x, y])))
}
