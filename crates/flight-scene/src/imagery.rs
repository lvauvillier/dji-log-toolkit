//! Aerial imagery of the area: its tiles combined into one image, draped on the terrain.

use crate::geo::{mercator, Area, TileId};

/// Tiles of one zoom side by side, in RGBA
#[derive(Debug, Clone)]
pub struct Imagery {
    pub z: u8,
    /// The column and the row of the north-west tile
    pub x0: u32,
    pub y0: u32,
    /// Pixels on a side of a tile
    pub tile_size: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Imagery {
    /// The tiles that cover the area at zoom `z`, given as encoded images (JPEG, PNG, WebP):
    /// those that fail to decode or have another size than the first stay black
    pub fn mosaic(area: Area, z: u8, tiles: &[(TileId, Vec<u8>)]) -> Option<Imagery> {
        let (x0, y0, x1, y1) = area.tile_range(z);
        let decoded: Vec<(TileId, image::RgbaImage)> = tiles
            .iter()
            .filter_map(|(id, bytes)| {
                let image = image::load_from_memory(bytes).ok()?.to_rgba8();
                Some((*id, image))
            })
            .collect();
        let tile_size = decoded.first()?.1.width();
        let width = (x1 - x0 + 1) * tile_size;
        let height = (y1 - y0 + 1) * tile_size;
        let mut rgba = vec![0u8; (width * height * 4) as usize];
        for (id, image) in &decoded {
            if image.width() != tile_size
                || image.height() != tile_size
                || id.z != z
                || !(x0..=x1).contains(&id.x)
                || !(y0..=y1).contains(&id.y)
            {
                continue;
            }
            let (left, top) = ((id.x - x0) * tile_size, (id.y - y0) * tile_size);
            let row_bytes = (tile_size * 4) as usize;
            for row in 0..tile_size {
                let from = (row * tile_size * 4) as usize;
                let to = (((top + row) * width + left) * 4) as usize;
                rgba[to..to + row_bytes].copy_from_slice(&image.as_raw()[from..from + row_bytes]);
            }
        }
        Some(Imagery {
            z,
            x0,
            y0,
            tile_size,
            width,
            height,
            rgba,
        })
    }

    /// Where a position is in the image, from 0 to 1 from the north-west corner
    pub fn uv(&self, lat: f64, lon: f64) -> [f32; 2] {
        let (x, y) = mercator(lat, lon);
        let n = f64::from(1u32 << self.z);
        let columns = f64::from(self.width / self.tile_size);
        let rows = f64::from(self.height / self.tile_size);
        [
            ((x * n - f64::from(self.x0)) / columns) as f32,
            ((y * n - f64::from(self.y0)) / rows) as f32,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(size: u32, color: [u8; 3]) -> Vec<u8> {
        let image = image::RgbImage::from_pixel(size, size, image::Rgb(color));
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
    fn tiles_are_put_side_by_side() {
        let area = Area {
            south: 45.0,
            west: 6.0,
            north: 45.01,
            east: 6.01,
        };
        let z = 15;
        let ids = area.tiles(z);
        let (x0, y0, x1, y1) = area.tile_range(z);
        let tiles: Vec<_> = ids
            .iter()
            .enumerate()
            .map(|(i, &id)| (id, tile(4, [i as u8 * 10, 0, 0])))
            .collect();
        let imagery = Imagery::mosaic(area, z, &tiles).unwrap();
        assert_eq!(imagery.width, (x1 - x0 + 1) * 4);
        assert_eq!(imagery.height, (y1 - y0 + 1) * 4);
        // The last tile in the south-east corner
        let last = imagery.rgba.len() - 4;
        assert_eq!(imagery.rgba[last], (ids.len() as u8 - 1) * 10);
        assert_eq!(imagery.rgba[last + 3], 255);
        let [u, v] = imagery.uv(area.north, area.west);
        assert!((0.0..0.5).contains(&u) && (0.0..0.5).contains(&v));
        let [u, v] = imagery.uv(area.south, area.east);
        assert!((0.5..=1.0).contains(&u) && (0.5..=1.0).contains(&v));
        assert!(Imagery::mosaic(area, z, &[(ids[0], b"junk".to_vec())]).is_none());
    }
}
