//! The camera: it orbits a point of the scene, the user turns it, tilts it, pans and zooms.

use crate::math::{self, DVec3, Mat4, Vec3};

/// Vertical field of view, in radians
pub const FOV_Y: f32 = 0.8;
/// The tilt looking straight down, as a 2D map shows the ground: just short of it, where the
/// view would have no up
pub const TOP: f32 = std::f32::consts::FRAC_PI_2 - 1e-3;
/// The lowest and highest tilts above the horizon, in radians: up to the top
const PITCH: (f32, f32) = (0.08, TOP);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbitCamera {
    /// The point it looks at, in full precision: far from where its frame is, the view would
    /// shake
    pub target: DVec3,
    /// Radians clockwise from the north: the direction the camera looks to
    pub yaw: f32,
    /// Radians above the horizon
    pub pitch: f32,
    /// Meters from the target
    pub distance: f32,
}

impl OrbitCamera {
    /// Looking at a point from the south, tilted, from far enough to see `radius` meters around it
    pub fn fit(target: DVec3, radius: f32) -> Self {
        let distance = radius.max(10.0) / (FOV_Y / 2.0).tan() * 1.1;
        OrbitCamera {
            target,
            yaw: 0.0,
            pitch: 0.6,
            distance,
        }
    }

    /// Looking straight down at a point, north up, from `distance` meters
    pub fn top(target: DVec3, distance: f32) -> Self {
        OrbitCamera {
            target,
            yaw: 0.0,
            pitch: TOP,
            distance,
        }
    }

    /// Meters per point at the target, on a view `height` points high: the scale of a map
    pub fn meters_per_point(&self, height: f32) -> f32 {
        2.0 * self.distance * (FOV_Y / 2.0).tan() / height.max(1.0)
    }

    /// The distance at which the target is seen at `meters_per_point` on a view `height` points
    /// high
    pub fn distance_for(meters_per_point: f32, height: f32) -> f32 {
        meters_per_point * height.max(1.0) / (2.0 * (FOV_Y / 2.0).tan())
    }

    /// The camera a share of the way to another: its target in a line, its distance by the same
    /// factor at each step, its turn the short way round
    pub fn between(&self, other: &OrbitCamera, share: f32) -> OrbitCamera {
        let share = share.clamp(0.0, 1.0);
        let lerp = |a: f32, b: f32| a + (b - a) * share;
        let wide = f64::from(share);
        OrbitCamera {
            target: [0, 1, 2].map(|k| self.target[k] + (other.target[k] - self.target[k]) * wide),
            yaw: turn_toward(self.yaw, other.yaw, share),
            pitch: lerp(self.pitch, other.pitch),
            distance: (lerp(self.distance.max(1e-3).ln(), other.distance.max(1e-3).ln())).exp(),
        }
    }

    /// From the target to the eye
    fn back(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        // Against the direction it looks to
        math::scale([-sy * cp, -cy * cp, sp], self.distance)
    }

    /// From a point, looking to `yaw` and down by `pitch` (up where negative), as a camera on
    /// the aircraft: its target `distance` meters ahead, as far as the view goes from it
    pub fn looking_from(eye: DVec3, yaw: f32, pitch: f32, distance: f32) -> Self {
        let mut camera = OrbitCamera {
            target: eye,
            yaw,
            pitch,
            distance,
        };
        let back = camera.back();
        camera.target = [0, 1, 2].map(|k| eye[k] - f64::from(back[k]));
        camera
    }

    /// Where it is
    pub fn eye(&self) -> DVec3 {
        let back = self.back();
        [0, 1, 2].map(|k| self.target[k] + f64::from(back[k]))
    }

    /// A point of the scene from the eye, as the view projection takes it
    pub fn from_eye(&self, point: Vec3) -> Vec3 {
        math::between(self.eye(), math::wide(point))
    }

    /// From the scene to the clip space, for an image `aspect` times wider than high, with the
    /// eye at the origin: the GPU then sees points from the eye, near the camera small and
    /// precise, as globes draw relative to the eye
    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        let view = Mat4::look_at([0.0; 3], math::scale(self.back(), -1.0), [0.0, 0.0, 1.0]);
        let near = self.near();
        let far = self.distance * 20.0 + 50_000.0;
        Mat4::perspective(FOV_Y, aspect.max(0.01), near, far).mul(&view)
    }

    /// Turns around the target and tilts, by points dragged on a view `height` points high
    pub fn orbit(&mut self, dx: f32, dy: f32, height: f32) {
        let per_point = std::f32::consts::PI / height.max(1.0);
        self.yaw = (self.yaw - dx * per_point).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch + dy * per_point).clamp(PITCH.0, PITCH.1);
    }

    /// Moves the target along the ground, by points dragged on a view `height` points high: the
    /// ground follows the pointer
    pub fn pan(&mut self, dx: f32, dy: f32, height: f32) {
        let meters_per_point = 2.0 * self.distance * (FOV_Y / 2.0).tan() / height.max(1.0);
        let (sy, cy) = self.yaw.sin_cos();
        let right = [cy, -sy, 0.0];
        let forward = [sy, cy, 0.0];
        // Tilted, the ground seen up the screen is further
        let forward_scale = 1.0 / self.pitch.sin().max(0.2);
        let moved = math::add(
            math::scale(right, -dx * meters_per_point),
            math::scale(forward, dy * meters_per_point * forward_scale),
        );
        self.target = [0, 1, 2].map(|k| self.target[k] + f64::from(moved[k]));
    }

    /// Keeps the eye `clearance` meters above the land around it: where it would go under, it
    /// stops on the land, tilted as little more as keeps it over, at its distance from its
    /// target, so that tilting down further does nothing, as MapLibre's camera stops on the
    /// terrain. The land is taken a little around the eye, so that a slope beside it doesn't
    /// come into the view.
    pub fn keep_above(&mut self, ground: impl Fn(Vec3) -> f32, clearance: f32) {
        let around = (self.near() * 4.0).max(2.0);
        let clear = |camera: &OrbitCamera| {
            let eye = camera.eye().map(|v| v as f32);
            [
                (0.0, 0.0),
                (around, 0.0),
                (-around, 0.0),
                (0.0, around),
                (0.0, -around),
            ]
            .into_iter()
            .all(|(dx, dy)| eye[2] >= ground([eye[0] + dx, eye[1] + dy, eye[2]]) + clearance)
        };
        if clear(self) {
            return;
        }
        let mut tilted = *self;
        tilted.pitch = PITCH.1;
        if !clear(&tilted) {
            self.pitch = PITCH.1;
            return;
        }
        // The least tilt over the land, between where it is and the top
        let (mut under, mut over) = (self.pitch, PITCH.1);
        for _ in 0..24 {
            tilted.pitch = (under + over) / 2.0;
            if clear(&tilted) {
                over = tilted.pitch;
            } else {
                under = tilted.pitch;
            }
        }
        self.pitch = over;
    }

    /// Nearer by a factor below 1, further above, the point `anchor` of the scene staying where
    /// it is on the view, as web maps zoom toward the pointer: the eye and the target both
    /// move toward it
    pub fn zoom_at(&mut self, factor: f32, limits: (f32, f32), anchor: DVec3) {
        let before = self.distance;
        self.zoom(factor, limits);
        let share = f64::from(self.distance / before);
        self.target = [0, 1, 2].map(|k| anchor[k] + (self.target[k] - anchor[k]) * share);
    }

    /// The direction from the eye through a point of a view of that size, from its top-left
    /// corner
    pub fn ray(&self, at: [f32; 2], size: [f32; 2]) -> Vec3 {
        let forward = math::normalize(math::scale(self.back(), -1.0));
        let right = math::normalize(math::cross(forward, [0.0, 0.0, 1.0]));
        let up = math::cross(right, forward);
        let half = (FOV_Y / 2.0).tan();
        let x = (2.0 * at[0] / size[0].max(1.0) - 1.0) * half * size[0] / size[1].max(1.0);
        let y = (1.0 - 2.0 * at[1] / size[1].max(1.0)) * half;
        math::normalize(math::add(
            forward,
            math::add(math::scale(right, x), math::scale(up, y)),
        ))
    }

    /// Where a ray from the eye meets the land `ground` gives, within the view's far end; none
    /// toward the sky
    pub fn hit(&self, ray: Vec3, ground: impl Fn(Vec3) -> f32) -> Option<DVec3> {
        let eye = self.eye();
        let point = |t: f32| [0, 1, 2].map(|k| eye[k] + f64::from(ray[k] * t));
        let above = |t: f32| {
            let p = point(t);
            p[2] as f32 - ground([p[0] as f32, p[1] as f32, p[2] as f32])
        };
        let far = self.distance * 20.0 + 50_000.0;
        let (mut before, mut t) = (0.0, 0.0);
        for _ in 0..512 {
            let gap = above(t);
            if gap <= 0.0 {
                // Between the last step over the land and this one under it
                let (mut lo, mut hi) = (before, t);
                for _ in 0..24 {
                    let mid = (lo + hi) / 2.0;
                    if above(mid) > 0.0 {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                return Some(point(hi));
            }
            if t >= far {
                return None;
            }
            before = t;
            // Half the way down to the land, never more than a quarter of the distance to the
            // target: over no land, as under the eye where it isn't there, the gap is endless
            let step = (gap * 0.5).min(self.distance * 0.25);
            t = (t + step.max(self.distance * 0.002).max(0.25)).min(far);
        }
        None
    }

    /// The nearest plane of the view, in meters from the eye
    fn near(&self) -> f32 {
        (self.distance * 0.01).max(0.1)
    }

    /// Nearer for a factor below 1, further above
    pub fn zoom(&mut self, factor: f32, limits: (f32, f32)) {
        self.distance = (self.distance * factor).clamp(limits.0, limits.1);
    }

    /// Where a point of the scene is on a view of that size, from its top-left corner; `None`
    /// behind the camera
    pub fn project(&self, point: Vec3, size: [f32; 2]) -> Option<[f32; 2]> {
        let clip = self
            .view_projection(size[0] / size[1].max(1.0))
            .transform(self.from_eye(point));
        if clip[3] <= 1e-6 {
            return None;
        }
        let (x, y) = (clip[0] / clip[3], clip[1] / clip[3]);
        Some([(x + 1.0) / 2.0 * size[0], (1.0 - y) / 2.0 * size[1]])
    }
}

/// An angle in radians a share of the way to another, the short way round
pub fn turn_toward(from: f32, to: f32, share: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let delta = (to - from + PI).rem_euclid(TAU) - PI;
    (from + delta * share.clamp(0.0, 1.0)).rem_euclid(TAU)
}

/// How much the camera rises on a long flight: the curve of the flight between zooming out and
/// moving, as web maps take it
const CURVE: f64 = 1.42;
/// The span the view shows across, for a meter of distance: its height (twice the tangent of
/// half `FOV_Y`), and its width about half as much again
const SPAN: f64 = 2.0 * 0.422_793_2 * 1.5;

/// A flight from a camera to another far from it: up as it leaves, across, then down to the
/// other, higher as it goes further, as van Wijk and Nuij's smooth zooming and panning. Its land
/// goes by at an even pace on the screen, where a straight flight sweeps it by in a blur.
///
/// It keeps only shares and ratios, the same in any frame: the cameras it goes between can be
/// moved to another frame on the way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlightArc {
    rho: f64,
    /// The zoom-out factor at its start
    r0: f64,
    /// Its length, in ρ-screenfuls
    length: f64,
}

impl FlightArc {
    /// The arc from a camera to another, rising no further than `farthest` meters from the
    /// land; none where the two are as good as over the same point, and only zoom
    pub fn new(from: &OrbitCamera, to: &OrbitCamera, farthest: f32) -> Option<FlightArc> {
        let u1 = (to.target[0] - from.target[0]).hypot(to.target[1] - from.target[1]);
        let w0 = f64::from(from.distance.max(1e-3)) * SPAN;
        let w1 = f64::from(to.distance.max(1e-3)) * SPAN;
        if u1 < w0.min(w1) * 1e-3 {
            return None;
        }
        let highest = f64::from(farthest).max(w0.max(w1) / SPAN) * SPAN;
        // Lowered only so as not to rise above the farthest
        let rho = CURVE.min((highest / u1 * 2.0).sqrt());
        let rho2 = rho * rho;
        let factor = |descent: bool| {
            let sign = if descent { -1.0 } else { 1.0 };
            let b = (w1 * w1 - w0 * w0 + sign * rho2 * rho2 * u1 * u1)
                / (2.0 * if descent { w1 } else { w0 } * rho2 * u1);
            ((b * b + 1.0).sqrt() - b).ln()
        };
        let r0 = factor(false);
        let length = (factor(true) - r0) / rho;
        (length.is_finite() && length > 0.0).then_some(FlightArc { rho, r0, length })
    }

    /// Its length, in ρ-screenfuls: as long to fly at an even pace
    pub fn length(&self) -> f64 {
        self.length
    }

    /// The camera `share` of the way: its distance and its way across from the arc, its turn
    /// and tilt as the share
    pub fn at(&self, from: &OrbitCamera, to: &OrbitCamera, share: f32) -> OrbitCamera {
        if share >= 1.0 {
            return *to;
        }
        let share = share.max(0.0);
        let s = f64::from(share) * self.length;
        let (r0, rho) = (self.r0, self.rho);
        // The span seen, for that at the start
        let widened = r0.cosh() / (r0 + rho * s).cosh();
        let u1 = (to.target[0] - from.target[0]).hypot(to.target[1] - from.target[1]);
        let w0 = f64::from(from.distance.max(1e-3)) * SPAN;
        let across = (w0 * (r0.cosh() * (r0 + rho * s).tanh() - r0.sinh()) / (rho * rho) / u1)
            .clamp(0.0, 1.0);
        let mut camera = from.between(to, share);
        camera.target =
            [0, 1, 2].map(|k| from.target[k] + (to.target[k] - from.target[k]) * across);
        camera.distance = (f64::from(from.distance) * widened) as f32;
        camera
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each step's way across the land, in the span the view shows, along a flight
    fn paces(camera: impl Fn(f32) -> OrbitCamera) -> Vec<f64> {
        let steps = 400;
        (0..steps)
            .map(|i| {
                let (a, b) = (
                    camera(i as f32 / steps as f32),
                    camera((i + 1) as f32 / steps as f32),
                );
                let way = (b.target[0] - a.target[0]).hypot(b.target[1] - a.target[1]);
                way / f64::from(a.distance.min(b.distance))
            })
            .collect()
    }

    #[test]
    fn a_long_flight_rises_and_its_land_goes_by_at_an_even_pace() {
        // 1,000 km between two views 2 km from the land: the straight flight sweeps the land
        // by many times faster in its first steps than the arc ever does
        let from = OrbitCamera::top([0.0; 3], 2_000.0);
        let to = OrbitCamera::top([1_000_000.0, 0.0, 300.0], 3_000.0);
        let arc = FlightArc::new(&from, &to, 2.0e7).unwrap();
        let start = arc.at(&from, &to, 0.0);
        assert!((start.distance - from.distance).abs() < 1.0 && start.target == from.target);
        let end = arc.at(&from, &to, 0.9999);
        assert!(
            (end.distance / to.distance - 1.0).abs() < 0.01,
            "{}",
            end.distance
        );
        assert!(
            (end.target[0] - to.target[0]).abs() < 100.0,
            "{:?}",
            end.target
        );
        assert_eq!(arc.at(&from, &to, 1.0), to);

        // The land goes by no faster than a screen for ρ of the arc's length: fastest at its
        // top, where it no longer zooms
        let most = paces(|share| arc.at(&from, &to, share))
            .into_iter()
            .fold(0.0, f64::max);
        let even = arc.length() / 400.0 / arc.rho * SPAN;
        assert!(most < even * 1.02 && most > even * 0.9, "{most} for {even}");
        let straight = paces(|share| from.between(&to, share));
        let fastest = straight.iter().copied().fold(0.0, f64::max);
        assert!(fastest > most * 20.0, "{fastest} for {most}");

        let highest = |arc: &FlightArc, to: &OrbitCamera| {
            (0..=100)
                .map(|i| arc.at(&from, to, i as f32 / 100.0).distance)
                .fold(0.0, f32::max)
        };
        let high = highest(&arc, &to);
        assert!(high > 100_000.0, "{high}");
        // Higher the further it goes
        let near = OrbitCamera::top([20_000.0, 0.0, 300.0], 3_000.0);
        let low = highest(&FlightArc::new(&from, &near, 2.0e7).unwrap(), &near);
        assert!(low < high / 10.0 && low > to.distance, "{low} for {high}");
        // And no further than the farthest
        let held = FlightArc::new(&from, &to, 50_000.0).unwrap();
        assert!(
            highest(&held, &to) <= 50_000.0 * 1.01,
            "{}",
            highest(&held, &to)
        );
    }

    #[test]
    fn a_flight_over_the_same_place_is_no_arc() {
        let from = OrbitCamera::top([0.0; 3], 2_000.0);
        assert!(FlightArc::new(&from, &OrbitCamera::top([0.0, 0.0, 50.0], 500.0), 2.0e7).is_none());
    }

    #[test]
    fn the_target_is_in_the_middle_of_the_view() {
        let camera = OrbitCamera::fit([100.0, 50.0, 10.0], 500.0);
        let [x, y] = camera.project([100.0, 50.0, 10.0], [800.0, 600.0]).unwrap();
        assert!((x - 400.0).abs() < 1e-2 && (y - 300.0).abs() < 1e-2);
        // Looking north, the east is on the right and the north further up
        let [x, _] = camera.project([200.0, 50.0, 10.0], [800.0, 600.0]).unwrap();
        assert!(x > 400.0);
        let [_, y] = camera
            .project([100.0, 150.0, 10.0], [800.0, 600.0])
            .unwrap();
        assert!(y < 300.0);
        // Behind the camera
        let behind = camera.eye().map(|v| v as f32);
        let behind = [behind[0], behind[1] - 100.0, behind[2]];
        assert!(camera.project(behind, [800.0, 600.0]).is_none());
    }

    #[test]
    fn the_camera_turns_tilts_and_zooms_within_limits() {
        let mut camera = OrbitCamera::fit([0.0; 3], 100.0);
        camera.orbit(0.0, 10_000.0, 500.0);
        assert_eq!(camera.pitch, PITCH.1);
        camera.orbit(250.0, 0.0, 500.0);
        assert!((camera.yaw - (std::f32::consts::TAU - std::f32::consts::FRAC_PI_2)).abs() < 1e-4);
        camera.zoom(0.0, (5.0, 1000.0));
        assert_eq!(camera.distance, 5.0);
        let before = camera.target;
        camera.pan(10.0, 0.0, 500.0);
        assert_ne!(camera.target, before);
        assert_eq!(camera.target[2], before[2]);
    }

    #[test]
    fn a_turn_goes_the_short_way_round() {
        let (a, b) = (350f32.to_radians(), 10f32.to_radians());
        let half = turn_toward(a, b, 0.5);
        assert!(half.to_degrees().abs() < 1e-3 || (half.to_degrees() - 360.0).abs() < 1e-3);
        assert!((turn_toward(b, a, 1.0) - a).abs() < 1e-5);
    }

    #[test]
    fn a_camera_goes_to_another_and_sees_as_a_map_from_the_top() {
        let top = OrbitCamera::top([0.0, 0.0, 10.0], 1000.0);
        // From the top, north up: the north further up the screen, the east on the right
        let [x, y] = top.project([0.0, 100.0, 10.0], [800.0, 600.0]).unwrap();
        assert!((x - 400.0).abs() < 0.5 && y < 300.0);
        let [x, _] = top.project([100.0, 0.0, 10.0], [800.0, 600.0]).unwrap();
        assert!(x > 400.0);
        // At the scale of a map: 100 meters east are that many points from the middle
        let mpp = top.meters_per_point(600.0);
        assert!((x - 400.0 - 100.0 / mpp).abs() < 0.5, "{x} {mpp}");
        assert!((OrbitCamera::distance_for(mpp, 600.0) - 1000.0).abs() < 1e-2);
        // Halfway: the target in the middle, the distance by the same factor
        let tilted = OrbitCamera {
            target: [100.0, 0.0, 10.0],
            yaw: 6.0,
            pitch: 0.6,
            distance: 10.0,
        };
        let half = top.between(&tilted, 0.5);
        assert_eq!(half.target, [50.0, 0.0, 10.0]);
        assert!((half.distance - 100.0).abs() < 1e-2);
        assert!(half.yaw > 6.0, "the short way round: {}", half.yaw);
        assert_eq!(top.between(&tilted, 1.0), tilted);
    }

    #[test]
    fn far_from_its_frame_the_view_is_as_sharp_as_near_it() {
        let size = [800.0, 600.0];
        // Up close, a quarter of a meter east of the target and a little turned
        let seen = |target: DVec3| {
            let mut camera = OrbitCamera::top(target, 20.0);
            camera.yaw = 0.3;
            camera.pitch = 1.0;
            let point = [target[0] as f32 + 0.25, target[1] as f32, target[2] as f32];
            camera.project(point, size).unwrap()
        };
        let near = seen([0.0, 0.0, 10.0]);
        let far = seen([512_000.0, -384_000.0, 10.0]);
        let off = (far[0] - near[0]).hypot(far[1] - near[1]);
        assert!(off < 0.05, "{off} pixels off");
    }

    #[test]
    fn a_camera_on_the_aircraft_is_where_it_is_and_looks_where_its_camera_does() {
        let at = [1200.0, -300.0, 85.0];
        // Looking east, 30 degrees down
        let camera = OrbitCamera::looking_from(
            at,
            std::f32::consts::FRAC_PI_2,
            std::f32::consts::FRAC_PI_6,
            100.0,
        );
        let eye = camera.eye();
        assert!((0..3).all(|k| (eye[k] - at[k]).abs() < 1e-3), "{eye:?}");
        let ahead = math::between(eye, camera.target);
        assert!(
            ahead[0] > 80.0 && ahead[1].abs() < 1e-3 && ahead[2] < -45.0,
            "{ahead:?}"
        );
        // What it looks at is in the middle of the view
        let point = [at[0] as f32 + 50.0, at[1] as f32, at[2] as f32 - 28.87];
        let [x, y] = camera.project(point, [1600.0, 1000.0]).unwrap();
        assert!(
            (x - 800.0).abs() < 1.0 && (y - 500.0).abs() < 1.0,
            "{x} {y}"
        );
        // Looking up, the sky
        let up = OrbitCamera::looking_from(at, 0.0, -0.3, 100.0);
        assert!(up.target[2] > at[2]);
    }

    #[test]
    fn the_camera_stops_on_a_hill_behind_it_tilting_down() {
        let mut camera = OrbitCamera::fit([0.0; 3], 100.0);
        camera.pitch = 0.1;
        camera.distance = 100.0;
        // A hill 30 meters high everywhere but at the target
        camera.keep_above(|_| 30.0, 5.0);
        let eye = camera.eye();
        assert!((eye[2] - 35.0).abs() < 0.01, "{eye:?}");
        // At its distance, still looking at its target
        assert_eq!((camera.distance, camera.target), (100.0, [0.0; 3]));
        // Tilting down further: it stays where it stopped
        let stopped = camera;
        camera.orbit(0.0, -50.0, 1000.0);
        camera.keep_above(|_| 30.0, 5.0);
        assert!((camera.pitch - stopped.pitch).abs() < 1e-4);
        camera.keep_above(|_| 0.0, 5.0);
        assert!((camera.pitch - stopped.pitch).abs() < 1e-4);
    }

    #[test]
    fn the_point_under_the_pointer_stays_under_it_as_the_view_zooms() {
        let mut camera = OrbitCamera::fit([1000.0, -500.0, 20.0], 300.0);
        camera.pitch = 0.6;
        camera.yaw = 0.7;
        let size = [1600.0, 1000.0];
        let pointer = [1300.0, 750.0];
        let ground = |p: Vec3| 20.0 + 0.05 * p[0];
        let anchor = camera.hit(camera.ray(pointer, size), ground).unwrap();
        let a = anchor.map(|v| v as f32);
        assert!((a[2] - ground(a)).abs() < 0.05, "{a:?}");
        // The ray goes through the pointer
        let seen = camera.project(a, size).unwrap();
        assert!(
            (seen[0] - pointer[0]).hypot(seen[1] - pointer[1]) < 0.5,
            "{seen:?}"
        );
        for factor in [0.5, 1.7] {
            let mut zoomed = camera;
            zoomed.zoom_at(factor, (1.0, 1e6), anchor);
            assert!((zoomed.distance - camera.distance * factor).abs() < 1e-2);
            let seen = zoomed.project(a, size).unwrap();
            assert!(
                (seen[0] - pointer[0]).hypot(seen[1] - pointer[1]) < 0.5,
                "{seen:?}"
            );
        }
        // Toward the sky, nothing
        let mut level = camera;
        level.pitch = 0.08;
        let up = level.ray([800.0, 0.0], size);
        assert!(up[2] > 0.0);
        assert!(level.hit(up, |_| 0.0).is_none());
    }

    #[test]
    fn the_land_is_met_past_where_it_isnt_there() {
        // The land there only around the target, as the tiles of the view come: under the eye
        // and far beyond, none yet. The way goes on to it, not past it
        let mut camera = OrbitCamera::fit([0.0, 0.0, 0.0], 5000.0);
        camera.pitch = 0.6;
        let ground = |p: Vec3| {
            if p[1].abs() < 2000.0 {
                0.0
            } else {
                f32::NEG_INFINITY
            }
        };
        let middle = camera.ray([800.0, 500.0], [1600.0, 1000.0]);
        let met = camera.hit(middle, ground).unwrap();
        assert!(met.iter().all(|v| v.abs() < 1.0), "{met:?}");
    }
}
