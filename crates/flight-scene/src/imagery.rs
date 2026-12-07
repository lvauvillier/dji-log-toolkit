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
    /// The image halved again and again, down to one pixel: its mipmaps, made with it, off the
    /// UI thread
    pub mips: Vec<(u32, u32, Vec<u8>)>,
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
        let mips = mips(width, height, &rgba);
        Some(Imagery {
            z,
            x0,
            y0,
            tile_size,
            width,
            height,
            rgba,
            mips,
        })
    }

    /// Where a position is in the image, from 0 to 1 from the north-west corner
    /// The color of the pixel at a position; none out of the image
    pub fn color_at(&self, lat: f64, lon: f64) -> Option<[u8; 3]> {
        let [u, v] = self.uv(lat, lon);
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            return None;
        }
        let (x, y) = (
            (u * self.width as f32) as usize,
            (v * self.height as f32) as usize,
        );
        let i = (y * self.width as usize + x) * 4;
        let p = self.rgba.get(i..i + 3)?;
        Some([p[0], p[1], p[2]])
    }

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

/// The levels under an image, each half the size of the one above, down to one pixel
fn mips(width: u32, height: u32, rgba: &[u8]) -> Vec<(u32, u32, Vec<u8>)> {
    let mut levels: Vec<(u32, u32, Vec<u8>)> = Vec::new();
    let (mut w, mut h) = (width, height);
    while w > 1 || h > 1 {
        let above = levels.last().map_or(rgba, |(_, _, data)| data);
        let level = halve(w, h, above);
        (w, h) = (level.0, level.1);
        levels.push(level);
    }
    levels
}

/// The image at half its size, each pixel the mean of four, in linear light
pub(crate) fn halve(width: u32, height: u32, rgba: &[u8]) -> (u32, u32, Vec<u8>) {
    // From sRGB to linear light, and back from linear light in 4096 steps
    const STEPS: usize = 4096;
    thread_local! {
        static TABLES: (Vec<f32>, Vec<u8>) = (
            (0..256).map(|v| (v as f32 / 255.0).powf(2.2)).collect(),
            (0..STEPS)
                .map(|i| ((i as f32 / (STEPS - 1) as f32).powf(1.0 / 2.2) * 255.0).round() as u8)
                .collect(),
        );
    }
    let (w, h) = ((width / 2).max(1), (height / 2).max(1));
    TABLES.with(|(to_linear, to_srgb)| {
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let rows = [(y * 2).min(height - 1), (y * 2 + 1).min(height - 1)];
            for x in 0..w {
                let cols = [(x * 2).min(width - 1), (x * 2 + 1).min(width - 1)];
                let at = |c: usize, r: u32, k: usize| rgba[(r * width + c as u32) as usize * 4 + k];
                for k in 0..4 {
                    let mut sum = 0.0;
                    for r in rows {
                        for c in cols {
                            let v = at(c as usize, r, k);
                            sum += if k == 3 {
                                f32::from(v) / 255.0
                            } else {
                                to_linear[v as usize]
                            };
                        }
                    }
                    let mean = sum / 4.0;
                    out.push(if k == 3 {
                        (mean * 255.0).round() as u8
                    } else {
                        to_srgb[(mean * (STEPS - 1) as f32).round() as usize]
                    });
                }
            }
        }
        (w, h, out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mipmaps_go_down_to_one_pixel() {
        let levels = mips(2048, 1024, &vec![0; 2048 * 1024 * 4]);
        assert_eq!(levels.len(), 11);
        assert_eq!(levels.last().map(|l| (l.0, l.1)), Some((1, 1)));
        assert_eq!(mips(3, 2, &[0; 24]).len(), 1);
        assert!(mips(1, 1, &[0; 4]).is_empty());
        let (w, h, half) = halve(
            2,
            2,
            &[255, 0, 0, 255, 0, 0, 0, 255, 255, 0, 0, 255, 0, 0, 0, 255],
        );
        assert_eq!((w, h), (1, 1));
        // Half the light of red, brighter than half its value
        assert!(half[0] > 128 && half[3] == 255, "{half:?}");
    }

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
