//! The globe: the scene on a sphere when the camera is far, as MapLibre's globe draws its tiles
//! with the vertical perspective at low zooms and turns into Mercator between zooms 11 and 12.
//!
//! The sphere is laid out in the frame of the view: east, north and up from the place it touches
//! the land, the camera's target, the center of the Earth `EARTH_RADIUS` meters under it. There a meter of the
//! sphere is a meter of Mercator at the place, as MapLibre scales its globe so that zoom levels
//! match at the center: near the place the two coincide, and the same camera looks at both.
//! Between them, a point is drawn a share of the way from where Mercator puts it to where the
//! sphere does.

use std::f64::consts::PI;

use crate::camera::OrbitCamera;
use crate::geo::{mercator_inverse, Local, EARTH_RADIUS};
use crate::math::{self, DVec3, Vec3};

/// The zooms of a map of tiles of 512 pixels between which the sphere turns into Mercator, as
/// MapLibre's globe does
pub const ZOOMS: (f64, f64) = (11.0, 12.0);

/// The zoom of a map of tiles of 512 points at the scale of a camera whose target is seen at
/// `meters_per_point` in `local`, the frame around it
pub fn zoom(local: &Local, meters_per_point: f32) -> f64 {
    (local.meters() / (512.0 * f64::from(meters_per_point).max(1e-6))).log2()
}

/// The farthest a camera looking at the land goes from it, on a view `size` points wide and
/// high: the whole globe across its shorter side, with a margin of a fifth of it, as far as
/// zooming out is of use
pub fn farthest(size: [f32; 2]) -> f32 {
    let half = (crate::camera::FOV_Y / 2.0).tan();
    let aspect = size[0] / size[1].max(1.0);
    // The tangent of half the view's angle across its shorter side, four fifths of it
    let across = half * aspect.min(1.0) * 0.8;
    // From the center of the Earth, its edge seen at that angle
    let from_center = EARTH_RADIUS * (1.0 + 1.0 / f64::from(across).powi(2)).sqrt();
    (from_center - EARTH_RADIUS) as f32
}

/// How far the view is from Mercator, at 0, to the sphere, at 1, for a camera whose target is
/// seen at `meters_per_point` in `local`
pub fn transition(local: &Local, meters_per_point: f32) -> f32 {
    let zoom = zoom(local, meters_per_point);
    ((ZOOMS.1 - zoom) / (ZOOMS.1 - ZOOMS.0)).clamp(0.0, 1.0) as f32
}

/// The share of its tilt a camera `distance` meters from its target in `local` shows on a
/// view `size` points wide and high, as on Google Maps: all of it from zoom 12, then less and
/// less, gently first, as it zooms out, none at all at its farthest, straight down at the globe.
/// The tilt itself is kept: zooming back in, the camera tilts as it did.
pub fn tilt_shown(local: &Local, distance: f32, size: [f32; 2]) -> f32 {
    let height = size[1].max(1.0);
    let per_point = |distance: f32| 2.0 * distance * (crate::camera::FOV_Y / 2.0).tan() / height;
    // The distance at zoom 12, and the farthest, on a scale of the logarithm of the distance
    let near = per_point(1.0) as f64;
    let zoom_12 = local.meters() / (512.0 * 2f64.powf(ZOOMS.1)) / near;
    let far = f64::from(farthest(size)).max(zoom_12 * 1.01);
    let share = ((f64::from(distance) / zoom_12).ln() / (far / zoom_12).ln()).clamp(0.0, 1.0);
    // Gently first, as Google Maps' keeps about half its tilt at 1700 km
    (1.0 - share * share) as f32
}

/// The globe of a view: its frame, how far it is from Mercator to the sphere, and where in the
/// frame the sphere touches the land
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Globe {
    pub local: Local,
    /// From 0, Mercator, to 1, the sphere
    pub transition: f32,
    /// The camera's target, east and north in the frame: the sphere under it, the view of it
    /// the same wherever it is in the frame. Under the frame's place instead, a camera moved
    /// since the frame was set, as a pan moves it before the frame follows, would see the
    /// sphere moved by as much, back the next frame: the globe would shake.
    pub at: [f64; 2],
}

impl Globe {
    /// Mercator alone
    pub fn flat(local: Local) -> Self {
        Globe {
            local,
            transition: 0.0,
            at: [0.0; 2],
        }
    }

    /// Where a point of the view's frame, in Mercator, is drawn: on the sphere, as far as the
    /// view has turned into it
    pub fn bend(&self, point: DVec3) -> DVec3 {
        if self.transition <= 0.0 {
            return point;
        }
        let on_sphere = self.on_sphere(point);
        let k = f64::from(self.transition);
        [0, 1, 2].map(|i| point[i] + (on_sphere[i] - point[i]) * k)
    }

    /// [`Globe::bend`] of a point in single precision
    pub fn bend_f32(&self, point: Vec3) -> Vec3 {
        self.bend(math::wide(point)).map(|v| v as f32)
    }

    /// Whether a point of the view's frame is on the camera's side of the sphere: always, in
    /// Mercator, or until the view is mostly the sphere, as MapLibre hides the far side only
    /// in the last part of its transition
    pub fn faces(&self, camera: &OrbitCamera, point: DVec3) -> bool {
        if self.transition <= 0.5 {
            return true;
        }
        let eye = camera.eye();
        let center = [self.at[0], self.at[1], -EARTH_RADIUS];
        let p = sub(self.on_sphere(point), center);
        let e = sub(eye, center);
        let (lp, le) = (length(p), length(e));
        if lp == 0.0 || le == 0.0 {
            return true;
        }
        // On the camera's side of the plane through the horizon it sees
        let cos = (p[0] * e[0] + p[1] * e[1] + p[2] * e[2]) / (lp * le);
        cos >= EARTH_RADIUS / le - 1e-6
    }

    /// Where a point of the view's frame is on a view of that size, from its top-left corner,
    /// as drawn; none behind the camera or on the far side of the sphere
    pub fn project(&self, camera: &OrbitCamera, point: Vec3, size: [f32; 2]) -> Option<[f32; 2]> {
        let wide = math::wide(point);
        if !self.faces(camera, wide) {
            return None;
        }
        camera.project(self.bend_f32(point), size)
    }

    /// Where a point of the view's frame, in Mercator, is on the sphere, in the same frame
    fn on_sphere(&self, point: DVec3) -> DVec3 {
        let [x, y] = self.local.to_world(point[0], point[1]);
        let (lat, _) = mercator_inverse(x, y);
        let [x0, y0] = self.touches();
        let (lat0, _) = mercator_inverse(x0, y0);
        let (sin_lat, cos_lat) = lat.to_radians().sin_cos();
        let (sin0, cos0) = lat0.to_radians().sin_cos();
        let (sin_dl, cos_dl) = ((x - x0) * 2.0 * PI).sin_cos();
        let east = cos_lat * sin_dl;
        let north = cos0 * sin_lat - sin0 * cos_lat * cos_dl;
        let up = cos0 * cos_lat * cos_dl + sin0 * sin_lat;
        let r = EARTH_RADIUS + point[2];
        [
            self.at[0] + east * r,
            self.at[1] + north * r,
            up * r - EARTH_RADIUS,
        ]
    }

    /// Where the sphere touches the land, on the world's square
    fn touches(&self) -> [f64; 2] {
        self.local.to_world(self.at[0], self.at[1])
    }

    /// The eye of a camera in the frame the shaders bend in: from where the sphere touches
    /// the land
    pub(crate) fn eye_from_touch(&self, eye: DVec3) -> DVec3 {
        [eye[0] - self.at[0], eye[1] - self.at[1], eye[2]]
    }

    /// The uniforms the shaders bend with: how far the view is on the sphere, the sine and
    /// cosine of the latitude where it touches the land, and that place east on the world's
    /// square
    pub(crate) fn uniform(&self) -> [f32; 4] {
        let [x, y] = self.touches();
        let (lat, _) = mercator_inverse(x, y);
        let (sin, cos) = lat.to_radians().sin_cos();
        [self.transition, sin as f32, cos as f32, x as f32]
    }
}

fn sub(a: DVec3, b: DVec3) -> DVec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn length(v: DVec3) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_view_turns_into_the_sphere_as_maplibre_between_zooms_11_and_12() {
        let local = Local::new(45.0, 6.0);
        // At zoom z, a point is `meters` / (512 * 2^z) meters
        let at = |zoom: f64| (local.meters() / (512.0 * 2f64.powf(zoom))) as f32;
        assert_eq!(transition(&local, at(14.0)), 0.0);
        assert_eq!(transition(&local, at(12.0)), 0.0);
        assert!((transition(&local, at(11.5)) - 0.5).abs() < 1e-3);
        assert_eq!(transition(&local, at(11.0)), 1.0);
        assert_eq!(transition(&local, at(2.0)), 1.0);
    }

    #[test]
    fn zooming_out_the_camera_shows_less_and_less_of_its_tilt() {
        let local = Local::new(45.0, 6.0);
        let size = [1200.0, 700.0];
        let shown = |distance: f32| tilt_shown(&local, distance, size);
        assert_eq!(shown(1_000.0), 1.0);
        assert_eq!(shown(farthest(size)), 0.0);
        let (a, b) = (shown(100_000.0), shown(1_000_000.0));
        assert!(0.0 < b && b < a && a < 1.0, "{a} {b}");
    }

    #[test]
    fn zoomed_out_the_most_the_globe_fills_the_shorter_side_of_the_view() {
        let globe = Globe {
            local: Local::new(0.0, 0.0),
            transition: 1.0,
            at: [0.0; 2],
        };
        for size in [[1600.0, 900.0], [600.0, 900.0]] {
            let camera = OrbitCamera::top([0.0; 3], farthest(size));
            // The edge of the Earth, seen from the camera: in the view, near its side
            let distance = f64::from(farthest(size));
            let edge = (EARTH_RADIUS / (EARTH_RADIUS + distance)).acos().to_degrees();
            let [east, north] = globe.local.to_local(0.0, edge - 0.1);
            let [x, _] = globe.project(&camera, [east as f32, north as f32, 0.0], size).unwrap();
            let shorter = size[0].min(size[1]);
            let from_middle = (x - size[0] / 2.0) / (shorter / 2.0);
            assert!((0.75..0.85).contains(&from_middle), "{size:?} {from_middle}");
        }
    }

    #[test]
    fn the_sphere_under_a_target_away_from_the_frame_is_seen_as_from_a_frame_there() {
        // A pan moves the target 300 km north east before the frame follows it
        let local = Local::new(45.0, 6.0);
        let at = [200_000.0, 220_000.0];
        let moved = Globe {
            local,
            transition: 1.0,
            at,
        };
        let there = Local::at_world(local.to_world(at[0], at[1]));
        let followed = Globe {
            local: there,
            transition: 1.0,
            at: [0.0; 2],
        };
        // A place 2000 km away, in both frames: on the sphere, the same from the target
        let place = local.to_local(30.0, 20.0);
        let [east, north] = there.from_world(local.to_world(place[0], place[1]));
        let a = moved.bend([place[0], place[1], 500.0]);
        let b = followed.bend([east, north, 500.0]);
        let a = [a[0] - at[0], a[1] - at[1], a[2]];
        assert!(math::length(math::between(a, b)) < 1.0, "{a:?} {b:?}");
    }

    #[test]
    fn near_its_place_the_sphere_is_mercator() {
        let globe = Globe {
            local: Local::new(45.0, 6.0),
            transition: 1.0,
            at: [0.0; 2],
        };
        // At the place, and a kilometer away: within a few centimeters, then a few meters
        let at = globe.bend([0.0, 0.0, 300.0]);
        assert!(math::length(math::between(at, [0.0, 0.0, 300.0])) < 1e-6);
        let near = globe.bend([1000.0, -500.0, 0.0]);
        assert!((near[0] - 1000.0).abs() < 1.0 && (near[1] + 500.0).abs() < 1.0);
        // Below the plane by the curve of the Earth: about d² / 2R
        assert!((near[2] + 1_250_000.0 / (2.0 * EARTH_RADIUS)).abs() < 0.05, "{near:?}");
    }

    #[test]
    fn far_away_the_land_curves_down_and_its_far_side_is_hidden() {
        let local = Local::new(0.0, 0.0);
        let globe = Globe {
            local,
            transition: 1.0,
            at: [0.0; 2],
        };
        // A quarter of the way round, east: on the horizon of the Earth, at its center's height
        let [east, north] = local.to_local(0.0, 90.0);
        let side = globe.bend([east, north, 0.0]);
        assert!((side[0] - EARTH_RADIUS).abs() < 1.0, "{side:?}");
        assert!((side[2] + EARTH_RADIUS).abs() < 1.0, "{side:?}");
        // Seen from far above the place: the near side, not the far one
        let camera = OrbitCamera::top([0.0; 3], 20_000_000.0);
        assert!(globe.faces(&camera, [0.0, 0.0, 0.0]));
        let [east, north] = local.to_local(0.0, 170.0);
        assert!(!globe.faces(&camera, [east, north, 0.0]));
        // Half way: half way between
        let half = Globe {
            local,
            transition: 0.5,
            at: [0.0; 2],
        };
        let [east, north] = local.to_local(0.0, 90.0);
        let mid = half.bend([east, north, 0.0]);
        assert!((mid[0] - (east + EARTH_RADIUS) / 2.0).abs() < 1.0);
    }
}
