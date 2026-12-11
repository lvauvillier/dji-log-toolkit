//! The tiles of land drawn around the camera and kept along the track, each a grid on its own
//! heights in a frame of its own. Heights are meters above the sea.

use crate::geo::{Local, TileId};
use crate::math::{self, Vec3};
use crate::mesh::Mesh;
use crate::terrain::Dem;

/// A vertex of the terrain
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct TerrainVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}

/// Pixels of a tile's skin a cell of its terrain covers on a side, as MapLibre's 128 cells for
/// a tile of 512 pixels: the relief as sharp whatever the size of the tiles drawn
pub const PIXELS_PER_CELL: u32 = 4;

/// Cells of a tile's terrain on a side, for tiles of `tile_size` pixels
pub fn cells_for(tile_size: u32) -> usize {
    (tile_size / PIXELS_PER_CELL).clamp(1, 256) as usize
}
/// How deep the skirts of a tile hang, in shares of its width
const SKIRT: f32 = 0.05;
/// How far the skirts lean out under the next tiles, in shares of the tile's width: seen from
/// straight above, they fill the cracks between tiles of other zooms, a pixel or so wide
const SKIRT_OUT: f32 = 0.004;

/// The places of the world's square the cap over a pole goes up to, north of its first row of
/// tiles: about a degree of latitude apart from 85° to the pole, as the sphere has them. The
/// south cap goes as far south of the last row.
const CAP: [f64; 6] = [0.03, 0.07, 0.13, 0.22, 0.4, 1.0];

/// The terrain of a tile of the land, in a frame of its own: a grid on the heights of an
/// elevation tile, its own or one of a lower zoom that holds it, with skirts hanging from its
/// edges, as MapLibre's, that hide the cracks along its neighbors of other zooms. Its texture
/// coordinates go from 0 to 1 across the tile, from its north-west corner.
#[derive(Debug, Clone)]
pub struct TileTerrain {
    pub id: TileId,
    /// The elevation tile its heights are from; none, at sea level
    pub dem: Option<TileId>,
    /// Its frame, around its middle: its vertices are meters from there, small enough to draw
    /// anywhere
    pub origin: Local,
    /// Cells of its grid on a side
    pub cells: usize,
    pub mesh: Mesh<TerrainVertex>,
    /// Its lowest and highest points, above the sea
    pub heights: (f32, f32),
}

impl TileTerrain {
    /// The terrain of a tile with `cells` cells on a side
    pub fn new(id: TileId, dem: Option<&Dem>, cells: usize) -> TileTerrain {
        let n = f64::from(1u32 << id.z);
        let size = cells;
        let cells = size as i64;
        // Around its middle: placed on the copy of the world nearest the view by its middle,
        // whole, even the tile of the whole world
        let origin = Local::at_world([(f64::from(id.x) + 0.5) / n, (f64::from(id.y) + 0.5) / n]);
        // The grid with a cell more on each side, for the normals at its edges
        let side = size + 3;
        let mut grid: Vec<Vec3> = Vec::with_capacity(side * side);
        for row in -1..=cells + 1 {
            for col in -1..=cells + 1 {
                let world = [
                    (f64::from(id.x) + col as f64 / cells as f64) / n,
                    (f64::from(id.y) + row as f64 / cells as f64) / n,
                ];
                let height = dem.map_or(0.0, |dem| {
                    let (lat, lon) = crate::geo::mercator_inverse(world[0], world[1]);
                    dem.height_at(lat, lon)
                });
                let [east, north] = origin.from_world(world);
                grid.push([east as f32, north as f32, height]);
            }
        }
        let at = |col: usize, row: usize| grid[(row + 1) * side + col + 1];
        let around = |col: usize, row: usize, dx: i64, dy: i64| {
            grid[(row as i64 + 1 + dy) as usize * side + (col as i64 + 1 + dx) as usize]
        };
        let mut mesh = Mesh::default();
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for row in 0..=size {
            for col in 0..=size {
                let position = at(col, row);
                lo = lo.min(position[2]);
                hi = hi.max(position[2]);
                // From the neighbors on both sides
                let dx = math::sub(around(col, row, 1, 0), around(col, row, -1, 0));
                let dy = math::sub(around(col, row, 0, -1), around(col, row, 0, 1));
                mesh.vertices.push(TerrainVertex {
                    position,
                    normal: math::normalize(math::cross(dx, dy)),
                    uv: [col as f32 / size as f32, row as f32 / size as f32],
                });
            }
        }
        let stride = (size + 1) as u32;
        for row in 0..size as u32 {
            for col in 0..size as u32 {
                let i = row * stride + col;
                let (right, below) = (i + 1, i + stride);
                // Counterclockwise seen from above: rows go south
                mesh.indices
                    .extend([i, below, right, right, below, below + 1]);
            }
        }
        // The edge, all around, then the skirt under each of its points
        let last = size as u32;
        let edge = edge_ring(size);
        let width = math::length(math::sub(at(size, 0), at(0, 0)));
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
        // On the first or the last row, the cap over the pole, as MapLibre's globe has: its
        // edge on to the pole, its texture's edge drawn out over it. Past the world's square,
        // the shaders draw it on the globe only.
        for (on, row, toward) in [(id.y == 0, 0, -1.0), (id.y + 1 == n as u32, size, 1.0)] {
            if !on {
                continue;
            }
            let edge_world = if row == 0 {
                f64::from(id.y) / n
            } else {
                f64::from(id.y + 1) / n
            };
            let first = mesh.vertices.len() as u32;
            for (k, &beyond) in [0.0].iter().chain(CAP.iter()).enumerate() {
                for col in 0..=size {
                    let mut vertex = mesh.vertices[row * (size + 1) + col];
                    if k > 0 {
                        let world_y = edge_world + toward * beyond;
                        vertex.position[1] = origin.from_world([0.0, world_y])[1] as f32;
                    }
                    mesh.vertices.push(vertex);
                }
            }
            for k in 0..CAP.len() as u32 {
                for col in 0..size as u32 {
                    let i = first + k * stride + col;
                    let (right, beyond) = (i + 1, i + stride);
                    // Counterclockwise seen from above, as the grid
                    if row == 0 {
                        mesh.indices
                            .extend([i, right, beyond, right, beyond + 1, beyond]);
                    } else {
                        mesh.indices
                            .extend([i, beyond, right, right, beyond, beyond + 1]);
                    }
                }
            }
        }
        TileTerrain {
            id,
            dem: dem.map(|dem| dem.id),
            origin,
            cells: size,
            mesh,
            heights: (lo, hi),
        }
    }

    /// The height of its surface at a point of the tile, 0 to 1 from its north-west corner, as
    /// its triangles go; past its edges, as at them
    pub fn height_at_uv(&self, u: f32, v: f32) -> f32 {
        let cells = self.cells;
        let stride = cells + 1;
        let (x, y) = (
            (u * cells as f32).clamp(0.0, cells as f32),
            (v * cells as f32).clamp(0.0, cells as f32),
        );
        let (col, row) = ((x as usize).min(cells - 1), (y as usize).min(cells - 1));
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
        let cells = self.cells;
        let stride = cells + 1;
        let mut moved = vec![0.0f32; stride * stride];
        for (side, height) in sides.iter().enumerate() {
            let Some(height) = height else {
                continue;
            };
            for k in 0..=cells {
                let (col, row) = match side {
                    0 => (k, 0),
                    1 => (cells, k),
                    2 => (k, cells),
                    _ => (0, k),
                };
                let i = row * stride + col;
                let to = height(k as f32 / cells as f32);
                moved[i] = to - self.mesh.vertices[i].position[2];
                mesh.vertices[i].position[2] = to;
            }
        }
        // The skirts move with the edge they hang from
        let first = stride * stride;
        for (k, &i) in edge_ring(cells).iter().enumerate() {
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
            cells,
            mesh,
            heights: (lo, hi),
        }
    }
}

/// The points of a grid of `cells` on a side on its edge, all around from its north-west
/// corner, eastward first, back to it
fn edge_ring(cells: usize) -> Vec<u32> {
    let (last, stride) = (cells as u32, (cells + 1) as u32);
    let mut edge: Vec<u32> = Vec::with_capacity(4 * cells + 1);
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

    /// Cells of the tests' terrains
    const CELLS: usize = 32;

    /// A frame where the tests' tiles are
    pub(crate) fn local() -> Local {
        Local::new(45.005, 6.0)
    }

    #[test]
    fn a_tile_of_land_is_a_grid_with_skirts_on_its_heights() {
        let id = TileId {
            z: 14,
            x: 8465,
            y: 5867,
        };
        // Without heights: at sea level
        let flat = TileTerrain::new(id, None, CELLS);
        let grid = (CELLS + 1) * (CELLS + 1);
        assert_eq!(flat.mesh.vertices.len(), grid + 4 * CELLS + 1);
        assert_eq!(flat.mesh.indices.len(), CELLS * CELLS * 6 + 4 * CELLS * 6);
        assert_eq!(flat.heights, (0.0, 0.0));
        assert_eq!(flat.dem, None);
        // Its corners on the tile's, its texture across it from the north-west
        let area = tile_area(id);
        // In another frame, from the tile's
        let local = local();
        let at = |v: TerrainVertex| local.place(&flat.origin).apply(v.position);
        let first = flat.mesh.vertices[0];
        // Its frame around its middle: its corners as far west as east, north as south
        assert_eq!(
            first.position[..2],
            [
                -flat.mesh.vertices[grid - 1].position[0],
                -flat.mesh.vertices[grid - 1].position[1]
            ]
        );
        let north_west = local.position(area.north, area.west, 0.0);
        assert!(math::length(math::sub(at(first), north_west)) < 1e-2);
        assert_eq!(first.uv, [0.0, 0.0]);
        let last = flat.mesh.vertices[grid - 1];
        let south_east = local.position(area.south, area.east, 0.0);
        assert!(math::length(math::sub(at(last), south_east)) < 1e-2);
        assert_eq!(last.uv, [1.0, 1.0]);
        assert!(flat.mesh.vertices[..grid]
            .iter()
            .all(|v| (v.normal[2] - 1.0).abs() < 1e-5));
        // The skirts hang under the edge, and lean out of the tile: under its neighbors
        let skirts = &flat.mesh.vertices[grid..];
        assert!(skirts.iter().all(|v| v.position[2] < 0.0));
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
        let id = TileId {
            z: 14,
            x: 8465,
            y: 5867,
        };
        let flat = TileTerrain::new(id, None, CELLS);
        // Its surface between its points, as its triangles go
        assert_eq!(flat.height_at_uv(0.37, 0.81), 0.0);
        // Its east side on a neighbor sloping from 5 to 25 meters, north to south
        let slope = |t: f32| 5.0 + 20.0 * t;
        let stitched = flat.stitched([None, Some(&slope), None, None]);
        assert_eq!(stitched.id, id);
        assert!((stitched.height_at_uv(1.0, 0.0) - 5.0).abs() < 1e-4);
        assert!((stitched.height_at_uv(1.0, 0.5) - 15.0).abs() < 1e-4);
        assert!((stitched.height_at_uv(1.0, 1.0) - 25.0).abs() < 1e-4);
        // The rest as it was, and the skirts still under the edge
        assert_eq!(stitched.height_at_uv(0.0, 0.5), 0.0);
        assert_eq!(stitched.heights, (0.0, 25.0));
        let grid = (CELLS + 1) * (CELLS + 1);
        let skirts = &stitched.mesh.vertices[grid..];
        for (k, &i) in edge_ring(CELLS).iter().enumerate() {
            assert!(skirts[k].position[2] < stitched.mesh.vertices[i as usize].position[2]);
        }
    }

    #[test]
    fn neighbors_on_the_same_heights_meet_on_their_edge() {
        let local = local();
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
        .map(|id| TileTerrain::new(id, Some(&dem), CELLS));
        assert_eq!(west.dem, Some(dem_id));
        assert!(west.heights.0 < west.heights.1);
        let stride = CELLS + 1;
        for row in 0..=CELLS {
            let a = west.mesh.vertices[row * stride + CELLS];
            let b = east.mesh.vertices[row * stride];
            // In another frame, from each tile's
            let at = |tile: &TileTerrain, p: math::Vec3| local.place(&tile.origin).wide(p);
            let (a_at, b_at) = (at(&west, a.position), at(&east, b.position));
            assert!(math::length(math::between(a_at, b_at)) < 1e-2);
            assert!(math::length(math::sub(a.normal, b.normal)) < 1e-3);
        }
    }
}
