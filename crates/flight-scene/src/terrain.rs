//! Heights of the land: elevation tiles in Terrarium's encoding, decoded, one by one for the
//! tiles of land around the camera and along the track.

use crate::geo::{mercator, TileId};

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

    /// Meters above sea level of its pixels, row by row from the north
    pub fn heights(&self) -> &[f32] {
        &self.heights
    }

    /// Meters above sea level between the pixels around a position; out of the tile, at its
    /// edge
    pub fn height_at(&self, lat: f64, lon: f64) -> f32 {
        let (x, y) = mercator(lat, lon);
        self.height_at_world([x, y])
    }

    /// The pixel a place of the world's square falls on, in pixels from the tile's north-west
    /// corner, pixel centers at halves: as the terrain's shader reads it
    fn pixel(&self, world: [f64; 2]) -> [f64; 2] {
        let n = f64::from(1u32 << self.id.z);
        let size = f64::from(self.size);
        [
            (world[0] * n - f64::from(self.id.x)) * size - 0.5,
            (world[1] * n - f64::from(self.id.y)) * size - 0.5,
        ]
    }

    /// The lowest and highest of its heights over a part of the world's square, west, north,
    /// east and south: those of the pixels its heights are between
    pub fn range(&self, area: [f64; 4]) -> (f32, f32) {
        let last = f64::from(self.size - 1);
        let [west, north] = self.pixel([area[0], area[1]]);
        let [east, south] = self.pixel([area[2], area[3]]);
        let index = |v: f64, floor: bool| {
            let v = if floor { v.floor() } else { v.ceil() };
            v.clamp(0.0, last) as usize
        };
        let (x0, x1) = (index(west, true), index(east, false));
        let (y0, y1) = (index(north, true), index(south, false));
        let size = self.size as usize;
        (y0..=y1)
            .flat_map(|y| &self.heights[y * size + x0..=y * size + x1])
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &h| {
                (lo.min(h), hi.max(h))
            })
    }

    /// Meters above sea level between the pixels around a place of the world's square; out of
    /// the tile, at its edge
    pub fn height_at_world(&self, world: [f64; 2]) -> f32 {
        let last = f64::from(self.size) - 1.0;
        let [px, py] = self.pixel(world);
        let (px, py) = (px.clamp(0.0, last), py.clamp(0.0, last));
        let (x0, y0) = (px.floor(), py.floor());
        let (x1, y1) = ((x0 + 1.0).min(last), (y0 + 1.0).min(last));
        let (fx, fy) = ((px - x0) as f32, (py - y0) as f32);
        let at = |x: f64, y: f64| self.heights[y as usize * self.size as usize + x as usize];
        let top = at(x0, y0) + (at(x1, y0) - at(x0, y0)) * fx;
        let bottom = at(x0, y1) + (at(x1, y1) - at(x0, y1)) * fx;
        top + (bottom - top) * fy
    }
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
}
