//! The land of a flight: its frame and the ground of its area, and the tiles of land drawn
//! around the camera, each a grid on its own heights. Heights are meters above the ground at the
//! takeoff, which is at zero.

use crate::geo::{mercator_inverse, Area, Local, TileId};
use crate::math::{self, Vec3};
use crate::mesh::Mesh;
use crate::terrain::{Dem, Heightmap};

/// A vertex of the terrain
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct TerrainVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}

/// The ground of the flight's area: where the scene is measured from, and the heights the track
/// and the aircraft stand on. Made once per flight, off the UI thread.
#[derive(Debug, Clone)]
pub struct Ground {
    pub area: Area,
    /// Where east and north are measured from: the takeoff
    pub local: Local,
    /// Meters above sea level of the ground at the takeoff, the scene's zero
    pub base: f32,
    pub heightmap: Heightmap,
}

impl Ground {
    /// The ground of the area from its heights, with the takeoff at the origin
    pub fn new(area: Area, heightmap: Heightmap, takeoff: (f64, f64)) -> Ground {
        let local = Local::new(takeoff.0, takeoff.1);
        let base = heightmap.height_at(takeoff.0, takeoff.1);
        Ground {
            area,
            local,
            base,
            heightmap,
        }
    }

    /// The height of the ground at a position, above the takeoff
    pub fn ground_at(&self, lat: f64, lon: f64) -> f32 {
        self.heightmap.height_at(lat, lon) - self.base
    }

    /// The height of the ground under a point of the scene
    pub fn ground_at_local(&self, point: Vec3) -> f32 {
        let (lat, lon) = self.local.to_geo(f64::from(point[0]), f64::from(point[1]));
        self.ground_at(lat, lon)
    }

    /// A position at a height above the takeoff, in the scene
    pub fn position(&self, lat: f64, lon: f64, height: f32) -> Vec3 {
        let [east, north] = self.local.to_local(lat, lon);
        [east as f32, north as f32, height]
    }

    /// Half the diagonal of the area, in meters
    pub fn radius(&self) -> f32 {
        let (w, h) = self.area.size();
        ((w * w + h * h).sqrt() / 2.0) as f32
    }

    /// The middle of the area, on the ground
    pub fn center(&self) -> Vec3 {
        let (lat, lon) = self.area.center();
        self.position(lat, lon, self.ground_at(lat, lon))
    }
}

/// Cells of a tile's terrain on a side
pub const CELLS: usize = 32;
/// How deep the skirts of a tile hang, in shares of its width
const SKIRT: f32 = 0.05;
/// How far the skirts lean out under the next tiles, in shares of the tile's width: seen from
/// straight above, they fill the cracks between tiles of other zooms, a pixel or so wide
const SKIRT_OUT: f32 = 0.004;

/// The terrain of a tile of the land, in the scene of the ground: a grid on the heights of an
/// elevation tile, its own or one of a lower zoom that holds it, with skirts hanging from its
/// edges, as MapLibre's, that hide the cracks along its neighbors of other zooms. Its texture
/// coordinates go from 0 to 1 across the tile, from its north-west corner.
#[derive(Debug, Clone)]
pub struct TileTerrain {
    pub id: TileId,
    /// The elevation tile its heights are from; none, at sea level
    pub dem: Option<TileId>,
    /// Its north-west corner in the scene, east and north of the takeoff, which its vertices
    /// are from: in full precision, as far from the takeoff a vertex of the scene is too coarse
    /// to draw
    pub origin: [f64; 2],
    pub mesh: Mesh<TerrainVertex>,
    /// Its lowest and highest points, above the takeoff
    pub heights: (f32, f32),
}

impl TileTerrain {
    pub fn new(id: TileId, dem: Option<&Dem>, ground: &Ground) -> TileTerrain {
        let n = f64::from(1u32 << id.z);
        let cells = CELLS as i64;
        let (lat, lon) = mercator_inverse(f64::from(id.x) / n, f64::from(id.y) / n);
        let origin = ground.local.to_local(lat, lon);
        // The grid with a cell more on each side, for the normals at its edges
        let side = CELLS + 3;
        let mut grid: Vec<Vec3> = Vec::with_capacity(side * side);
        for row in -1..=cells + 1 {
            for col in -1..=cells + 1 {
                let (lat, lon) = mercator_inverse(
                    (f64::from(id.x) + col as f64 / cells as f64) / n,
                    (f64::from(id.y) + row as f64 / cells as f64) / n,
                );
                let height = dem.map_or(0.0, |dem| dem.height_at(lat, lon)) - ground.base;
                let [east, north] = ground.local.to_local(lat, lon);
                grid.push([
                    (east - origin[0]) as f32,
                    (north - origin[1]) as f32,
                    height,
                ]);
            }
        }
        let at = |col: usize, row: usize| grid[(row + 1) * side + col + 1];
        let around = |col: usize, row: usize, dx: i64, dy: i64| {
            grid[(row as i64 + 1 + dy) as usize * side + (col as i64 + 1 + dx) as usize]
        };
        let mut mesh = Mesh::default();
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for row in 0..=CELLS {
            for col in 0..=CELLS {
                let position = at(col, row);
                lo = lo.min(position[2]);
                hi = hi.max(position[2]);
                // From the neighbors on both sides
                let dx = math::sub(around(col, row, 1, 0), around(col, row, -1, 0));
                let dy = math::sub(around(col, row, 0, -1), around(col, row, 0, 1));
                mesh.vertices.push(TerrainVertex {
                    position,
                    normal: math::normalize(math::cross(dx, dy)),
                    uv: [col as f32 / CELLS as f32, row as f32 / CELLS as f32],
                });
            }
        }
        let stride = (CELLS + 1) as u32;
        for row in 0..CELLS as u32 {
            for col in 0..CELLS as u32 {
                let i = row * stride + col;
                let (right, below) = (i + 1, i + stride);
                // Counterclockwise seen from above: rows go south
                mesh.indices
                    .extend([i, below, right, right, below, below + 1]);
            }
        }
        // The edge, all around, then the skirt under each of its points
        let last = CELLS as u32;
        let edge = edge_ring();
        let width = math::length(math::sub(at(CELLS, 0), at(0, 0)));
        let depth = width * SKIRT + 1.0;
        let out = width * SKIRT_OUT;
        let first = mesh.vertices.len() as u32;
        for &i in &edge {
            let mut vertex = mesh.vertices[i as usize];
            vertex.position[2] -= depth;
            // Out from its side: east, west, north or south
            let (col, row) = (i % stride, i / stride);
            let side = |at: u32| {
                if at == 0 {
                    -1.0
                } else if at == last {
                    1.0
                } else {
                    0.0
                }
            };
            vertex.position[0] += side(col) * out;
            vertex.position[1] -= side(row) * out;
            mesh.vertices.push(vertex);
        }
        for (k, pair) in edge.windows(2).enumerate() {
            let (a, b) = (pair[0], pair[1]);
            let (a_low, b_low) = (first + k as u32, first + k as u32 + 1);
            mesh.indices.extend([a, a_low, b, b, a_low, b_low]);
        }
        TileTerrain {
            id,
            dem: dem.map(|dem| dem.id),
            origin,
            mesh,
            heights: (lo, hi),
        }
    }

    /// The height of its surface at a point of the tile, 0 to 1 from its north-west corner, as
    /// its triangles go; past its edges, as at them
    pub fn height_at_uv(&self, u: f32, v: f32) -> f32 {
        let stride = CELLS + 1;
        let (x, y) = (
            (u * CELLS as f32).clamp(0.0, CELLS as f32),
            (v * CELLS as f32).clamp(0.0, CELLS as f32),
        );
        let (col, row) = ((x as usize).min(CELLS - 1), (y as usize).min(CELLS - 1));
        let (fx, fy) = (x - col as f32, y - row as f32);
        let z = |c: usize, r: usize| self.mesh.vertices[r * stride + c].position[2];
        let (nw, ne, sw, se) = (
            z(col, row),
            z(col + 1, row),
            z(col, row + 1),
            z(col + 1, row + 1),
        );
        // Each cell is cut from its north-east corner to its south-west one
        if fx + fy <= 1.0 {
            nw + fx * (ne - nw) + fy * (sw - nw)
        } else {
            se + (1.0 - fx) * (sw - se) + (1.0 - fy) * (ne - se)
        }
    }

    /// The terrain with its edges on the surface of coarser neighbors, as engines of terrain
    /// stitch their tiles: no step shows between them, whatever their elevation. `sides` gives,
    /// on the north, east, south and west, the height of the neighbor's surface along the
    /// side, from 0 at its west or north end to 1 at its east or south end.
    pub fn stitched(&self, sides: [Option<&dyn Fn(f32) -> f32>; 4]) -> TileTerrain {
        let mut mesh = self.mesh.clone();
        let stride = CELLS + 1;
        let mut moved = vec![0.0f32; stride * stride];
        for (side, height) in sides.iter().enumerate() {
            let Some(height) = height else {
                continue;
            };
            for k in 0..=CELLS {
                let (col, row) = match side {
                    0 => (k, 0),
                    1 => (CELLS, k),
                    2 => (k, CELLS),
                    _ => (0, k),
                };
                let i = row * stride + col;
                let to = height(k as f32 / CELLS as f32);
                moved[i] = to - self.mesh.vertices[i].position[2];
                mesh.vertices[i].position[2] = to;
            }
        }
        // The skirts move with the edge they hang from
        let first = stride * stride;
        for (k, &i) in edge_ring().iter().enumerate() {
            mesh.vertices[first + k].position[2] += moved[i as usize];
        }
        let (lo, hi) = mesh.vertices[..first]
            .iter()
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| {
                (lo.min(v.position[2]), hi.max(v.position[2]))
            });
        TileTerrain {
            id: self.id,
            dem: self.dem,
            origin: self.origin,
            mesh,
            heights: (lo, hi),
        }
    }
}

/// The points of a tile's grid on its edge, all around from its north-west corner, eastward
/// first, back to it
fn edge_ring() -> Vec<u32> {
    let (last, stride) = (CELLS as u32, (CELLS + 1) as u32);
    let mut edge: Vec<u32> = Vec::with_capacity(4 * CELLS + 1);
    edge.extend(0..last);
    edge.extend((0..last).map(|r| r * stride + last));
    edge.extend((1..=last).rev().map(|c| last * stride + c));
    edge.extend((1..=last).rev().map(|r| r * stride));
    edge.push(0);
    edge
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::geo::tile_area;

    pub(crate) fn ground() -> Ground {
        let area = Area {
            south: 45.0,
            west: 6.0,
            north: 45.01,
            east: 6.01,
        };
        let mut map = Heightmap::flat(area, 4);
        // A slope up to the east
        for row in 0..map.rows {
            for col in 0..map.cols {
                map.heights[row * map.cols + col] = 1000.0 + col as f32 * 10.0;
            }
        }
        Ground::new(area, map, (45.005, 6.0))
    }

    #[test]
    fn the_ground_is_at_zero_under_the_takeoff() {
        let ground = ground();
        assert_eq!(ground.base, 1000.0);
        assert_eq!(ground.ground_at(45.005, 6.0), 0.0);
        assert!(ground.ground_at(45.005, 6.01) > 0.0);
        assert_eq!(ground.position(45.005, 6.0, 12.0), [0.0, 0.0, 12.0]);
    }

    #[test]
    fn a_tile_of_land_is_a_grid_with_skirts_on_its_heights() {
        let ground = ground();
        let id = TileId {
            z: 14,
            x: 8465,
            y: 5867,
        };
        // Without heights: at sea level, a thousand meters under the takeoff
        let flat = TileTerrain::new(id, None, &ground);
        let grid = (CELLS + 1) * (CELLS + 1);
        assert_eq!(flat.mesh.vertices.len(), grid + 4 * CELLS + 1);
        assert_eq!(flat.mesh.indices.len(), CELLS * CELLS * 6 + 4 * CELLS * 6);
        assert_eq!(flat.heights, (-1000.0, -1000.0));
        assert_eq!(flat.dem, None);
        // Its corners on the tile's, its texture across it from the north-west
        let area = tile_area(id);
        // In the scene, from the tile's origin
        let at = |v: TerrainVertex| {
            let [x, y] = flat.origin;
            [
                v.position[0] + x as f32,
                v.position[1] + y as f32,
                v.position[2],
            ]
        };
        let first = flat.mesh.vertices[0];
        assert_eq!(first.position[..2], [0.0, 0.0]);
        let north_west = ground.position(area.north, area.west, -1000.0);
        assert!(math::length(math::sub(at(first), north_west)) < 1e-2);
        assert_eq!(first.uv, [0.0, 0.0]);
        let last = flat.mesh.vertices[grid - 1];
        let south_east = ground.position(area.south, area.east, -1000.0);
        assert!(math::length(math::sub(at(last), south_east)) < 1e-2);
        assert_eq!(last.uv, [1.0, 1.0]);
        assert!(flat.mesh.vertices[..grid]
            .iter()
            .all(|v| (v.normal[2] - 1.0).abs() < 1e-5));
        // The skirts hang under the edge, and lean out of the tile: under its neighbors
        let skirts = &flat.mesh.vertices[grid..];
        assert!(skirts.iter().all(|v| v.position[2] < -1000.0));
        let inside = |p: Vec3| {
            p[0] > north_west[0]
                && p[0] < south_east[0]
                && p[1] < north_west[1]
                && p[1] > south_east[1]
        };
        assert!(skirts.iter().all(|v| !inside(at(*v))));
        // A little: by far less than a cell
        let (dx, dy) = (
            at(skirts[0])[0] - north_west[0],
            at(skirts[0])[1] - north_west[1],
        );
        assert!(dx < 0.0 && dy > 0.0 && dx.hypot(dy) < 20.0);
    }

    #[test]
    fn a_tile_stitched_to_a_coarser_neighbor_meets_its_surface() {
        let ground = ground();
        let id = TileId {
            z: 14,
            x: 8465,
            y: 5867,
        };
        let flat = TileTerrain::new(id, None, &ground);
        // Its surface between its points, as its triangles go
        assert_eq!(flat.height_at_uv(0.37, 0.81), -1000.0);
        // Its east side on a neighbor sloping from 5 to 25 meters, north to south
        let slope = |t: f32| 5.0 + 20.0 * t;
        let stitched = flat.stitched([None, Some(&slope), None, None]);
        assert_eq!(stitched.id, id);
        assert!((stitched.height_at_uv(1.0, 0.0) - 5.0).abs() < 1e-4);
        assert!((stitched.height_at_uv(1.0, 0.5) - 15.0).abs() < 1e-4);
        assert!((stitched.height_at_uv(1.0, 1.0) - 25.0).abs() < 1e-4);
        // The rest as it was, and the skirts still under the edge
        assert_eq!(stitched.height_at_uv(0.0, 0.5), -1000.0);
        assert_eq!(stitched.heights, (-1000.0, 25.0));
        let grid = (CELLS + 1) * (CELLS + 1);
        let skirts = &stitched.mesh.vertices[grid..];
        for (k, &i) in edge_ring().iter().enumerate() {
            assert!(skirts[k].position[2] < stitched.mesh.vertices[i as usize].position[2]);
        }
    }

    #[test]
    fn neighbors_on_the_same_heights_meet_on_their_edge() {
        let ground = ground();
        let dem_id = TileId {
            z: 12,
            x: 2116,
            y: 1466,
        };
        let size = 4u32;
        // Heights rising to the south-east
        let image = image::RgbImage::from_fn(size, size, |x, y| {
            let v = 32768.0 + 100.0 * (x + y) as f32;
            image::Rgb([(v / 256.0) as u8, (v % 256.0) as u8, 0])
        });
        let mut bytes = Vec::new();
        image
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        let dem = Dem::decode(dem_id, &bytes).unwrap();
        let [west, east] = [
            TileId {
                z: 14,
                x: dem_id.x * 4 + 1,
                y: dem_id.y * 4 + 1,
            },
            TileId {
                z: 14,
                x: dem_id.x * 4 + 2,
                y: dem_id.y * 4 + 1,
            },
        ]
        .map(|id| TileTerrain::new(id, Some(&dem), &ground));
        assert_eq!(west.dem, Some(dem_id));
        assert!(west.heights.0 < west.heights.1);
        let stride = CELLS + 1;
        for row in 0..=CELLS {
            let a = west.mesh.vertices[row * stride + CELLS];
            let b = east.mesh.vertices[row * stride];
            // In the scene, from each tile's origin
            let at = |tile: &TileTerrain, p: math::Vec3| {
                [0, 1, 2].map(|k| f64::from(p[k]) + tile.origin.get(k).copied().unwrap_or(0.0))
            };
            let (a_at, b_at) = (at(&west, a.position), at(&east, b.position));
            assert!(math::length(math::between(a_at, b_at)) < 1e-2);
            assert!(math::length(math::sub(a.normal, b.normal)) < 1e-3);
        }
    }
}
