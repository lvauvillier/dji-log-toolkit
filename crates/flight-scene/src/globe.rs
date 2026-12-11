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
use crate::geo::{mercator, mercator_inverse, Local, EARTH_RADIUS};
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

/// Zooms a camera by `factor`, within `limits`, toward the land under `pointer` on a view
/// `size` points wide and high, as drawn, on the globe as far as the view is on it, as
/// MapLibre's globe zooms. Exactly: the place under the pointer found on the land as drawn,
/// then the camera's target turned around the globe by as much as the place under the pointer
/// is off it, until it is under it again. Roughly: the target moved toward the place by the
/// share the zoom brings the view closer, its way round the globe the shorter the farther the
/// place is. From the one to the other as the place is far round the globe or the way to it
/// near the horizon, where north up holds it under the pointer badly or not at all; slowed as
/// the way passes over the horizon or the globe is small on the view. `shown` gives the camera
/// as the view shows it, from the user's. False where no land is under the pointer, past the
/// edge of the globe: then toward the middle of the view.
pub fn zoom_toward(
    camera: &mut OrbitCamera,
    factor: f32,
    limits: (f32, f32),
    pointer: [f32; 2],
    size: [f32; 2],
    local: &Local,
    shown: impl Fn(&OrbitCamera) -> OrbitCamera,
) -> bool {
    let globe_of = |seen: &OrbitCamera| Globe {
        local: *local,
        transition: transition(local, seen.meters_per_point(size[1])),
        at: [seen.target[0], seen.target[1]],
    };
    let seen = shown(camera);
    let Some(place) = under(&seen, &globe_of(&seen), pointer, size) else {
        camera.zoom(factor, limits);
        return false;
    };
    let lat_lon = |point: DVec3| {
        let [x, y] = local.to_world(point[0], point[1]);
        mercator_inverse(x, y)
    };
    let want = lat_lon(place);
    let from = lat_lon(camera.target);
    let before = camera.distance;
    camera.zoom(factor, limits);
    if camera.distance == before {
        return true;
    }
    // Roughly: toward the place by the share the view came closer, slowed down near the
    // horizon and on a small globe; the longitude less and less as the place is farther
    let zoomed = shown(camera);
    let grazing = globe_of(&zoomed).grazing(&zoomed, zoomed.ray(pointer, size));
    let over = (-(grazing - 1.0 - SLOW_ABOVE).max(0.0) * SLOW_SHARPNESS).exp();
    let near_horizon = remap(grazing, HORIZON);
    let radius = EARTH_RADIUS / f64::from(zoomed.meters_per_point(size[1]));
    let small = 1.0 - (1.0 - SMALL_SLOW) * remap(radius / f64::from(size[0].min(size[1])), SMALL);
    let slowing = over.min(1.0 + (small - 1.0) * near_horizon);
    let share = (1.0 - f64::from(camera.distance / before)) * slowing;
    let d_lon_raw = turn(want.1 - from.1);
    let d_lon = d_lon_raw / (d_lon_raw.abs() / 180.0 + 1.0);
    let rough = (
        (from.0 + (want.0 - from.0) * share).clamp(-MAX_LATITUDE, MAX_LATITUDE),
        from.1 + d_lon * share,
    );
    // From exactly to roughly as the place is far round the globe or near the horizon, and
    // all the way as no target north up keeps it under the pointer
    let margin = under(&zoomed, &globe_of(&zoomed), pointer, size)
        .map_or(0.0, |now| north_up_margin(lat_lon(camera.target), lat_lon(now), want));
    let room = remap(margin, MARGINS);
    let blend = remap(d_lon_raw.abs(), LONGITUDES)
        .max(near_horizon)
        .powf(BLEND_EXPONENT)
        .max(room * room * (3.0 - 2.0 * room));
    let exact = (blend < 1.0)
        .then(|| exactly(camera, want, pointer, size, local, &shown, &globe_of))
        .flatten();
    let (lat, lon) = match exact {
        Some(exact) => (
            exact.0 + (rough.0 - exact.0) * blend,
            exact.1 + turn(rough.1 - exact.1) * blend,
        ),
        None => rough,
    };
    let (x, y) = mercator(lat.clamp(-MAX_LATITUDE, MAX_LATITUDE), lon);
    let [east, north] = local.from_world(local.nearest([x, y]));
    camera.target = [east, north, camera.target[2]];
    true
}

/// The target, as latitude and longitude, that puts the place `want` under the pointer, north
/// up: none where no target does
fn exactly(
    camera: &OrbitCamera,
    want: (f64, f64),
    pointer: [f32; 2],
    size: [f32; 2],
    local: &Local,
    shown: &impl Fn(&OrbitCamera) -> OrbitCamera,
    globe_of: &impl Fn(&OrbitCamera) -> Globe,
) -> Option<(f64, f64)> {
    let lat_lon = |point: DVec3| {
        let [x, y] = local.to_world(point[0], point[1]);
        mercator_inverse(x, y)
    };
    let mut camera = *camera;
    for _ in 0..STEPS {
        let seen = shown(&camera);
        let now = lat_lon(under(&seen, &globe_of(&seen), pointer, size)?);
        // Close enough, as the view shows it: a share of a point at the target
        let (gap, _) = between(want, now);
        let close = f64::from(CLOSE * seen.meters_per_point(size[1])) / EARTH_RADIUS;
        if gap <= close {
            return Some(lat_lon(camera.target));
        }
        // The view is the same around its target, north up as the camera turns it: the place
        // wanted as far and the same way from the new target as the place under the pointer is
        // from the target
        let (lat, lon) = toward(want, between(lat_lon(camera.target), now))?;
        let (x, y) = mercator(lat, lon);
        let [east, north] = local.from_world(local.nearest([x, y]));
        camera.target = [east, north, camera.target[2]];
    }
    None
}

/// How much room there is for a target, north up, that puts the place `want` where `now` is
/// seen from `target`: none, 0 or less, where no target does. Seen from its target, north up,
/// the place under a point of the view is the same way from it whatever the target: that way,
/// east, north and up at the target, turned with the target until it points at the place
/// wanted, keeps its east, so the place's height over the equator, the sine of its latitude,
/// is within the reach of its north and up.
fn north_up_margin(target: (f64, f64), now: (f64, f64), want: (f64, f64)) -> f64 {
    let (sin_lat, cos_lat) = target.0.to_radians().sin_cos();
    let (sin_lon, cos_lon) = target.1.to_radians().sin_cos();
    let p = unit(now);
    let north = -sin_lat * cos_lon * p[0] - sin_lat * sin_lon * p[1] + cos_lat * p[2];
    let up = cos_lat * cos_lon * p[0] + cos_lat * sin_lon * p[1] + sin_lat * p[2];
    north.hypot(up) - want.0.to_radians().sin().abs()
}

/// A place, latitude and longitude in degrees, as a unit vector from the center of the globe
fn unit((lat, lon): (f64, f64)) -> DVec3 {
    let (sin_lat, cos_lat) = lat.to_radians().sin_cos();
    let (sin_lon, cos_lon) = lon.to_radians().sin_cos();
    [cos_lat * cos_lon, cos_lat * sin_lon, sin_lat]
}

/// MapLibre's globe zoom: past how far over the sphere, in its radii, the way to the place
/// under the pointer slows the zoom's move toward it, and how sharply
const SLOW_ABOVE: f64 = 0.3;
const SLOW_SHARPNESS: f64 = 0.5;
/// How near the horizon, by how near the way passes the sphere's center in its radii, the zoom
/// goes from exactly to roughly
const HORIZON: (f64, f64) = (0.95, 0.999);
/// The globe's radius, over the view's smaller side, from which near the horizon the zoom's
/// move slows, down to the share left at the second
const SMALL: (f64, f64) = (0.9, 0.5);
const SMALL_SLOW: f64 = 0.25;
/// The place's longitude from the target, in degrees, over which the zoom goes from exactly to
/// roughly, and the power the share is raised to, leaning toward roughly
const LONGITUDES: (f64, f64) = (45.0, 85.0);
const BLEND_EXPONENT: f64 = 0.25;
/// The room for a target north up, from [`north_up_margin`], over which the zoom goes from
/// exactly to roughly, gently at both ends: all the way before there is none, where the exact
/// target runs off
const MARGINS: (f64, f64) = (0.15, 0.02);
/// Mercator's last latitude, the world's square's edge
const MAX_LATITUDE: f64 = 85.051_128_779_806_59;

/// Where a value is from the first of two bounds to the second, from 0 to 1
fn remap(value: f64, (from, to): (f64, f64)) -> f64 {
    ((value - from) / (to - from)).clamp(0.0, 1.0)
}

/// An angle in degrees the short way round, from -180 to 180
fn turn(degrees: f64) -> f64 {
    (degrees + 540.0).rem_euclid(360.0) - 180.0
}

/// Steps toward a place under a point of the view, and how close it is then, in points
const STEPS: usize = 32;
const CLOSE: f32 = 0.05;

/// The place of the land, in the view's frame, drawn under a point of a view `size` points
/// wide and high; none past the edge of the globe. On the sphere, where the way from the eye
/// through the point meets it; between Mercator and the sphere, from the camera's target, moved
/// a step at a time from where it is drawn to the point. Both at the target's height: at the
/// sea on the sphere, the place jumped by as much as the land is high as the view became it.
fn under(camera: &OrbitCamera, globe: &Globe, at: [f32; 2], size: [f32; 2]) -> Option<DVec3> {
    if globe.transition >= 1.0 {
        return globe.hit(camera, camera.ray(at, size), camera.target[2]);
    }
    let mut place = camera.target;
    for _ in 0..STEPS {
        let now = globe.project(camera, place.map(|v| v as f32), size)?;
        let off = [at[0] - now[0], at[1] - now[1]];
        if off[0].hypot(off[1]) < CLOSE {
            return Some(place);
        }
        // The place moved as a pan the other way moves the target: from where the eye sees it
        let mut probe = *camera;
        probe.target = place;
        probe.distance = math::length(math::between(camera.eye(), globe.bend(place))) as f32;
        probe.pan(-off[0], -off[1], size[1]);
        place = probe.target;
    }
    let now = globe.project(camera, place.map(|v| v as f32), size)?;
    ((at[0] - now[0]).hypot(at[1] - now[1]) < 1.0).then_some(place)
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

    /// Where a way from a camera's eye first meets the sphere `height` meters over the sea, as
    /// a point of the view's frame in Mercator; none if it passes it
    fn hit(&self, camera: &OrbitCamera, way: Vec3, height: f64) -> Option<DVec3> {
        let eye = camera.eye();
        let radius = EARTH_RADIUS + height;
        let center = [self.at[0], self.at[1], -EARTH_RADIUS];
        let from = sub(eye, center);
        let way = math::wide(way);
        let ahead = -(from[0] * way[0] + from[1] * way[1] + from[2] * way[2]);
        let nearest = [
            from[0] + way[0] * ahead,
            from[1] + way[1] * ahead,
            from[2] + way[2] * ahead,
        ];
        let lowest = length(nearest);
        if ahead <= 0.0 || lowest >= radius {
            return None;
        }
        let t = ahead - ((radius - lowest) * (radius + lowest)).sqrt();
        let on = [
            (from[0] + way[0] * t) / radius,
            (from[1] + way[1] * t) / radius,
            (from[2] + way[2] * t) / radius,
        ];
        // Back from the sphere to the world's square, from the frame where it touches the land
        let [x0, y0] = self.touches();
        let (lat0, _) = mercator_inverse(x0, y0);
        let (sin0, cos0) = lat0.to_radians().sin_cos();
        let (east, north, up) = (on[0], on[1], on[2]);
        let lat = (north * cos0 + up * sin0).clamp(-1.0, 1.0).asin().to_degrees();
        let dl = east.atan2(up * cos0 - north * sin0);
        let x = x0 + dl / (2.0 * PI);
        let (_, y) = mercator(lat, 0.0);
        let [e, n] = self.local.from_world([x, y]);
        Some([e, n, height])
    }

    /// How near a way from a camera's eye passes the sphere's center, in its radii: 1 for one
    /// grazing the horizon, less for one meeting the sphere
    fn grazing(&self, camera: &OrbitCamera, way: Vec3) -> f64 {
        let center = [self.at[0], self.at[1], -EARTH_RADIUS];
        let from = sub(camera.eye(), center);
        let way = math::wide(way);
        let ahead = -(from[0] * way[0] + from[1] * way[1] + from[2] * way[2]);
        let nearest = [0, 1, 2].map(|k| from[k] + way[k] * ahead.max(0.0));
        length(nearest) / EARTH_RADIUS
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

/// How far, in radians around the Earth's center, and which way, in radians clockwise from the
/// north, a place is from another, both in degrees of latitude and longitude
fn between(from: (f64, f64), to: (f64, f64)) -> (f64, f64) {
    let (lat1, lat2) = (from.0.to_radians(), to.0.to_radians());
    let dl = (to.1 - from.1).to_radians();
    let a = ((lat2 - lat1) / 2.0).sin().powi(2)
        + lat1.cos() * lat2.cos() * (dl / 2.0).sin().powi(2);
    let angle = 2.0 * a.sqrt().min(1.0).asin();
    let bearing = (dl.sin() * lat2.cos())
        .atan2(lat1.cos() * lat2.sin() - lat1.sin() * lat2.cos() * dl.cos());
    (angle, bearing)
}

/// The place from which another is that far and that way, in degrees; none where no place
/// is: north up, a place far on the side of the globe is seen within some ways only
fn toward(to: (f64, f64), (angle, bearing): (f64, f64)) -> Option<(f64, f64)> {
    let wrap = |a: f64| (a + PI).rem_euclid(2.0 * PI) - PI;
    // Back from the place, the way that has it seen the way wanted: by secants
    let off = |back: f64| wrap(between(away(to, (angle, back)), to).1 - bearing);
    let (mut a, mut b) = (bearing + PI, bearing + PI + 0.01);
    let (mut fa, mut fb) = (off(a), off(b));
    for _ in 0..24 {
        if fb.abs() < 1e-12 {
            break;
        }
        if fb == fa {
            return None;
        }
        (a, fa, b) = (b, fb, b - fb * (b - a) / (fb - fa));
        fb = off(b);
    }
    (fb.abs() < 1e-9).then(|| away(to, (angle, b)))
}

/// The place that far and that way from another, in degrees
fn away(from: (f64, f64), (angle, bearing): (f64, f64)) -> (f64, f64) {
    let lat1 = from.0.to_radians();
    let lat2 = (lat1.sin() * angle.cos() + lat1.cos() * angle.sin() * bearing.cos()).asin();
    let dl = (bearing.sin() * angle.sin() * lat1.cos())
        .atan2(angle.cos() - lat1.sin() * lat2.sin());
    (lat2.to_degrees(), from.1 + dl.to_degrees())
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
    fn the_land_under_the_pointer_moves_on_as_the_view_becomes_the_sphere_over_high_land() {
        // A target 2000 m up, tilted: zoomed out a step at a time, the place under the pointer
        // never jumps where the view becomes the sphere
        let local = Local::new(45.0, 6.0);
        let size = [800.0, 600.0];
        let pointer = [200.0, 420.0];
        let place_at = |distance: f32| {
            let mut camera = OrbitCamera::top([0.0, 0.0, 2000.0], distance);
            camera.pitch = 0.6;
            let globe = Globe {
                local,
                transition: transition(&local, camera.meters_per_point(size[1])),
                at: [0.0; 2],
            };
            (globe.transition, under(&camera, &globe, pointer, size).unwrap())
        };
        let mut distance = 5_000.0;
        let (mut was, mut before) = place_at(distance);
        while was < 1.0 {
            distance *= 1.01;
            let (now, place) = place_at(distance);
            let moved = math::length(math::between(before, place));
            assert!(moved < 100.0, "{distance} m, {was} to {now}: {moved} m");
            (was, before) = (now, place);
        }
    }

    #[test]
    fn zooming_toward_the_edge_of_the_globe_goes_from_exactly_to_roughly_without_a_jump() {
        // The pointer from the middle of the globe to its edge, zooming out: where no target
        // keeps the place under it north up, the zoom still goes toward it, and nowhere does a
        // point more move the target by much more than the points before (the exact target
        // given up where it ran off moved it by 300 times as much)
        let local = Local::new(45.0, 6.0);
        let size = [800.0, 600.0];
        let camera = OrbitCamera::top([0.0; 3], 8_000_000.0);
        let mut targets = Vec::new();
        for k in 0..=120 {
            let pointer = [400.0 + 2.0 * k as f32, 300.0 - 1.0 * k as f32];
            let mut zoomed = camera;
            if !zoom_toward(&mut zoomed, 1.4, (1.0, 1e9), pointer, size, &local, |c| *c) {
                break;
            }
            targets.push(zoomed.target);
        }
        assert!(targets.len() > 100, "{} points on the globe", targets.len());
        let steps: Vec<f32> = targets
            .windows(2)
            .map(|pair| math::length(math::between(pair[0], pair[1])))
            .collect();
        let largest = steps.iter().copied().fold(0.0, f32::max);
        let typical = steps[steps.len() / 4];
        assert!(largest < 8.0 * typical, "{largest} m for {typical} m: {steps:?}");
    }

    #[test]
    fn zooming_on_the_globe_keeps_the_land_under_the_pointer() {
        let local = Local::new(45.0, 6.0);
        let size = [800.0, 600.0];
        let globe_of = |camera: &OrbitCamera| Globe {
            local,
            transition: transition(&local, camera.meters_per_point(size[1])),
            at: [camera.target[0], camera.target[1]],
        };
        for (distance, pitch, pointer) in [
            (8_000_000.0, TOP_PITCH, [520.0, 220.0]),
            (2_000_000.0, 0.8, [150.0, 420.0]),
            (60_000.0, 0.6, [500.0, 250.0]),
            // Into Mercator, and out of it
            (10_000.0, 0.6, [200.0, 420.0]),
            (6_000.0, 0.6, [650.0, 380.0]),
        ] {
            let mut camera = OrbitCamera::top([0.0; 3], distance);
            camera.pitch = pitch;
            let place = under(&camera, &globe_of(&camera), pointer, size).unwrap();
            for factor in [0.7, 1.4] {
                let mut zoomed = camera;
                assert!(zoom_toward(
                    &mut zoomed,
                    factor,
                    (1.0, 1e9),
                    pointer,
                    size,
                    &local,
                    |c| *c
                ));
                assert!((zoomed.distance - distance * factor).abs() < 1.0);
                let now = globe_of(&zoomed)
                    .project(&zoomed, place.map(|v| v as f32), size)
                    .unwrap();
                let off = (now[0] - pointer[0]).hypot(now[1] - pointer[1]);
                assert!(off < 0.5, "{distance} {factor}: {off} points off");
            }
        }
        // Past the edge of the globe: nothing under the pointer, toward the middle
        let mut camera = OrbitCamera::top([0.0; 3], 20_000_000.0);
        assert!(!zoom_toward(&mut camera, 0.7, (1.0, 1e9), [5.0, 5.0], size, &local, |c| *c));
        assert_eq!(camera.target, [0.0; 3]);
        assert!((camera.distance - 14_000_000.0).abs() < 1.0);
    }

    const TOP_PITCH: f32 = crate::camera::TOP;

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
