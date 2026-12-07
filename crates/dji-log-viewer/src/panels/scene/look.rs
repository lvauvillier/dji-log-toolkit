//! How a flight looks in the scene: the scene's colors in the theme, and the aircraft and the
//! home point at a time.

use egui::Color32;
use flight_model::{Angle, Channel, FlightLog};
use flight_scene::{Ground, Pose, Style, Track};

use crate::panels::attitude;
use crate::theme;

/// How much of the background the imagery takes in the dark theme, out of 255
const IMAGERY_DIM: u8 = 40;

fn rgba(color: Color32) -> [u8; 4] {
    color.to_srgba_unmultiplied()
}

/// The scene in the theme's colors
pub(super) fn style(pixels_per_point: f32) -> Style {
    Style {
        background: rgba(theme::bg()),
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
        model_pixels: 24.0 * pixels_per_point,
    }
}

/// The aircraft at a time, in the scene: on the track, smoothed as it is; a ghost where the log
/// lost it, between the points around the break
pub(super) fn pose_at(ground: &Ground, track: &Track, flight: &FlightLog, t: f64) -> Option<Pose> {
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
    let position = match located {
        Some((position, _)) => position,
        None => {
            let (lat, lon) = (value(Channel::Latitude)?, value(Channel::Longitude)?);
            let height = value(Channel::HeightAboveTakeoff)
                .map_or_else(|| ground.ground_at(lat, lon), |h| h as f32);
            ground.position(lat, lon, height)
        }
    };
    let angle = |a| value(Channel::Attitude(a)).map_or(0.0, |v| (v as f32).to_radians());
    Some(Pose {
        position,
        yaw: angle(Angle::Yaw),
        pitch: angle(Angle::Pitch),
        roll: angle(Angle::Roll),
        gimbal: value(Channel::Gimbal(Angle::Pitch))
            .zip(value(Channel::Gimbal(Angle::Yaw)))
            .map(|(pitch, yaw)| ((pitch as f32).to_radians(), (yaw as f32).to_radians())),
        ghost,
    })
}

/// The home point at a time, on the ground
pub(super) fn home_at(ground: &Ground, flight: &FlightLog, t: f64) -> Option<[f32; 3]> {
    let value = |channel| flight.value_at(channel, t).filter(|v| !v.is_nan());
    let (lat, lon) = (
        value(Channel::HomeLatitude)?,
        value(Channel::HomeLongitude)?,
    );
    Some(ground.position(lat, lon, ground.ground_at(lat, lon)))
}
