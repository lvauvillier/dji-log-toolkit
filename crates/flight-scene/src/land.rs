//! The tiles of land drawn around the camera and kept along the track. As MapLibre's, they
//! share one grid, laid on each tile's elevation in the terrain's shader: a tile is only its
//! place and the elevation tile its heights are read from. Its heights are read here alike, for
//! what stands on the land as it is drawn. Heights are meters above the sea.

use std::sync::Arc;

use crate::geo::{Local, TileId};
use crate::mesh::Mesh;
use crate::terrain::Dem;

/// A point of the grid of the tiles: its place across the tile from its north-west corner, 0 to
/// 1, whether it hangs in a skirt, and how far past the world's square it is in a cap over a
/// pole, north positive, in shares of the square
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GridVertex {
    pub uv: [f32; 2],
    pub skirt: f32,
    pub beyond: f32,
}

/// Pixels of a tile's skin a cell of its terrain covers on a side, as MapLibre's 128 cells for
/// a tile of 512 pixels: the relief as sharp whatever the size of the tiles drawn
pub const PIXELS_PER_CELL: u32 = 4;

/// Cells of a tile's terrain on a side, for tiles of `tile_size` pixels
pub fn cells_for(tile_size: u32) -> usize {
    (tile_size / PIXELS_PER_CELL).clamp(1, 256) as usize
}
/// How deep the skirts of a tile hang, in shares of its width
const SKIRT: f64 = 0.05;
/// How far the skirts lean out under the next tiles, in shares of the tile's width: seen from
/// straight above, they fill the cracks between tiles of other zooms, a pixel or so wide
const SKIRT_OUT: f64 = 0.004;

/// The places of the world's square the cap over a pole goes up to, north of its first row of
/// tiles: about a degree of latitude apart from 85° to the pole, as the sphere has them. The
/// south cap goes as far south of the last row.
const CAP: [f32; 6] = [0.03, 0.07, 0.13, 0.22, 0.4, 1.0];

/// The grid of the tiles, `cells` on a side, with skirts hanging from its edges that hide the
/// cracks along neighbors of other zooms or elevations, as MapLibre's; for the first or the last
/// row of tiles, the cap over the pole north or south of it, its texture's edge drawn out over
/// it (past the world's square, the shaders draw it on the globe only)
pub fn grid(cells: usize, north_cap: bool, south_cap: bool) -> Mesh<GridVertex> {
    let mut mesh = Mesh::default();
    let at = |col: usize, row: usize| [col as f32 / cells as f32, row as f32 / cells as f32];
    for row in 0..=cells {
        for col in 0..=cells {
            mesh.vertices.push(GridVertex {
                uv: at(col, row),
                skirt: 0.0,
                beyond: 0.0,
            });
        }
    }
    let stride = (cells + 1) as u32;
    for row in 0..cells as u32 {
        for col in 0..cells as u32 {
            let i = row * stride + col;
            let (right, below) = (i + 1, i + stride);
            // Counterclockwise seen from above: rows go south
            mesh.indices
                .extend([i, below, right, right, below, below + 1]);
        }
    }
    // The edge, all around, then the skirt under each of its points
    let edge = edge_ring(cells);
    let first = mesh.vertices.len() as u32;
    for &i in &edge {
        mesh.vertices.push(GridVertex {
            skirt: 1.0,
            ..mesh.vertices[i as usize]
        });
    }
    for (k, pair) in edge.windows(2).enumerate() {
        let (a, b) = (pair[0], pair[1]);
        let (a_low, b_low) = (first + k as u32, first + k as u32 + 1);
        mesh.indices.extend([a, a_low, b, b, a_low, b_low]);
    }
    for (on, row, toward) in [(north_cap, 0, 1.0), (south_cap, cells, -1.0)] {
        if !on {
            continue;
        }
        let first = mesh.vertices.len() as u32;
        for beyond in std::iter::once(0.0).chain(CAP) {
            for col in 0..=cells {
                mesh.vertices.push(GridVertex {
                    uv: at(col, row),
                    skirt: 0.0,
                    beyond: toward * beyond,
                });
            }
        }
        for k in 0..CAP.len() as u32 {
            for col in 0..cells as u32 {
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
    mesh
}

/// The terrain of a tile of the land: where it is, and the elevation tile its heights are read
/// from, its own or one of a lower zoom that holds it
#[derive(Debug, Clone)]
pub struct TileTerrain {
    pub id: TileId,
    /// The elevation tile its heights are from; none, at sea level
    pub dem: Option<Arc<Dem>>,
    /// Its frame, around its middle: its points are meters from there, small enough to draw
    /// anywhere
    pub origin: Local,
    /// Cells of its grid on a side
    pub cells: usize,
    /// Its lowest and highest points, above the sea
    pub heights: (f32, f32),
}

impl TileTerrain {
    /// The terrain of a tile with `cells` cells on a side
    pub fn new(id: TileId, dem: Option<Arc<Dem>>, cells: usize) -> TileTerrain {
        let n = f64::from(1u32 << id.z);
        // Around its middle: placed on the copy of the world nearest the view by its middle,
        // whole, even the tile of the whole world
        let origin = Local::at_world([(f64::from(id.x) + 0.5) / n, (f64::from(id.y) + 0.5) / n]);
        let area = [
            f64::from(id.x) / n,
            f64::from(id.y) / n,
            f64::from(id.x + 1) / n,
            f64::from(id.y + 1) / n,
        ];
        let heights = dem.as_ref().map_or((0.0, 0.0), |dem| dem.range(area));
        TileTerrain {
            id,
            dem,
            origin,
            cells,
            heights,
        }
    }

    /// Its width and height, in meters of its frame
    pub fn width(&self) -> f64 {
        self.origin.meters() / f64::from(1u32 << self.id.z)
    }

    /// How deep its skirts hang and how far they lean out, in meters
    pub fn skirt(&self) -> (f64, f64) {
        let width = self.width();
        (width * SKIRT + 1.0, width * SKIRT_OUT)
    }

    /// Where it is on its elevation tile: the place of its north-west corner and its width, in
    /// shares of the elevation tile
    pub fn on_dem(&self) -> [f64; 3] {
        let Some(dem) = &self.dem else {
            return [0.0, 0.0, 1.0];
        };
        let scale = 1.0 / f64::from(1u32 << (self.id.z - dem.id.z));
        [
            f64::from(self.id.x) * scale - f64::from(dem.id.x),
            f64::from(self.id.y) * scale - f64::from(dem.id.y),
            scale,
        ]
    }

    /// Whether it has the cap over the north pole, and over the south one
    pub fn caps(&self) -> (bool, bool) {
        (self.id.y == 0, self.id.y + 1 == 1u32 << self.id.z)
    }

    /// The height of a point of its grid
    fn point(&self, col: usize, row: usize) -> f32 {
        let Some(dem) = &self.dem else {
            return 0.0;
        };
        let n = f64::from(1u32 << self.id.z);
        let cells = self.cells as f64;
        dem.height_at_world([
            (f64::from(self.id.x) + col as f64 / cells) / n,
            (f64::from(self.id.y) + row as f64 / cells) / n,
        ])
    }

    /// The height of its surface at a point of the tile, 0 to 1 from its north-west corner, as
    /// its triangles go; past its edges, as at them
    pub fn height_at_uv(&self, u: f32, v: f32) -> f32 {
        let cells = self.cells;
        let (x, y) = (
            (u * cells as f32).clamp(0.0, cells as f32),
            (v * cells as f32).clamp(0.0, cells as f32),
        );
        let (col, row) = ((x as usize).min(cells - 1), (y as usize).min(cells - 1));
        let (fx, fy) = (x - col as f32, y - row as f32);
        let z = |c: usize, r: usize| self.point(c, r);
        // Each cell is cut from its north-east corner to its south-west one
        if fx + fy <= 1.0 {
            let (nw, ne, sw) = (z(col, row), z(col + 1, row), z(col, row + 1));
            nw + fx * (ne - nw) + fy * (sw - nw)
        } else {
            let (ne, sw, se) = (z(col + 1, row), z(col, row + 1), z(col + 1, row + 1));
            se + (1.0 - fx) * (sw - se) + (1.0 - fy) * (ne - se)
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

    /// Cells of the tests' terrains
    const CELLS: usize = 32;

    /// A frame where the tests' tiles are
    pub(crate) fn local() -> Local {
        Local::new(45.005, 6.0)
    }

    /// An elevation tile of 4 pixels on a side whose heights rise to the south-east
    fn sloping(id: TileId) -> Arc<Dem> {
        let size = 4u32;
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
        Arc::new(Dem::decode(id, &bytes).unwrap())
    }

    #[test]
    fn the_grid_has_skirts_under_its_edge_and_caps_over_the_poles() {
        let grid_points = (CELLS + 1) * (CELLS + 1);
        let plain = grid(CELLS, false, false);
        assert_eq!(plain.vertices.len(), grid_points + 4 * CELLS + 1);
        assert_eq!(plain.indices.len(), CELLS * CELLS * 6 + 4 * CELLS * 6);
        assert_eq!(plain.vertices[0].uv, [0.0, 0.0]);
        assert_eq!(plain.vertices[grid_points - 1].uv, [1.0, 1.0]);
        // The skirts on the edge
        let skirts = &plain.vertices[grid_points..];
        assert!(skirts.iter().all(|v| v.skirt == 1.0));
        assert!(skirts
            .iter()
            .all(|v| v.uv.iter().any(|&t| t == 0.0 || t == 1.0)));
        // The cap over the north pole, past the square northward, on the first row
        let capped = grid(CELLS, true, false);
        let cap = &capped.vertices[plain.vertices.len()..];
        assert_eq!(cap.len(), (CAP.len() + 1) * (CELLS + 1));
        assert!(cap.iter().all(|v| v.uv[1] == 0.0 && v.beyond >= 0.0));
        assert_eq!(cap.last().unwrap().beyond, 1.0);
        let south = grid(CELLS, false, true);
        assert!(south.vertices[plain.vertices.len()..]
            .iter()
            .all(|v| v.uv[1] == 1.0 && v.beyond <= 0.0));
    }

    #[test]
    fn a_tile_of_land_is_where_its_tile_is_on_its_heights() {
        let id = TileId {
            z: 14,
            x: 8465,
            y: 5867,
        };
        // Without heights: at sea level
        let flat = TileTerrain::new(id, None, CELLS);
        assert_eq!(flat.heights, (0.0, 0.0));
        assert_eq!(flat.height_at_uv(0.37, 0.81), 0.0);
        assert_eq!(flat.on_dem(), [0.0, 0.0, 1.0]);
        // Its frame around its middle, as wide as the tile
        let area = crate::geo::tile_area(id);
        let local = local();
        let half = flat.width() / 2.0;
        let corner = local
            .place(&flat.origin)
            .apply([-half as f32, half as f32, 0.0]);
        let north_west = local.position(area.north, area.west, 0.0);
        assert!(crate::math::length(crate::math::sub(corner, north_west)) < 1e-2);
        let (depth, out) = flat.skirt();
        assert!(depth > 1.0 && out > 0.0 && out < 20.0);
        assert_eq!(flat.caps(), (false, false));
        // On an elevation tile two zooms up: in its second column and row of four
        let dem_id = TileId {
            z: 12,
            x: 2116,
            y: 1466,
        };
        let dem = sloping(dem_id);
        let id = TileId {
            z: 14,
            x: dem_id.x * 4 + 1,
            y: dem_id.y * 4 + 1,
        };
        let terrain = TileTerrain::new(id, Some(dem.clone()), CELLS);
        assert_eq!(terrain.on_dem(), [0.25, 0.25, 0.25]);
        // Its heights as the elevation's between its pixels, and its range those of the
        // pixels around it
        let n = f64::from(1u32 << 14);
        let middle = [(f64::from(id.x) + 0.5) / n, (f64::from(id.y) + 0.5) / n];
        assert!((terrain.height_at_uv(0.5, 0.5) - dem.height_at_world(middle)).abs() < 1e-3);
        assert_eq!(terrain.heights, (0.0, 400.0));
    }

    #[test]
    fn neighbors_on_the_same_heights_meet_on_their_edge() {
        let dem_id = TileId {
            z: 12,
            x: 2116,
            y: 1466,
        };
        let dem = sloping(dem_id);
        let [west, east] = [1, 2].map(|column| {
            let id = TileId {
                z: 14,
                x: dem_id.x * 4 + column,
                y: dem_id.y * 4 + 1,
            };
            TileTerrain::new(id, Some(dem.clone()), CELLS)
        });
        for k in 0..=CELLS {
            let v = k as f32 / CELLS as f32;
            assert!((west.height_at_uv(1.0, v) - east.height_at_uv(0.0, v)).abs() < 1e-3);
        }
    }
}
