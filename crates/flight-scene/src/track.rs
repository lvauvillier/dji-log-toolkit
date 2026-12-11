//! The track of the flight in the scene: a line at its height, widened on the screen, and a
//! curtain from it down to the ground.

use crate::geo::Local;
use crate::math::{self, Vec3};
use crate::mesh::SolidVertex;

/// A point of the track, given by its host
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathPoint {
    /// Seconds since the start of the log
    pub t: f64,
    pub lat: f64,
    pub lon: f64,
    /// Meters above the takeoff
    pub height: f32,
    /// sRGB
    pub color: [u8; 4],
    /// The line breaks before this point: a gap in the log
    pub breaks: bool,
}

/// The track in the scene, in the flight's own frame
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    /// The frame its points are in: around the takeoff
    pub origin: Local,
    pub points: Vec<TrackPoint>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackPoint {
    pub t: f64,
    /// In the track's frame, its height above the sea
    pub position: Vec3,
    /// The height of the ground under it, above the sea
    pub ground: f32,
    pub color: [u8; 4],
    pub breaks: bool,
}

impl Track {
    /// The track of the points in `origin`'s frame: their heights above the takeoff, which is
    /// `takeoff` meters above the sea, and over the land at `floor`'s height, above the sea
    pub fn new(
        origin: Local,
        takeoff: f32,
        path: &[PathPoint],
        floor: &dyn Fn(f64, f64) -> f32,
    ) -> Track {
        let points = path
            .iter()
            .filter(|p| p.lat.is_finite() && p.lon.is_finite())
            .map(|p| {
                let floor = floor(p.lat, p.lon);
                // Without a height, along the ground
                let height = if p.height.is_finite() {
                    takeoff + p.height
                } else {
                    floor
                };
                TrackPoint {
                    t: p.t,
                    position: origin.position(p.lat, p.lon, height),
                    ground: floor,
                    color: p.color,
                    breaks: p.breaks,
                }
            })
            .collect();
        Track { origin, points }
    }

    /// How many of its segments end at or before a time: all of them without one
    pub fn segments_until(&self, until: Option<f64>) -> usize {
        let count = self.points.len().saturating_sub(1);
        match until {
            None => count,
            Some(t) => self.points.partition_point(|p| p.t <= t).saturating_sub(1),
        }
    }

    /// Where the track is at a time, between its points; at a break, at the last point before it
    pub fn position_at(&self, t: f64) -> Option<Vec3> {
        let (first, last) = (self.points.first()?, self.points.last()?);
        if t < first.t || t > last.t {
            return None;
        }
        let next = self
            .points
            .partition_point(|p| p.t <= t)
            .min(self.points.len() - 1);
        let (a, b) = (self.points[next.saturating_sub(1)], self.points[next]);
        if b.breaks || b.t <= a.t || t <= a.t {
            return Some(if t >= b.t { b.position } else { a.position });
        }
        let f = ((t - a.t) / (b.t - a.t)) as f32;
        Some(math::add(
            a.position,
            math::scale(math::sub(b.position, a.position), f),
        ))
    }

    /// Where the aircraft is at a time, between the points of the track; across a break too, on
    /// its dashes, where the log lost it: then also the times of the points on both sides
    pub fn locate(&self, t: f64) -> Option<(Vec3, Option<(f64, f64)>)> {
        let (first, last) = (self.points.first()?, self.points.last()?);
        if t < first.t || t > last.t {
            return None;
        }
        let next = self
            .points
            .partition_point(|p| p.t <= t)
            .min(self.points.len() - 1);
        let (a, b) = (self.points[next.saturating_sub(1)], self.points[next]);
        if b.t <= a.t || t <= a.t || t >= b.t {
            return Some((if t >= b.t { b.position } else { a.position }, None));
        }
        let f = ((t - a.t) / (b.t - a.t)) as f32;
        let position = math::add(
            a.position,
            math::scale(math::sub(b.position, a.position), f),
        );
        Some((position, b.breaks.then_some((a.t, b.t))))
    }

    /// The part flown in the `seconds` up to `now`, fading out with age: from fully opaque at
    /// `now` to transparent `seconds` before, and cut where the track is at those times
    pub fn trail(&self, now: f64, seconds: f64) -> Track {
        let from = now - seconds;
        let fade = |mut p: TrackPoint| {
            let age = ((now - p.t) / seconds).clamp(0.0, 1.0);
            p.color[3] = (f64::from(p.color[3]) * (1.0 - age)).round() as u8;
            p
        };
        // On the segment that ends at index `next`, at a time; none across a break
        let between = |next: usize, t: f64| {
            let (a, b) = (
                *self.points.get(next.checked_sub(1)?)?,
                *self.points.get(next)?,
            );
            if b.breaks || b.t <= a.t {
                return None;
            }
            let f = ((t - a.t) / (b.t - a.t)).clamp(0.0, 1.0) as f32;
            let mix =
                |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * f).round() as u8;
            Some(TrackPoint {
                t,
                position: math::add(
                    a.position,
                    math::scale(math::sub(b.position, a.position), f),
                ),
                ground: a.ground + (b.ground - a.ground) * f,
                color: [
                    mix(a.color[0], b.color[0]),
                    mix(a.color[1], b.color[1]),
                    mix(a.color[2], b.color[2]),
                    mix(a.color[3], b.color[3]),
                ],
                breaks: false,
            })
        };
        let start = self.points.partition_point(|p| p.t <= from);
        let end = self.points.partition_point(|p| p.t <= now);
        let mut points = Vec::new();
        points.extend(between(start, from));
        points.extend(self.points[start..end.max(start)].iter().copied());
        points.extend(between(end, now));
        if let Some(first) = points.first_mut() {
            first.breaks = false;
        }
        Track {
            origin: self.origin,
            points: points.into_iter().map(fade).collect(),
        }
    }

    /// The vertices of its segments, each a quad widened on the screen by the shader
    pub fn line_vertices(&self) -> Vec<LineVertex> {
        let mut vertices = Vec::with_capacity(self.points.len() * 4);
        for pair in self.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            // Each end in its point's color, blended along the segment. Across a break, dashes
            // in the color of the side it leaves: the aircraft went from one end to the other,
            // by a way the log doesn't tell.
            let (from, to, dashed) = if b.breaks {
                (a.color, a.color, 1.0)
            } else {
                (a.color, b.color, 0.0)
            };
            for (corner, color) in [
                ([0.0, -1.0], from),
                ([0.0, 1.0], from),
                ([1.0, -1.0], to),
                ([1.0, 1.0], to),
            ] {
                vertices.push(LineVertex {
                    a: a.position,
                    b: b.position,
                    corner,
                    color,
                    dashed,
                });
            }
        }
        vertices
    }

    /// The curtain under each segment, down to the ground: opaque at the top, fading down
    pub fn curtain_vertices(&self, alpha: f32) -> Vec<SolidVertex> {
        let mut vertices = Vec::with_capacity(self.points.len() * 4);
        for pair in self.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            // Across a break, under the dashes: in their color, lighter, as what it shows is
            // guessed
            // Each end as opaque as its point's color allows
            let opacity =
                |color: [u8; 4], share: f32| (alpha * share * f32::from(color[3])).round() as u8;
            let (a_top, b_color, b_top) = if b.breaks {
                (
                    opacity(a.color, 0.5),
                    a.color,
                    opacity(b.color, 0.5).min(opacity(a.color, 0.5)),
                )
            } else {
                (opacity(a.color, 1.0), b.color, opacity(b.color, 1.0))
            };
            let under = |p: TrackPoint| [p.position[0], p.position[1], p.ground.min(p.position[2])];
            let tint = |p: TrackPoint, opacity: u8| [p.color[0], p.color[1], p.color[2], opacity];
            let b_tint = |opacity: u8| [b_color[0], b_color[1], b_color[2], opacity];
            for (position, color) in [
                (a.position, tint(a, a_top)),
                (b.position, b_tint(b_top)),
                (under(b), b_tint(b_top / 6)),
                (under(a), tint(a, a_top / 6)),
            ] {
                vertices.push(SolidVertex {
                    position,
                    normal: [0.0; 3],
                    color,
                });
            }
        }
        vertices
    }
}

/// A vertex of a line widened on the screen: its segment, which end and which side it is
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct LineVertex {
    pub a: [f32; 3],
    pub b: [f32; 3],
    /// 0 at `a` and 1 at `b`; -1 on the right and 1 on the left
    pub corner: [f32; 2],
    pub color: [u8; 4],
    /// 1 for a dashed segment
    pub dashed: f32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::land::tests::local;

    /// Land at 1000 meters, rising to the east, under a takeoff at 1000 meters
    fn track(path: &[PathPoint]) -> Track {
        Track::new(local(), 1000.0, path, &|_, lon| 1000.0 + (lon - 6.0) as f32 * 1000.0)
    }
    use crate::mesh::quad_indices;

    #[test]
    fn the_track_has_one_segment_per_pair_of_points() {
        let point = |t: f64, lon: f64, breaks: bool| PathPoint {
            t,
            lat: 45.005,
            lon,
            height: 20.0,
            color: [255, 0, 0, 255],
            breaks,
        };
        let track = track(
            &[
                point(0.0, 6.001, true),
                point(1.0, 6.002, false),
                point(2.0, 6.003, true),
                PathPoint {
                    lat: f64::NAN,
                    ..point(3.0, 6.0, false)
                },
            ],
        );
        assert_eq!(track.points.len(), 3);
        assert_eq!(track.segments_until(None), 2);
        assert_eq!(track.segments_until(Some(1.5)), 1);
        assert_eq!(track.segments_until(Some(-1.0)), 0);
        let lines = track.line_vertices();
        assert_eq!(lines.len(), 8);
        // The second segment crosses a break: dashed, in the color it leaves
        assert_eq!((lines[0].dashed, lines[4].dashed), (0.0, 1.0));
        assert_eq!(lines[7].color, track.points[1].color);
        let curtain = track.curtain_vertices(0.4);
        assert_eq!(curtain.len(), 8);
        // Under the dashes, lighter, in the color they leave
        assert_eq!(curtain[4].color[3], curtain[0].color[3] / 2);
        assert_eq!(curtain[5].color, curtain[4].color);
        // Above the sea: the takeoff's height and the log's above it
        assert_eq!(curtain[0].position[2], 1020.0);
        assert_eq!(curtain[3].position[2], track.points[0].ground);
        assert_eq!(quad_indices(2).len(), 12);
        // Between two points, halfway; at a break, before it
        let [a, b] = [track.points[0].position, track.points[1].position];
        let half = track.position_at(0.5).unwrap();
        assert!((half[0] - (a[0] + b[0]) / 2.0).abs() < 1e-3);
        assert_eq!(track.position_at(1.5), Some(b));
        assert_eq!(track.position_at(5.0), None);
        // Where the log lost it: on the dashes, between the points around the break
        let (lost, around) = track.locate(1.5).unwrap();
        let c = track.points[2].position;
        assert!((lost[0] - (b[0] + c[0]) / 2.0).abs() < 1e-3);
        assert_eq!(around, Some((1.0, 2.0)));
        assert_eq!(track.locate(0.5).unwrap().1, None);
        assert_eq!(track.locate(1.0), Some((b, None)));
    }

    #[test]
    fn a_trail_fades_out_behind_now() {
        let point = |t: f64, lon: f64, breaks: bool| PathPoint {
            t,
            lat: 45.005,
            lon,
            height: 20.0,
            color: [255, 0, 0, 255],
            breaks,
        };
        let path: Vec<_> = (0..10)
            .map(|i| point(f64::from(i), 6.001 + f64::from(i) * 0.0001, i == 7))
            .collect();
        let track = track(&path);
        let trail = track.trail(5.5, 3.0);
        // Cut at 2.5 and 5.5, with the points between
        let times: Vec<f64> = trail.points.iter().map(|p| p.t).collect();
        assert_eq!(times, [2.5, 3.0, 4.0, 5.0, 5.5]);
        assert_eq!(trail.points[0].color[3], 0);
        assert_eq!(trail.points[4].color[3], 255);
        assert_eq!(trail.points[4].position, track.position_at(5.5).unwrap());
        assert!(trail
            .points
            .windows(2)
            .all(|w| w[0].color[3] < w[1].color[3]));
        // Not cut across a break: the trail ends at the last point before it
        let trail = track.trail(6.5, 3.0);
        assert_eq!(trail.points.last().unwrap().t, 6.0);
        // Before the flight, nothing
        assert!(track.trail(-1.0, 3.0).points.is_empty());
        let curtain = trail.curtain_vertices(0.4);
        assert_eq!(curtain[0].color[3], 0);
    }
}
