//! Places on the Earth: the area of a flight, the tiles that cover it in Web Mercator, and a flat
//! frame in meters around it, where the scene is built.

use std::f64::consts::PI;

/// Meters, the radius of Web Mercator's sphere
pub const EARTH_RADIUS: f64 = 6_378_137.0;

/// A tile of a slippy map: column `x` and row `y` at zoom `z`, rows from the north
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileId {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

impl TileId {
    /// Its address on a server: `{z}`, `{x}` and `{y}` replaced
    pub fn url(&self, template: &str) -> String {
        template
            .replace("{z}", &self.z.to_string())
            .replace("{x}", &self.x.to_string())
            .replace("{y}", &self.y.to_string())
    }

    /// The tile of the zoom below that holds it; none at zoom 0
    pub fn parent(&self) -> Option<TileId> {
        (self.z > 0).then(|| TileId {
            z: self.z - 1,
            x: self.x / 2,
            y: self.y / 2,
        })
    }

    /// The four tiles of the next zoom it is made of
    pub fn children(&self) -> [TileId; 4] {
        let (z, x, y) = (self.z + 1, self.x * 2, self.y * 2);
        [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| TileId {
            z,
            x: x + dx,
            y: y + dy,
        })
    }
}

/// The box of latitudes and longitudes of a tile
pub fn tile_area(id: TileId) -> Area {
    let n = f64::from(1u32 << id.z);
    let (north, west) = mercator_inverse(f64::from(id.x) / n, f64::from(id.y) / n);
    let (south, east) = mercator_inverse(f64::from(id.x + 1) / n, f64::from(id.y + 1) / n);
    Area {
        south,
        west,
        north,
        east,
    }
}

/// A position on the Web Mercator square of side 1, from the north-west corner
pub fn mercator(lat: f64, lon: f64) -> (f64, f64) {
    let x = (lon + 180.0) / 360.0;
    let lat = lat.clamp(-85.051_128, 85.051_128).to_radians();
    let y = (1.0 - (lat.tan() + 1.0 / lat.cos()).ln() / PI) / 2.0;
    (x, y)
}

/// Latitude and longitude of a position on the Web Mercator square
pub fn mercator_inverse(x: f64, y: f64) -> (f64, f64) {
    let lat = (PI * (1.0 - 2.0 * y)).sinh().atan().to_degrees();
    (lat, x * 360.0 - 180.0)
}

/// A box of latitudes and longitudes, in degrees
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub south: f64,
    pub west: f64,
    pub north: f64,
    pub east: f64,
}

impl Area {
    /// The box of the positions, with room around them: a quarter of its size on each side, at
    /// least `margin` meters, and at least `min_size` meters across
    pub fn around(
        positions: impl IntoIterator<Item = (f64, f64)>,
        margin: f64,
        min_size: f64,
    ) -> Option<Area> {
        let mut area: Option<Area> = None;
        for (lat, lon) in positions {
            if !lat.is_finite() || !lon.is_finite() {
                continue;
            }
            area = Some(match area {
                None => Area {
                    south: lat,
                    west: lon,
                    north: lat,
                    east: lon,
                },
                Some(a) => Area {
                    south: a.south.min(lat),
                    west: a.west.min(lon),
                    north: a.north.max(lat),
                    east: a.east.max(lon),
                },
            });
        }
        let area = area?;
        let (width, height) = area.size();
        let grow = |size: f64| {
            let room = (size / 4.0).max(margin);
            room.max((min_size - size) / 2.0)
        };
        let (center_lat, _) = area.center();
        let meters_per_lon = EARTH_RADIUS * center_lat.to_radians().cos() * PI / 180.0;
        let meters_per_lat = EARTH_RADIUS * PI / 180.0;
        let (dx, dy) = (grow(width) / meters_per_lon, grow(height) / meters_per_lat);
        Some(Area {
            south: (area.south - dy).max(-85.0),
            west: area.west - dx,
            north: (area.north + dy).min(85.0),
            east: area.east + dx,
        })
    }

    pub fn center(&self) -> (f64, f64) {
        (
            (self.south + self.north) / 2.0,
            (self.west + self.east) / 2.0,
        )
    }

    /// Meters from west to east and from south to north, at the middle
    pub fn size(&self) -> (f64, f64) {
        let (lat, _) = self.center();
        let per_degree = EARTH_RADIUS * PI / 180.0;
        (
            (self.east - self.west) * per_degree * lat.to_radians().cos(),
            (self.north - self.south) * per_degree,
        )
    }

    /// The highest zoom, up to `max_zoom`, where the area is at most `pixels` wide and high in
    /// tiles of `tile_size` pixels
    pub fn zoom_for(&self, pixels: f64, tile_size: f64, max_zoom: u8) -> u8 {
        let (x0, y0) = mercator(self.north, self.west);
        let (x1, y1) = mercator(self.south, self.east);
        let side = (x1 - x0).max(y1 - y0).max(1e-12);
        let zoom = (pixels / (side * tile_size)).log2().floor();
        zoom.clamp(0.0, f64::from(max_zoom)) as u8
    }

    /// The tiles that cover the area at a zoom, row by row from the north-west
    pub fn tiles(&self, z: u8) -> Vec<TileId> {
        let (x0, y0, x1, y1) = self.tile_range(z);
        (y0..=y1)
            .flat_map(|y| (x0..=x1).map(move |x| TileId { z, x, y }))
            .collect()
    }

    /// The first and last columns and rows of the tiles that cover the area
    pub fn tile_range(&self, z: u8) -> (u32, u32, u32, u32) {
        let n = f64::from(1u32 << z);
        let last = (1u32 << z) - 1;
        let tile = |v: f64| ((v * n).floor().max(0.0) as u32).min(last);
        let (x0, y0) = mercator(self.north, self.west);
        let (x1, y1) = mercator(self.south, self.east);
        (tile(x0), tile(y0), tile(x1), tile(y1))
    }
}

/// A flat frame around a place: meters to the east and to the north of it. Good to a few
/// centimeters over the tens of kilometers of a flight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Local {
    pub lat: f64,
    pub lon: f64,
    meters_per_lon: f64,
}

impl Local {
    pub fn new(lat: f64, lon: f64) -> Self {
        Local {
            lat,
            lon,
            meters_per_lon: EARTH_RADIUS * lat.to_radians().cos() * PI / 180.0,
        }
    }

    /// Meters east and north of the origin
    pub fn to_local(&self, lat: f64, lon: f64) -> [f64; 2] {
        let meters_per_lat = EARTH_RADIUS * PI / 180.0;
        [
            (lon - self.lon) * self.meters_per_lon,
            (lat - self.lat) * meters_per_lat,
        ]
    }

    /// Latitude and longitude of a point east and north of the origin
    pub fn to_geo(&self, east: f64, north: f64) -> (f64, f64) {
        let meters_per_lat = EARTH_RADIUS * PI / 180.0;
        (
            self.lat + north / meters_per_lat,
            self.lon + east / self.meters_per_lon,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mercator_goes_both_ways() {
        let (x, y) = mercator(45.5, 6.25);
        let (lat, lon) = mercator_inverse(x, y);
        assert!((lat - 45.5).abs() < 1e-9 && (lon - 6.25).abs() < 1e-9);
        assert_eq!(mercator(0.0, 0.0), (0.5, 0.5));
    }

    #[test]
    fn an_area_has_room_around_its_track() {
        let area = Area::around([(45.0, 6.0), (45.001, 6.001)], 150.0, 600.0).unwrap();
        let (width, height) = area.size();
        assert!((599.0..700.0).contains(&width), "{width}");
        assert!((599.0..700.0).contains(&height), "{height}");
        assert!(Area::around([(f64::NAN, 6.0)], 150.0, 600.0).is_none());
        // A long track gets a quarter of its size on each side
        let area = Area::around([(45.0, 6.0), (45.1, 6.0)], 150.0, 600.0).unwrap();
        let (_, height) = area.size();
        assert!((height / 11_120.0 - 1.5).abs() < 0.01, "{height}");
    }

    #[test]
    fn tiles_cover_the_area() {
        let area = Area {
            south: 45.0,
            west: 6.0,
            north: 45.01,
            east: 6.01,
        };
        let z = area.zoom_for(512.0, 256.0, 19);
        let (x0, y0, x1, y1) = area.tile_range(z);
        // At most two tiles across, or the zoom would be lower
        assert!(x1 - x0 <= 2 && y1 - y0 <= 2);
        assert!(area.zoom_for(512.0, 256.0, 12) == 12);
        let tiles = area.tiles(z);
        assert_eq!(tiles.len() as u32, (x1 - x0 + 1) * (y1 - y0 + 1));
        assert_eq!(tiles[0], TileId { z, x: x0, y: y0 });
        assert_eq!(
            TileId { z: 3, x: 4, y: 2 }.url("https://t/{z}/{y}/{x}.png"),
            "https://t/3/2/4.png"
        );
    }

    #[test]
    fn the_local_frame_is_in_meters() {
        let local = Local::new(45.0, 6.0);
        let [east, north] = local.to_local(45.001, 6.001);
        assert!((north - 111.32).abs() < 0.1, "{north}");
        assert!((east - 78.71).abs() < 0.1, "{east}");
        let (lat, lon) = local.to_geo(east, north);
        assert!((lat - 45.001).abs() < 1e-12 && (lon - 6.001).abs() < 1e-12);
    }
}
