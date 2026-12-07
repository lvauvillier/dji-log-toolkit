//! Buildings as blocks on the ground: their footprints raised to their heights, as MapLibre
//! draws `fill-extrusion`: in a light color, a touch of the imagery under them in it, lit by a
//! light that turns with the view so that no two walls side by side look alike, and a little
//! darker at the foot of their walls. Their roofs aren't draped with the imagery, which shows
//! tall buildings leaning, their roofs off their footprints.

use crate::geo::Area;
use crate::imagery::Imagery;
use crate::math;
use crate::scene::{Ground, Mesh, Ring};
use crate::terrain::Heightmap;

/// A building given by its host: its outline and heights
#[derive(Debug, Clone, PartialEq)]
pub struct Footprint {
    /// Latitudes and longitudes around it, in either direction, not closed
    pub outline: Vec<(f64, f64)>,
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
    /// The footprints on the ground, standing on its lowest point under them, in the colors of
    /// the imagery; in `color` without imagery
    pub fn new(ground: &Ground, footprints: &[Footprint], color: [u8; 4]) -> Buildings {
        let land = Land {
            ground,
            heights: &ground.heightmap,
            imagery: ground.imagery.as_ref(),
            bands: true,
        };
        Buildings::on(&land, footprints, color)
    }

    /// The footprints on a ring around the ground, on its heights and in the colors of its
    /// imagery
    pub fn on_ring(
        ground: &Ground,
        ring: &Ring,
        footprints: &[Footprint],
        color: [u8; 4],
    ) -> Buildings {
        let land = Land {
            ground,
            heights: &ring.heightmap,
            imagery: ring.imagery.as_ref(),
            bands: false,
        };
        Buildings::on(&land, footprints, color)
    }

    fn on(land: &Land, footprints: &[Footprint], color: [u8; 4]) -> Buildings {
        let mut buildings = Buildings::default();
        for footprint in footprints {
            buildings.add(land, footprint, color);
        }
        buildings
    }

    fn add(&mut self, land: &Land, footprint: &Footprint, color: [u8; 4]) {
        let ground = land.ground;
        let mut outline: Vec<(f64, f64)> = footprint.outline.clone();
        outline.dedup();
        if outline.first() == outline.last() {
            outline.pop();
        }
        if outline.len() < 3 || footprint.height <= footprint.min_height {
            return;
        }
        let mut points: Vec<[f32; 2]> = outline
            .iter()
            .map(|&(lat, lon)| {
                let p = ground.position(lat, lon, 0.0);
                [p[0], p[1]]
            })
            .collect();
        // Counterclockwise seen from above, so that the walls face out and the roof up
        if signed_area(&points) < 0.0 {
            points.reverse();
            outline.reverse();
        }
        let floor = outline
            .iter()
            .map(|&(lat, lon)| land.heights.height_at(lat, lon) - ground.base)
            .fold(f32::INFINITY, f32::min);
        let top = floor + footprint.height;
        let bottom = if footprint.min_height > 0.0 {
            floor + footprint.min_height
        } else {
            floor - FOOTING
        };

        let roof = roof_color(land.imagery, &outline).unwrap_or([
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
        for [a, b, c] in triangulate(&points) {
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
                .filter(|&z| land.bands && z > bottom && z < top),
        );
        levels.push(top);
        for i in 0..points.len() {
            let (a, b) = (points[i], points[(i + 1) % points.len()]);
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

/// What buildings stand on: the heights of the ground or of a ring, and its imagery, in the
/// scene of the ground
struct Land<'a> {
    ground: &'a Ground,
    heights: &'a Heightmap,
    imagery: Option<&'a Imagery>,
    /// Whether the walls are cut into bands at their foot: too far to tell on the rings
    bands: bool,
}

/// The color of a building: the buildings' light color with a touch of the mean of the imagery
/// inside its outline; none without imagery
fn roof_color(imagery: Option<&Imagery>, outline: &[(f64, f64)]) -> Option<[f32; 3]> {
    let imagery = imagery?;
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
            if let Some([r, g, b]) = imagery.color_at(lat, lon) {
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

/// Twice the area of a polygon, positive counterclockwise
fn signed_area(points: &[[f32; 2]]) -> f32 {
    (0..points.len())
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % points.len()]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum()
}

fn cross(o: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

/// The triangles of a simple polygon, counterclockwise, by cutting its ears off one by one; a
/// fan from its first point if it isn't simple
fn triangulate(points: &[[f32; 2]]) -> Vec<[usize; 3]> {
    let mut left: Vec<usize> = (0..points.len()).collect();
    let mut triangles = Vec::with_capacity(points.len().saturating_sub(2));
    let mut misses = 0;
    let mut i = 0;
    while left.len() > 3 {
        let n = left.len();
        let (a, b, c) = (left[(i + n - 1) % n], left[i % n], left[(i + 1) % n]);
        let (pa, pb, pc) = (points[a], points[b], points[c]);
        let convex = cross(pa, pb, pc) > 0.0;
        let empty = convex
            && left.iter().all(|&k| {
                k == a || k == b || k == c || {
                    let p = points[k];
                    !(cross(pa, pb, p) >= 0.0 && cross(pb, pc, p) >= 0.0 && cross(pc, pa, p) >= 0.0)
                }
            });
        if empty {
            triangles.push([a, b, c]);
            left.remove(i % n);
            misses = 0;
        } else {
            i += 1;
            misses += 1;
            if misses > n {
                // Not simple: what is left as a fan
                for k in 1..left.len() - 1 {
                    triangles.push([left[0], left[k], left[k + 1]]);
                }
                return triangles;
            }
        }
    }
    if left.len() == 3 {
        triangles.push([left[0], left[1], left[2]]);
    }
    triangles
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_l_shaped_roof_is_cut_into_four_triangles() {
        // An L, counterclockwise: its notch must not be covered
        let l = [
            [0.0, 0.0],
            [2.0, 0.0],
            [2.0, 1.0],
            [1.0, 1.0],
            [1.0, 2.0],
            [0.0, 2.0],
        ];
        let triangles = triangulate(&l);
        assert_eq!(triangles.len(), 4);
        let area: f32 = triangles
            .iter()
            .map(|&[a, b, c]| cross(l[a], l[b], l[c]) / 2.0)
            .sum();
        assert!((area - 3.0).abs() < 1e-5, "{area}");
        assert!(triangles
            .iter()
            .all(|&[a, b, c]| cross(l[a], l[b], l[c]) > 0.0));
    }

    #[test]
    fn a_building_stands_on_its_lowest_ground_with_its_walls_out() {
        let ground = crate::scene::tests::ground();
        let square = vec![
            (45.005, 6.002),
            (45.005, 6.0021),
            (45.0051, 6.0021),
            (45.0051, 6.002),
        ];
        let buildings = Buildings::new(
            &ground,
            &[Footprint {
                outline: square.clone(),
                height: 12.0,
                min_height: 0.0,
            }],
            [200; 4],
        );
        let mesh = &buildings.mesh;
        // Each wall cut at 5 and 10 meters, as its foot lightens
        assert_eq!(mesh.vertices.len(), 4 + 4 * 8);
        assert_eq!(mesh.indices.len(), 6 + 4 * 3 * 6);
        // Without imagery, in the color given, opaque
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
        let none = Buildings::new(
            &ground,
            &[Footprint {
                outline: square[..2].to_vec(),
                height: 12.0,
                min_height: 0.0,
            }],
            [200; 4],
        );
        assert!(none.mesh.vertices.is_empty());
    }

    #[test]
    fn a_building_on_a_ring_stands_on_its_land_without_bands() {
        let ground = crate::scene::tests::ground();
        let ring = Ring::new(&ground, &ground.heightmap, None, None);
        // North of the ground, in the ring
        let (hole, area) = (ring.hole, ring.area);
        let lat = (hole.north + area.north) / 2.0;
        let lon = (hole.west + hole.east) / 2.0;
        let square = vec![
            (lat, lon),
            (lat, lon + 0.0001),
            (lat + 0.0001, lon + 0.0001),
            (lat + 0.0001, lon),
        ];
        let buildings = Buildings::on_ring(
            &ground,
            &ring,
            &[Footprint {
                outline: square.clone(),
                height: 60.0,
                min_height: 0.0,
            }],
            [200; 4],
        );
        let mesh = &buildings.mesh;
        // A roof and four walls of one band each, however high
        assert_eq!(mesh.vertices.len(), 4 + 4 * 4);
        let floor = square
            .iter()
            .map(|&(lat, lon)| ring.heightmap.height_at(lat, lon) - ground.base)
            .fold(f32::INFINITY, f32::min);
        assert!((mesh.vertices[0].position[2] - (floor + 60.0)).abs() < 1e-3);
    }
}
