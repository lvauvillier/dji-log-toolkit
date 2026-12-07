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
    /// The point it looks at, in full precision: far from the takeoff, the view would shake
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
        let near = (self.distance * 0.01).max(0.1);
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

    /// Tilts up until it is `clearance` meters above the ground under it, or as high as it goes
    pub fn keep_above(&mut self, ground: impl Fn(Vec3) -> f32, clearance: f32) {
        for _ in 0..80 {
            let eye = self.eye().map(|v| v as f32);
            if eye[2] >= ground(eye) + clearance || self.pitch >= PITCH.1 {
                return;
            }
            self.pitch = (self.pitch + 0.02).min(PITCH.1);
        }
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn far_from_the_takeoff_the_view_is_as_sharp_as_near_it() {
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
    fn the_camera_rises_over_a_hill_behind_it() {
        let mut camera = OrbitCamera::fit([0.0; 3], 100.0);
        camera.pitch = 0.1;
        camera.distance = 100.0;
        // A hill 30 meters high everywhere but at the target
        camera.keep_above(|_| 30.0, 5.0);
        assert!(camera.eye()[2] >= 35.0, "{:?}", camera.eye());
        let pitch = camera.pitch;
        camera.keep_above(|_| 0.0, 5.0);
        assert_eq!(camera.pitch, pitch);
    }
}
