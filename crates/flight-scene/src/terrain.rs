//! Heights of the land: elevation tiles in Terrarium's encoding, decoded, one by one for the
//! tiles of land around the camera, or all those of the flight's area sampled on a regular grid.

use std::collections::HashMap;

use crate::geo::{mercator, Area, TileId};

/// Meters above sea level of a pixel in Terrarium's encoding
pub fn terrarium(r: u8, g: u8, b: u8) -> f32 {
    f32::from(r) * 256.0 + f32::from(g) + f32::from(b) / 256.0 - 32768.0
}

/// An elevation tile, decoded: the heights of its pixels
#[derive(Debug, Clone, PartialEq)]
pub struct Dem {
    pub id: TileId,
    /// Pixels on a side
    pub size: u32,
    /// Meters above sea level, row by row from the north
    heights: Vec<f32>,
}

impl Dem {
    /// The tile from its image (PNG or WebP); none if it doesn't decode or isn't square
    pub fn decode(id: TileId, bytes: &[u8]) -> Option<Dem> {
        let image = image::load_from_memory(bytes).ok()?.to_rgb8();
        let size = image.width();
        if size == 0 || image.height() != size {
            return None;
        }
        let heights = image
            .pixels()
            .map(|p| terrarium(p.0[0], p.0[1], p.0[2]))
            .collect();
        Some(Dem { id, size, heights })
    }

    /// Meters above sea level between the pixels around a position; out of the tile, at its
    /// edge
    pub fn height_at(&self, lat: f64, lon: f64) -> f32 {
        let (x, y) = mercator(lat, lon);
        let n = f64::from(1u32 << self.id.z);
        let size = f64::from(self.size);
        let last = size - 1.0;
        // Pixel centers are at half pixels
        let px = ((x * n - f64::from(self.id.x)) * size - 0.5).clamp(0.0, last);
        let py = ((y * n - f64::from(self.id.y)) * size - 0.5).clamp(0.0, last);
        let (x0, y0) = (px.floor(), py.floor());
        let (x1, y1) = ((x0 + 1.0).min(last), (y0 + 1.0).min(last));
        let (fx, fy) = ((px - x0) as f32, (py - y0) as f32);
        let at = |x: f64, y: f64| self.heights[y as usize * self.size as usize + x as usize];
        let top = at(x0, y0) + (at(x1, y0) - at(x0, y0)) * fx;
        let bottom = at(x0, y1) + (at(x1, y1) - at(x0, y1)) * fx;
        top + (bottom - top) * fy
    }
}

/// Elevation tiles of one zoom, decoded
#[derive(Debug, Clone)]
pub struct ElevationTiles {
    pub z: u8,
    /// Pixels on a side
    pub size: u32,
    tiles: HashMap<(u32, u32), Vec<f32>>,
}

impl ElevationTiles {
    pub fn new(z: u8) -> Self {
        ElevationTiles {
            z,
            size: 0,
            tiles: HashMap::new(),
        }
    }

    /// Decodes a tile (PNG or WebP) and keeps it: an error for an image that isn't one, or of
    /// another size than the others
    pub fn add(&mut self, id: TileId, bytes: &[u8]) -> Result<(), String> {
        let image = image::load_from_memory(bytes)
            .map_err(|error| format!("tile {}/{}/{}: {error}", id.z, id.x, id.y))?
            .to_rgb8();
        let (width, height) = image.dimensions();
        if width != height || (self.size != 0 && width != self.size) {
            return Err(format!(
                "tile {}/{}/{}: {width}×{height} pixels",
                id.z, id.x, id.y
            ));
        }
        self.size = width;
        let heights = image
            .pixels()
            .map(|p| terrarium(p.0[0], p.0[1], p.0[2]))
            .collect();
        self.tiles.insert((id.x, id.y), heights);
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    /// Meters above sea level, between the pixels around a position; `None` out of the tiles
    pub fn height_at(&self, lat: f64, lon: f64) -> Option<f32> {
        if self.size == 0 {
            return None;
        }
        let (x, y) = mercator(lat, lon);
        let scale = f64::from(1u32 << self.z) * f64::from(self.size);
        // Pixel centers are at half pixels
        let (px, py) = (x * scale - 0.5, y * scale - 0.5);
        let (x0, y0) = (px.floor(), py.floor());
        let (fx, fy) = ((px - x0) as f32, (py - y0) as f32);
        let pixel = |x: f64, y: f64| -> Option<f32> {
            let size = f64::from(self.size);
            let (tx, ty) = ((x / size).floor(), (y / size).floor());
            if tx < 0.0 || ty < 0.0 {
                return None;
            }
            let tile = self.tiles.get(&(tx as u32, ty as u32))?;
            let (ix, iy) = ((x - tx * size) as usize, (y - ty * size) as usize);
            tile.get(iy * self.size as usize + ix).copied()
        };
        let h00 = pixel(x0, y0);
        let h10 = pixel(x0 + 1.0, y0);
        let h01 = pixel(x0, y0 + 1.0);
        let h11 = pixel(x0 + 1.0, y0 + 1.0);
        // At the edge of the tiles, the pixels there
        let known: Vec<f32> = [h00, h10, h01, h11].into_iter().flatten().collect();
        let fallback = *known.first()?;
        let (h00, h10, h01, h11) = (
            h00.unwrap_or(fallback),
            h10.unwrap_or(fallback),
            h01.unwrap_or(fallback),
            h11.unwrap_or(fallback),
        );
        let top = h00 + (h10 - h00) * fx;
        let bottom = h01 + (h11 - h01) * fx;
        Some(top + (bottom - top) * fy)
    }
}

/// Heights on a regular grid of latitudes and longitudes over an area, row by row from the north
#[derive(Debug, Clone, PartialEq)]
pub struct Heightmap {
    pub area: Area,
    pub cols: usize,
    pub rows: usize,
    /// Meters above sea level
    pub heights: Vec<f32>,
}

impl Heightmap {
    /// The tiles sampled over the area, at most `max_side` points on a side, about as many as the
    /// tiles have pixels there. Points out of the tiles take the mean of the others.
    pub fn sample(tiles: &ElevationTiles, area: Area, max_side: usize) -> Heightmap {
        let (cols, rows) = grid_size(area, max_side);
        let mut heights = Vec::with_capacity(cols * rows);
        for row in 0..rows {
            for col in 0..cols {
                let (lat, lon) = point(area, cols, rows, col, row);
                heights.push(tiles.height_at(lat, lon).unwrap_or(f32::NAN));
            }
        }
        let known: Vec<f32> = heights.iter().copied().filter(|h| h.is_finite()).collect();
        let mean = if known.is_empty() {
            0.0
        } else {
            known.iter().sum::<f32>() / known.len() as f32
        };
        for h in &mut heights {
            if !h.is_finite() {
                *h = mean;
            }
        }
        Heightmap {
            area,
            cols,
            rows,
            heights,
        }
    }

    /// Flat ground at sea level, when there is no elevation
    pub fn flat(area: Area, max_side: usize) -> Heightmap {
        let (cols, rows) = grid_size(area, max_side.min(32));
        Heightmap {
            area,
            cols,
            rows,
            heights: vec![0.0; cols * rows],
        }
    }

    /// The latitude and longitude of a point of the grid
    pub fn point(&self, col: usize, row: usize) -> (f64, f64) {
        point(self.area, self.cols, self.rows, col, row)
    }

    pub fn get(&self, col: usize, row: usize) -> f32 {
        self.heights[row * self.cols + col]
    }

    /// Meters above sea level between the points around a position, at the edge out of the area
    pub fn height_at(&self, lat: f64, lon: f64) -> f32 {
        let a = self.area;
        let fx = ((lon - a.west) / (a.east - a.west)).clamp(0.0, 1.0) * (self.cols - 1) as f64;
        let fy = ((a.north - lat) / (a.north - a.south)).clamp(0.0, 1.0) * (self.rows - 1) as f64;
        let (c0, r0) = (fx.floor() as usize, fy.floor() as usize);
        let (c1, r1) = ((c0 + 1).min(self.cols - 1), (r0 + 1).min(self.rows - 1));
        let (tx, ty) = ((fx - c0 as f64) as f32, (fy - r0 as f64) as f32);
        let top = self.get(c0, r0) + (self.get(c1, r0) - self.get(c0, r0)) * tx;
        let bottom = self.get(c0, r1) + (self.get(c1, r1) - self.get(c0, r1)) * tx;
        top + (bottom - top) * ty
    }

    pub fn lowest(&self) -> f32 {
        self.heights.iter().copied().fold(f32::INFINITY, f32::min)
    }
}

/// Points on each side, as square as the area, at least 2
fn grid_size(area: Area, max_side: usize) -> (usize, usize) {
    let (width, height) = area.size();
    let max_side = max_side.max(2) as f64;
    let (cols, rows) = if width >= height {
        (max_side, (max_side * height / width).ceil())
    } else {
        ((max_side * width / height).ceil(), max_side)
    };
    (cols.max(2.0) as usize, rows.max(2.0) as usize)
}

fn point(area: Area, cols: usize, rows: usize, col: usize, row: usize) -> (f64, f64) {
    let fx = col as f64 / (cols - 1) as f64;
    let fy = row as f64 / (rows - 1) as f64;
    (
        area.north + (area.south - area.north) * fy,
        area.west + (area.east - area.west) * fx,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tile of the given size whose pixels are all at `height`, as PNG
    fn tile(size: u32, height: f32) -> Vec<u8> {
        let v = height + 32768.0;
        let (r, g) = ((v / 256.0).floor() as u8, (v % 256.0).floor() as u8);
        let b = ((v.fract()) * 256.0) as u8;
        let image = image::RgbImage::from_pixel(size, size, image::Rgb([r, g, b]));
        let mut bytes = Vec::new();
        image
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        bytes
    }

    #[test]
    fn an_elevation_tile_gives_heights_between_its_pixels() {
        let id = TileId {
            z: 12,
            x: 2116,
            y: 1466,
        };
        let dem = Dem::decode(id, &tile(4, 321.0)).unwrap();
        assert_eq!(dem.size, 4);
        let area = crate::geo::tile_area(id);
        let (lat, lon) = area.center();
        assert_eq!(dem.height_at(lat, lon), 321.0);
        // Out of the tile, at its edge
        assert_eq!(dem.height_at(area.north + 1.0, area.west - 1.0), 321.0);
        assert!(Dem::decode(id, b"junk").is_none());
        // A slope from west to east, between its pixels
        let dem = Dem {
            id,
            size: 2,
            heights: vec![0.0, 10.0, 0.0, 10.0],
        };
        let mid = |share: f64| dem.height_at(lat, area.west + (area.east - area.west) * share);
        assert_eq!(mid(0.5), 5.0);
        assert_eq!(mid(0.0), 0.0);
        assert_eq!(mid(1.0), 10.0);
    }

    #[test]
    fn terrarium_decodes_meters() {
        assert_eq!(terrarium(128, 0, 0), 0.0);
        assert_eq!(terrarium(128, 100, 128), 100.5);
        assert_eq!(terrarium(127, 255, 0), -1.0);
    }

    #[test]
    fn heights_come_from_the_tiles() {
        let area = Area {
            south: 45.0,
            west: 6.0,
            north: 45.01,
            east: 6.01,
        };
        let z = 12;
        let mut tiles = ElevationTiles::new(z);
        for id in area.tiles(z) {
            tiles.add(id, &tile(16, 1234.5)).unwrap();
        }
        assert!(tiles.add(area.tiles(z)[0], &tile(8, 0.0)).is_err());
        assert!(tiles.add(area.tiles(z)[0], b"not an image").is_err());
        assert_eq!(tiles.height_at(45.005, 6.005), Some(1234.5));
        assert_eq!(tiles.height_at(-45.0, 6.0), None);
        let map = Heightmap::sample(&tiles, area, 16);
        assert_eq!((map.cols, map.rows), (12, 16));
        assert!(map.heights.iter().all(|&h| h == 1234.5));
        assert_eq!(map.height_at(45.005, 6.005), 1234.5);
    }

    #[test]
    fn points_out_of_the_tiles_take_the_mean() {
        let area = Area {
            south: 45.0,
            west: 6.0,
            north: 45.01,
            east: 6.01,
        };
        let map = Heightmap::sample(&ElevationTiles::new(12), area, 8);
        assert!(map.heights.iter().all(|&h| h == 0.0));
        let flat = Heightmap::flat(area, 300);
        assert!(flat.cols <= 32 && flat.rows <= 32);
    }

    #[test]
    fn a_heightmap_interpolates_between_its_points() {
        let area = Area {
            south: 0.0,
            west: 0.0,
            north: 1.0,
            east: 1.0,
        };
        let map = Heightmap {
            area,
            cols: 2,
            rows: 2,
            // North-west, north-east, south-west, south-east
            heights: vec![0.0, 10.0, 20.0, 30.0],
        };
        assert_eq!(map.height_at(1.0, 0.0), 0.0);
        assert_eq!(map.height_at(0.0, 1.0), 30.0);
        assert_eq!(map.height_at(0.5, 0.5), 15.0);
        assert_eq!(map.height_at(5.0, -5.0), 0.0);
        assert_eq!(map.lowest(), 0.0);
    }
}
