//! Buildings as blocks on the ground: their footprints raised to their heights, as MapLibre
//! draws `fill-extrusion`: in a light color, a touch of the imagery under them in it, lit by a
//! light that turns with the view so that no two walls side by side look alike, and a little
//! darker at the foot of their walls. Their roofs aren't draped with the imagery, which shows
//! tall buildings leaning, their roofs off their footprints.

use crate::geo::Area;
use crate::land::Ground;
use crate::math;
use crate::mesh::Mesh;
use crate::triangulate::{signed_area, triangulate};

/// A building given by its host: its outline and heights
#[derive(Debug, Clone, PartialEq)]
pub struct Footprint {
    /// Latitudes and longitudes around it, in either direction, not closed
    pub outline: Vec<(f64, f64)>,
    /// Its courtyards, each as its outline
    pub holes: Vec<Vec<(f64, f64)>>,
    /// Meters above the ground of its top, and of its bottom for a part raised above the ground
    pub height: f32,
    pub min_height: f32,
}

/// A vertex of a building: as a lit model's, with the height of the ground it stands on, from
/// which the buildings rise as they appear
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct BuildingVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// sRGB, opaque
    pub color: [u8; 4],
    pub floor: f32,
}

/// The buildings of the ground, ready to draw
#[derive(Debug, Clone, Default)]
pub struct Buildings {
    /// Where their vertices are from in the scene, east and north of the takeoff: in full
    /// precision, as far from the takeoff a vertex of the scene is too coarse to draw a roof
    pub origin: [f64; 2],
    /// Their roofs and walls, opaque
    pub mesh: Mesh<BuildingVertex>,
}

/// Meters the walls go into the ground, so that no gap shows under them on a slope
const FOOTING: f32 = 1.0;
/// The shade of the foot of a wall, darkened by the ground around it, and the meters up which it
/// lightens to the full color
const WALL_FOOT: f32 = 0.5;
const FOOT_HEIGHT: f32 = 25.0;
/// The bands a wall is cut into over those meters
const FOOT_BANDS: usize = 5;
/// The buildings' light color, and the share of it in their color: the rest is the imagery's
/// under them, a dark and busy mean that would make them gray
const LIGHT: [f32; 3] = [0.94, 0.93, 0.9];
const LIFT: f32 = 0.85;

impl Buildings {
    /// The footprints on the land, each standing on its lowest point under it, in the colors
    /// of the land seen from above under them; in `color` where they aren't known
    pub fn new(site: &Site, footprints: &[Footprint], color: [u8; 4]) -> Buildings {
        let first = footprints
            .iter()
            .find_map(|footprint| footprint.outline.first());
        let mut buildings = Buildings {
            origin: first.map_or([0.0; 2], |&(lat, lon)| site.ground.local.to_local(lat, lon)),
            ..Buildings::default()
        };
        for footprint in footprints {
            buildings.add(site, footprint, color);
        }
        buildings
    }

    fn add(&mut self, site: &Site, footprint: &Footprint, color: [u8; 4]) {
        let ground = site.ground;
        if footprint.height <= footprint.min_height {
            return;
        }
        // Each ring in the scene, without its repeated corners: the outline counterclockwise
        // seen from above, the courtyards clockwise, so that the walls face out of the building
        // and the roof up. Each corner also in meters from the building's first, in full
        // precision: far from the takeoff, the scene's own coordinates are too coarse to tell
        // which way a wall turns.
        let Some(&(lat0, lon0)) = footprint.outline.first() else {
            return;
        };
        let origin = ground.local.to_local(lat0, lon0);
        let set = self.origin;
        let ring = |outline: &[(f64, f64)], counterclockwise: bool| -> Vec<Corner> {
            let mut ring: Vec<Corner> = outline
                .iter()
                .map(|&(lat, lon)| {
                    let q = ground.local.to_local(lat, lon);
                    Corner {
                        geo: (lat, lon),
                        at: [(q[0] - set[0]) as f32, (q[1] - set[1]) as f32],
                        near: [(q[0] - origin[0]) as f32, (q[1] - origin[1]) as f32],
                    }
                })
                .collect();
            ring.dedup_by(|a, b| a.near == b.near);
            if ring.len() > 1 && ring.first().map(|c| c.near) == ring.last().map(|c| c.near) {
                ring.pop();
            }
            let near: Vec<[f32; 2]> = ring.iter().map(|c| c.near).collect();
            if (signed_area(&near) > 0.0) != counterclockwise {
                ring.reverse();
            }
            ring
        };
        let outer = ring(&footprint.outline, true);
        if outer.len() < 3 {
            return;
        }
        let mut rings = vec![outer];
        rings.extend(
            footprint
                .holes
                .iter()
                .map(|hole| ring(hole, false))
                .filter(|hole| hole.len() >= 3),
        );
        let outline: Vec<(f64, f64)> = rings[0].iter().map(|c| c.geo).collect();
        let points: Vec<[f32; 2]> = rings.iter().flatten().map(|c| c.at).collect();
        let near: Vec<[f32; 2]> = rings.iter().flatten().map(|c| c.near).collect();
        let mut starts = Vec::new();
        let mut at = 0;
        for ring in &rings {
            starts.push(at);
            at += ring.len();
        }
        let floor = rings
            .iter()
            .flatten()
            .map(|c| (site.height)(c.geo.0, c.geo.1))
            .fold(f32::INFINITY, f32::min);
        let top = floor + footprint.height;
        let bottom = if footprint.min_height > 0.0 {
            floor + footprint.min_height
        } else {
            floor - FOOTING
        };

        let roof = roof_color(site.color, &outline).unwrap_or([
            f32::from(color[0]) / 255.0,
            f32::from(color[1]) / 255.0,
            f32::from(color[2]) / 255.0,
        ]);
        let rgba = |shade: f32| {
            let c = |v: f32| (v * shade * 255.0).round().clamp(0.0, 255.0) as u8;
            [c(roof[0]), c(roof[1]), c(roof[2]), 255]
        };

        let mesh = &mut self.mesh;
        let first = mesh.vertices.len() as u32;
        for p in &points {
            mesh.vertices.push(BuildingVertex {
                position: [p[0], p[1], top],
                normal: [0.0, 0.0, 1.0],
                color: rgba(1.0),
                floor,
            });
        }
        for [a, b, c] in triangulate(&near, &starts[1..]) {
            mesh.indices
                .extend([first + a as u32, first + b as u32, first + c as u32]);
        }
        // From the foot of the walls to their top: the shade of a wall's foot over its first
        // meters, as the ground darkens it
        let foot_shade = |z: f32| {
            let up = ((z - floor) / FOOT_HEIGHT).clamp(0.0, 1.0);
            // Smooth at both ends, as the shadow of the ground fades up the wall
            WALL_FOOT + (1.0 - WALL_FOOT) * up * up * (3.0 - 2.0 * up)
        };
        // Cut into bands over those first meters, so that the shade follows its curve there
        let mut levels = vec![bottom];
        levels.extend(
            (1..=FOOT_BANDS)
                .map(|k| floor + FOOT_HEIGHT * k as f32 / FOOT_BANDS as f32)
                .filter(|&z| site.bands && z > bottom && z < top),
        );
        levels.push(top);
        let edges = rings.iter().zip(&starts).flat_map(|(ring, &start)| {
            let n = ring.len();
            (0..n).map(move |k| (start + k, start + (k + 1) % n))
        });
        for (i, j) in edges {
            let (a, b) = (points[i], points[j]);
            let normal = math::normalize([b[1] - a[1], a[0] - b[0], 0.0]);
            let first = mesh.vertices.len() as u32;
            for &z in &levels {
                for p in [a, b] {
                    mesh.vertices.push(BuildingVertex {
                        position: [p[0], p[1], z],
                        normal,
                        color: rgba(foot_shade(z)),
                        floor,
                    });
                }
            }
            for k in 0..levels.len() as u32 - 1 {
                let (low, high) = (first + 2 * k, first + 2 * k + 2);
                mesh.indices
                    .extend([low, low + 1, high + 1, low, high + 1, high]);
            }
        }
    }
}

/// A corner of a building: where it is, from the origin of its set, and in meters from the
/// building's first
struct Corner {
    geo: (f64, f64),
    at: [f32; 2],
    near: [f32; 2],
}

/// What buildings stand on, in the scene of the ground
pub struct Site<'a> {
    pub ground: &'a Ground,
    /// The height of the land at a place, above the takeoff
    pub height: &'a dyn Fn(f64, f64) -> f32,
    /// The color of the land at a place seen from above, where it is known
    pub color: &'a dyn Fn(f64, f64) -> Option<[u8; 3]>,
    /// Whether the walls are cut into bands at their foot: too far to tell from afar
    pub bands: bool,
}

/// The color of a building: the buildings' light color with a touch of the mean of the land
/// seen from above inside its outline; none where it isn't known
fn roof_color(
    color: &dyn Fn(f64, f64) -> Option<[u8; 3]>,
    outline: &[(f64, f64)],
) -> Option<[f32; 3]> {
    let mut bounds = Area {
        south: f64::INFINITY,
        west: f64::INFINITY,
        north: f64::NEG_INFINITY,
        east: f64::NEG_INFINITY,
    };
    for &(lat, lon) in outline {
        bounds.south = bounds.south.min(lat);
        bounds.north = bounds.north.max(lat);
        bounds.west = bounds.west.min(lon);
        bounds.east = bounds.east.max(lon);
    }
    let mut sum = [0.0f32; 3];
    let mut count = 0;
    const STEPS: usize = 6;
    for i in 0..STEPS {
        for j in 0..STEPS {
            let lat =
                bounds.south + (bounds.north - bounds.south) * (i as f64 + 0.5) / STEPS as f64;
            let lon = bounds.west + (bounds.east - bounds.west) * (j as f64 + 0.5) / STEPS as f64;
            if !contains(outline, lat, lon) {
                continue;
            }
            if let Some([r, g, b]) = color(lat, lon) {
                sum[0] += f32::from(r);
                sum[1] += f32::from(g);
                sum[2] += f32::from(b);
                count += 1;
            }
        }
    }
    if count == 0 {
        return None;
    }
    let mean = sum.map(|v| v / count as f32 / 255.0);
    Some([0, 1, 2].map(|k| mean[k] + (LIGHT[k] - mean[k]) * LIFT))
}

/// Whether a point is inside an outline of latitudes and longitudes
fn contains(outline: &[(f64, f64)], lat: f64, lon: f64) -> bool {
    let mut inside = false;
    for i in 0..outline.len() {
        let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
        if (a.0 > lat) != (b.0 > lat) && lon < (b.1 - a.1) * (lat - a.0) / (b.0 - a.0) + a.1 {
            inside = !inside;
        }
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_building_stands_on_its_lowest_ground_with_its_walls_out() {
        let ground = crate::land::tests::ground();
        let height = |lat: f64, lon: f64| ground.ground_at(lat, lon);
        let site = Site {
            ground: &ground,
            height: &height,
            color: &|_, _| None,
            bands: true,
        };
        let square = vec![
            (45.005, 6.002),
            (45.005, 6.0021),
            (45.0051, 6.0021),
            (45.0051, 6.002),
        ];
        let footprint = |outline: Vec<(f64, f64)>, height: f32| Footprint {
            outline,
            holes: Vec::new(),
            height,
            min_height: 0.0,
        };
        let buildings = Buildings::new(&site, &[footprint(square.clone(), 12.0)], [200; 4]);
        let mesh = &buildings.mesh;
        // Each wall cut at 5 and 10 meters, as its foot lightens
        assert_eq!(mesh.vertices.len(), 4 + 4 * 8);
        assert_eq!(mesh.indices.len(), 6 + 4 * 3 * 6);
        // Where the land's color isn't known, in the color given, opaque
        assert_eq!(mesh.vertices[0].color, [200, 200, 200, 255]);
        let floor = square
            .iter()
            .map(|&(lat, lon)| ground.ground_at(lat, lon))
            .fold(f32::INFINITY, f32::min);
        assert!((mesh.vertices[0].position[2] - (floor + 12.0)).abs() < 1e-3);
        // Out of the building: from its middle to each wall
        let middle = mesh.vertices[..4].iter().fold([0.0f32; 2], |m, v| {
            [m[0] + v.position[0] / 4.0, m[1] + v.position[1] / 4.0]
        });
        for v in &mesh.vertices[4..] {
            let out = [v.position[0] - middle[0], v.position[1] - middle[1], 0.0];
            assert!(math::dot(out, v.normal) > 0.0);
        }
        // Too few points, or no height: nothing
        let none = Buildings::new(&site, &[footprint(square[..2].to_vec(), 12.0)], [200; 4]);
        assert!(none.mesh.vertices.is_empty());
    }

    #[test]
    fn a_building_far_from_the_takeoff_has_its_whole_roof() {
        // A building of Vanves cut at the edge of its tile, with a takeoff 1000 km east of it:
        // in the scene's own coordinates, there a dozen centimeters coarse, thin triangles of its
        // roof turned over, and the GPU dropped them
        let outline = vec![
            (48.83072716441502, 2.28515625),
            (48.83103043540972, 2.2844213247299194),
            (48.83112578039532, 2.2845661640167236),
            (48.83088691021912, 2.28515625),
        ];
        let takeoff = (48.8215, 2.2905 + 1000.0 / 73.3);
        let area = Area {
            south: takeoff.0 - 0.002,
            west: takeoff.1 - 0.003,
            north: takeoff.0 + 0.002,
            east: takeoff.1 + 0.003,
        };
        let ground = Ground::new(area, crate::terrain::Heightmap::flat(area, 8), takeoff);
        let height = |_: f64, _: f64| 0.0;
        let site = Site {
            ground: &ground,
            height: &height,
            color: &|_, _| None,
            bands: false,
        };
        let near = crate::geo::Local::new(outline[0].0, outline[0].1);
        let corners: Vec<[f32; 2]> = outline
            .iter()
            .map(|&(lat, lon)| {
                let [east, north] = near.to_local(lat, lon);
                [east as f32, north as f32]
            })
            .collect();
        let whole = f64::from(signed_area(&corners).abs() / 2.0);
        let footprint = Footprint {
            outline,
            holes: Vec::new(),
            height: 10.0,
            min_height: 0.0,
        };
        let first = footprint.outline[0];
        let buildings = Buildings::new(&site, &[footprint], [200; 4]);
        let mesh = &buildings.mesh;
        // Its vertices a few meters from their origin, where a float is fine to the millimeter,
        // and the origin where the building is
        assert!(mesh
            .vertices
            .iter()
            .all(|v| v.position[0].abs() < 100.0 && v.position[1].abs() < 100.0));
        let [east, north] = ground.local.to_local(first.0, first.1);
        let [x, y] = buildings.origin;
        assert!((east - x).abs() < 1e-3 && (north - y).abs() < 1e-3);
        assert!(x.abs() > 900_000.0);
        // Each triangle of the roof facing up, as drawn
        let roofs: Vec<f64> = mesh
            .indices
            .chunks(3)
            .filter(|t| mesh.vertices[t[0] as usize].normal == [0.0, 0.0, 1.0])
            .map(|t| {
                let p = |i: u32| mesh.vertices[i as usize].position.map(f64::from);
                let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
                ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) / 2.0
            })
            .collect();
        assert!(roofs.iter().all(|&area| area > 0.0), "{roofs:?}");
        let roof: f64 = roofs.iter().sum();
        assert!((roof - whole).abs() < whole * 0.01, "{roof} of {whole}");
    }

    #[test]
    fn a_building_around_a_courtyard_has_walls_inside_and_no_roof_over_it() {
        let ground = crate::land::tests::ground();
        let height = |_: f64, _: f64| 0.0;
        let site = Site {
            ground: &ground,
            height: &height,
            color: &|_, _| None,
            bands: false,
        };
        let square = |south: f64, west: f64, side: f64| {
            vec![
                (south, west),
                (south, west + side),
                (south + side, west + side),
                (south + side, west),
            ]
        };
        let footprint = Footprint {
            outline: square(45.005, 6.002, 0.0003),
            holes: vec![square(45.0051, 6.0021, 0.0001)],
            height: 12.0,
            min_height: 0.0,
        };
        let buildings = Buildings::new(&site, &[footprint], [200; 4]);
        let mesh = &buildings.mesh;
        // The roof's eight corners, and the walls of both rings
        assert_eq!(mesh.vertices.len(), 8 + 8 * 4);
        use crate::math::Vec3;
        // From the set's origin, as its vertices
        let at = |lat: f64, lon: f64| -> Vec3 {
            let [east, north] = ground.local.to_local(lat, lon);
            let [x, y] = buildings.origin;
            [(east - x) as f32, (north - y) as f32, 0.0]
        };
        let middle = at(45.00515, 6.00215);
        let roofs: Vec<[Vec3; 3]> = mesh
            .indices
            .chunks(3)
            .map(|t| t.iter().map(|&i| mesh.vertices[i as usize]))
            .map(|mut t| [0; 3].map(|_| t.next().unwrap()))
            .filter(|t| t.iter().all(|v| v.normal == [0.0, 0.0, 1.0]))
            .map(|t| t.map(|v| v.position))
            .collect();
        assert_eq!(roofs.len(), 8);
        let over = |p: Vec3| {
            roofs.iter().any(|t| {
                let c = |o: Vec3, a: Vec3| {
                    (a[0] - o[0]) * (p[1] - o[1]) - (a[1] - o[1]) * (p[0] - o[0])
                };
                c(t[0], t[1]) > 0.0 && c(t[1], t[2]) > 0.0 && c(t[2], t[0]) > 0.0
            })
        };
        assert!(!over(middle));
        // Off the lines of its triangles
        assert!(over(at(45.00502, 6.00227)));
        // The courtyard's walls face into it
        for v in &mesh.vertices[8..] {
            let (east, north) = (v.position[0] - middle[0], v.position[1] - middle[1]);
            if east.abs().max(north.abs()) < 5.0 {
                assert!(east * v.normal[0] + north * v.normal[1] < 0.0);
            }
        }
    }

    #[test]
    fn a_building_far_off_stands_on_its_land_in_its_colors_without_bands() {
        let ground = crate::land::tests::ground();
        // Land 300 meters above the takeoff, in a dark green
        let site = Site {
            ground: &ground,
            height: &|_, _| 300.0,
            color: &|_, _| Some([0, 80, 0]),
            bands: false,
        };
        let square = vec![
            (45.2, 6.2),
            (45.2, 6.2001),
            (45.2001, 6.2001),
            (45.2001, 6.2),
        ];
        let buildings = Buildings::new(
            &site,
            &[Footprint {
                outline: square,
                holes: Vec::new(),
                height: 60.0,
                min_height: 0.0,
            }],
            [200; 4],
        );
        let mesh = &buildings.mesh;
        // A roof and four walls of one band each, however high
        assert_eq!(mesh.vertices.len(), 4 + 4 * 4);
        assert!((mesh.vertices[0].position[2] - 360.0).abs() < 1e-3);
        // Light, with a touch of the green under it
        let [r, g, b, _] = mesh.vertices[0].color;
        assert!(g > r && g > b && r > 180, "{r} {g} {b}");
    }
}
