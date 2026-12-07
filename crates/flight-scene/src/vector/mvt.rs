//! Vector tiles in Mapbox's format (MVT), read from their bytes: a tile is layers of features,
//! each a point, lines or polygons in the tile's own grid, with named values. Only what the
//! scene draws is decoded, and nothing is copied before it is asked for: the tile borrows its
//! bytes. Tiles come from servers: bytes that make no sense give no tile, or a feature
//! without geometry, never a panic.
//!
//! The format: <https://github.com/mapbox/vector-tile-spec/tree/master/2.1>

/// A vector tile
#[derive(Debug, Clone, Default)]
pub struct Tile<'a> {
    pub layers: Vec<Layer<'a>>,
}

/// A layer of a tile: what one kind of thing is drawn from, roads or buildings
#[derive(Debug, Clone)]
pub struct Layer<'a> {
    pub name: &'a str,
    /// The side of the tile in the units of its geometry, 4096 for most
    pub extent: u32,
    keys: Vec<&'a str>,
    values: Vec<Value<'a>>,
    pub features: Vec<Feature<'a>>,
}

/// The value of a feature's property
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value<'a> {
    Text(&'a str),
    Number(f64),
    Bool(bool),
}

impl<'a> Value<'a> {
    pub fn text(&self) -> Option<&'a str> {
        match self {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Value::Number(number) => Some(*number),
            _ => None,
        }
    }
}

/// What a feature's geometry is
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Unknown,
    Point,
    Line,
    Polygon,
}

#[derive(Debug, Clone, Copy)]
pub struct Feature<'a> {
    pub kind: Kind,
    /// Pairs of indices into the layer's keys and values
    tags: &'a [u8],
    /// Commands and their coordinates
    geometry: &'a [u8],
}

/// A point in a tile's grid: x to the east and y to the south, from its north-west corner
pub type Point = [f32; 2];

/// A polygon: its outer ring, then the rings of its holes; no ring repeats its first point
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Polygon {
    pub rings: Vec<Vec<Point>>,
}

impl<'a> Tile<'a> {
    /// The tile of some bytes; none if they aren't a tile's
    pub fn parse(bytes: &'a [u8]) -> Option<Tile<'a>> {
        let mut reader = Reader::new(bytes);
        let mut layers = Vec::new();
        while let Some((field, wire)) = reader.key()? {
            match (field, wire) {
                (3, LENGTH) => layers.push(Layer::parse(reader.bytes()?)?),
                _ => reader.skip(wire)?,
            }
        }
        Some(Tile { layers })
    }

    pub fn layer(&self, name: &str) -> Option<&Layer<'a>> {
        self.layers.iter().find(|layer| layer.name == name)
    }
}

impl<'a> Layer<'a> {
    fn parse(bytes: &'a [u8]) -> Option<Layer<'a>> {
        let mut reader = Reader::new(bytes);
        let mut layer = Layer {
            name: "",
            extent: 4096,
            keys: Vec::new(),
            values: Vec::new(),
            features: Vec::new(),
        };
        while let Some((field, wire)) = reader.key()? {
            match (field, wire) {
                (1, LENGTH) => layer.name = std::str::from_utf8(reader.bytes()?).ok()?,
                (2, LENGTH) => layer.features.push(Feature::parse(reader.bytes()?)?),
                (3, LENGTH) => layer.keys.push(std::str::from_utf8(reader.bytes()?).ok()?),
                (4, LENGTH) => layer.values.push(Value::parse(reader.bytes()?)?),
                (5, VARINT) => layer.extent = reader.varint()?.clamp(1, 1 << 20) as u32,
                _ => reader.skip(wire)?,
            }
        }
        Some(layer)
    }

    /// The index of a property's name in the layer, to ask its features for it; none when no
    /// feature has it
    pub fn key(&self, name: &str) -> Option<u32> {
        self.keys
            .iter()
            .position(|key| *key == name)
            .map(|i| i as u32)
    }
}

impl<'a> Value<'a> {
    fn parse(bytes: &'a [u8]) -> Option<Value<'a>> {
        let mut reader = Reader::new(bytes);
        // A value without any field is an empty text
        let mut value = Value::Text("");
        while let Some((field, wire)) = reader.key()? {
            value = match (field, wire) {
                (1, LENGTH) => Value::Text(std::str::from_utf8(reader.bytes()?).ok()?),
                (2, FIXED32) => Value::Number(f64::from(f32::from_le_bytes(reader.fixed()?))),
                (3, FIXED64) => Value::Number(f64::from_le_bytes(reader.fixed()?)),
                (4, VARINT) => Value::Number(reader.varint()? as i64 as f64),
                (5, VARINT) => Value::Number(reader.varint()? as f64),
                (6, VARINT) => Value::Number(zigzag(reader.varint()?) as f64),
                (7, VARINT) => Value::Bool(reader.varint()? != 0),
                _ => {
                    reader.skip(wire)?;
                    value
                }
            };
        }
        Some(value)
    }
}

impl<'a> Feature<'a> {
    fn parse(bytes: &'a [u8]) -> Option<Feature<'a>> {
        let mut reader = Reader::new(bytes);
        let mut feature = Feature {
            kind: Kind::Unknown,
            tags: &[],
            geometry: &[],
        };
        while let Some((field, wire)) = reader.key()? {
            match (field, wire) {
                (2, LENGTH) => feature.tags = reader.bytes()?,
                (3, VARINT) => {
                    feature.kind = match reader.varint()? {
                        1 => Kind::Point,
                        2 => Kind::Line,
                        3 => Kind::Polygon,
                        _ => Kind::Unknown,
                    }
                }
                (4, LENGTH) => feature.geometry = reader.bytes()?,
                _ => reader.skip(wire)?,
            }
        }
        Some(feature)
    }

    /// The value of a property, by the index [`Layer::key`] gives for its name
    pub fn get(&self, layer: &Layer<'a>, key: Option<u32>) -> Option<Value<'a>> {
        let key = u64::from(key?);
        let mut reader = Reader::new(self.tags);
        while let (Some(k), Some(v)) = (reader.varint(), reader.varint()) {
            if k == key {
                return layer.values.get(usize::try_from(v).ok()?).copied();
            }
        }
        None
    }

    /// The text of a property; none without it, or when it is something else
    pub fn text(&self, layer: &Layer<'a>, key: Option<u32>) -> Option<&'a str> {
        self.get(layer, key)?.text()
    }

    /// The number of a property; none without it, or when it is something else
    pub fn number(&self, layer: &Layer<'a>, key: Option<u32>) -> Option<f64> {
        self.get(layer, key)?.number()
    }

    /// The paths of its geometry: the points of a point feature each alone, the lines of a line
    /// feature, the rings of a polygon feature without their first point repeated
    pub fn paths(&self) -> Vec<Vec<Point>> {
        const MOVE_TO: u64 = 1;
        const LINE_TO: u64 = 2;
        const CLOSE: u64 = 7;
        let mut reader = Reader::new(self.geometry);
        let mut paths: Vec<Vec<Point>> = Vec::new();
        let (mut x, mut y) = (0i64, 0i64);
        while let Some(command) = reader.varint() {
            let (id, count) = (command & 7, command >> 3);
            match id {
                MOVE_TO | LINE_TO => {
                    // Two numbers each, of a byte at least: a count the bytes can't hold is junk
                    if count > reader.left() as u64 / 2 {
                        return paths;
                    }
                    for _ in 0..count {
                        let (Some(dx), Some(dy)) = (reader.varint(), reader.varint()) else {
                            return paths;
                        };
                        x = x.wrapping_add(zigzag(dx));
                        y = y.wrapping_add(zigzag(dy));
                        if id == MOVE_TO || paths.is_empty() {
                            paths.push(Vec::new());
                        }
                        if let Some(path) = paths.last_mut() {
                            path.push([x as f32, y as f32]);
                        }
                    }
                }
                CLOSE => {}
                _ => return paths,
            }
        }
        paths
    }

    /// Its polygons, when it is one: each outer ring with the holes that follow it. A ring is
    /// an outer one when it turns clockwise on the screen, y down, and a hole the other way.
    pub fn polygons(&self) -> Vec<Polygon> {
        if self.kind != Kind::Polygon {
            return Vec::new();
        }
        let mut polygons: Vec<Polygon> = Vec::new();
        for ring in self.paths() {
            if ring.len() < 3 {
                continue;
            }
            let area = signed_area(&ring);
            if area == 0.0 {
                continue;
            }
            match polygons.last_mut() {
                Some(polygon) if area < 0.0 => polygon.rings.push(ring),
                // A hole before any outer ring is taken as one
                _ => polygons.push(Polygon { rings: vec![ring] }),
            }
        }
        polygons
    }
}

/// Twice the area of a ring, positive when it turns clockwise with y down
pub fn signed_area(ring: &[Point]) -> f32 {
    (0..ring.len())
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum()
}

fn zigzag(value: u64) -> i64 {
    ((value >> 1) as i64) ^ -((value & 1) as i64)
}

const VARINT: u8 = 0;
const FIXED64: u8 = 1;
const LENGTH: u8 = 2;
const FIXED32: u8 = 5;

/// Reads the fields of a protobuf message
struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Reader { bytes }
    }

    fn left(&self) -> usize {
        self.bytes.len()
    }

    fn varint(&mut self) -> Option<u64> {
        let mut value = 0u64;
        for (index, &byte) in self.bytes.iter().enumerate().take(10) {
            value |= u64::from(byte & 0x7f) << (7 * index);
            if byte & 0x80 == 0 {
                self.bytes = &self.bytes[index + 1..];
                return Some(value);
            }
        }
        None
    }

    /// The number and the wire type of the next field: `Some(None)` at the end of the message,
    /// none when its bytes make no sense
    fn key(&mut self) -> Option<Option<(u64, u8)>> {
        if self.bytes.is_empty() {
            return Some(None);
        }
        let key = self.varint()?;
        Some(Some((key >> 3, (key & 7) as u8)))
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.bytes.split_at_checked(count)?;
        self.bytes = rest;
        Some(taken)
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let length = usize::try_from(self.varint()?).ok()?;
        self.take(length)
    }

    fn fixed<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn skip(&mut self, wire: u8) -> Option<()> {
        match wire {
            VARINT => self.varint().map(|_| ()),
            FIXED64 => self.take(8).map(|_| ()),
            LENGTH => self.bytes().map(|_| ()),
            FIXED32 => self.take(4).map(|_| ()),
            _ => None,
        }
    }
}

/// Tiles written for the tests, here and of what reads tiles
#[cfg(test)]
pub(crate) mod testing {
    fn varint(out: &mut Vec<u8>, mut value: u64) {
        while value >= 0x80 {
            out.push(value as u8 | 0x80);
            value >>= 7;
        }
        out.push(value as u8);
    }

    fn field(out: &mut Vec<u8>, number: u64, bytes: &[u8]) {
        varint(out, number << 3 | 2);
        varint(out, bytes.len() as u64);
        out.extend_from_slice(bytes);
    }

    fn zigzag(value: i64) -> u64 {
        ((value << 1) ^ (value >> 63)) as u64
    }

    pub(crate) enum Tag<'a> {
        Text(&'a str),
        Double(f64),
        Bool(bool),
    }

    /// A feature to write: its kind (1 point, 2 line, 3 polygon), its paths and its properties
    pub(crate) struct Written<'a> {
        pub kind: u64,
        pub paths: Vec<Vec<[i64; 2]>>,
        pub tags: Vec<(&'a str, Tag<'a>)>,
    }

    /// A tile of one layer
    pub(crate) fn tile(name: &str, extent: u64, features: &[Written]) -> Vec<u8> {
        let mut layer = Vec::new();
        field(&mut layer, 1, name.as_bytes());
        let mut keys: Vec<&str> = Vec::new();
        let mut values: Vec<Vec<u8>> = Vec::new();
        for feature in features {
            let mut tags = Vec::new();
            for (key, tag) in &feature.tags {
                let k = keys
                    .iter()
                    .position(|known| known == key)
                    .unwrap_or_else(|| {
                        keys.push(key);
                        keys.len() - 1
                    });
                let mut value = Vec::new();
                match tag {
                    Tag::Text(text) => field(&mut value, 1, text.as_bytes()),
                    Tag::Double(number) => {
                        varint(&mut value, 3 << 3 | 1);
                        value.extend_from_slice(&number.to_le_bytes());
                    }
                    Tag::Bool(flag) => {
                        varint(&mut value, 7 << 3);
                        varint(&mut value, u64::from(*flag));
                    }
                }
                values.push(value);
                varint(&mut tags, k as u64);
                varint(&mut tags, values.len() as u64 - 1);
            }
            let mut geometry = Vec::new();
            let (mut x, mut y) = (0, 0);
            for path in &feature.paths {
                for (index, point) in path.iter().enumerate() {
                    if index == 0 {
                        varint(&mut geometry, 1 << 3 | 1);
                    } else if index == 1 {
                        varint(&mut geometry, (path.len() as u64 - 1) << 3 | 2);
                    }
                    varint(&mut geometry, zigzag(point[0] - x));
                    varint(&mut geometry, zigzag(point[1] - y));
                    (x, y) = (point[0], point[1]);
                }
                if feature.kind == 3 {
                    varint(&mut geometry, 1 << 3 | 7);
                }
            }
            let mut written = Vec::new();
            field(&mut written, 2, &tags);
            varint(&mut written, 3 << 3);
            varint(&mut written, feature.kind);
            field(&mut written, 4, &geometry);
            field(&mut layer, 2, &written);
        }
        for key in keys {
            field(&mut layer, 3, key.as_bytes());
        }
        for value in values {
            field(&mut layer, 4, &value);
        }
        varint(&mut layer, 5 << 3);
        varint(&mut layer, extent);
        // A version, and a field no reader knows
        varint(&mut layer, 15 << 3);
        varint(&mut layer, 2);
        let mut tile = Vec::new();
        field(&mut tile, 3, &layer);
        field(&mut tile, 9, b"unknown");
        tile
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{tile, Tag, Written};
    use super::*;

    fn square(x: i64, y: i64, side: i64, clockwise: bool) -> Vec<[i64; 2]> {
        let mut ring = vec![[x, y], [x + side, y], [x + side, y + side], [x, y + side]];
        if !clockwise {
            ring.reverse();
        }
        ring
    }

    #[test]
    fn a_tile_gives_its_layers_features_and_properties() {
        let bytes = tile(
            "building",
            4096,
            &[
                Written {
                    kind: 3,
                    paths: vec![square(0, 0, 100, true), square(10, 10, 20, false)],
                    tags: vec![
                        ("render_height", Tag::Double(12.5)),
                        ("class", Tag::Text("house")),
                        ("hide_3d", Tag::Bool(true)),
                    ],
                },
                Written {
                    kind: 2,
                    paths: vec![vec![[0, 0], [10, -5], [20, 0]], vec![[50, 50], [60, 60]]],
                    tags: vec![("class", Tag::Text("path"))],
                },
            ],
        );
        let tile = Tile::parse(&bytes).unwrap();
        assert!(tile.layer("water").is_none());
        let layer = tile.layer("building").unwrap();
        assert_eq!((layer.extent, layer.features.len()), (4096, 2));
        let (height, class) = (layer.key("render_height"), layer.key("class"));
        let building = &layer.features[0];
        assert_eq!(building.kind, Kind::Polygon);
        assert_eq!(building.number(layer, height), Some(12.5));
        assert_eq!(building.text(layer, class), Some("house"));
        assert_eq!(
            building.get(layer, layer.key("hide_3d")),
            Some(Value::Bool(true))
        );
        assert_eq!(building.get(layer, layer.key("name")), None);
        // One polygon, with its hole
        let polygons = building.polygons();
        assert_eq!(polygons.len(), 1);
        assert_eq!(polygons[0].rings.len(), 2);
        assert_eq!(polygons[0].rings[0][2], [100.0, 100.0]);
        assert_eq!(polygons[0].rings[1].len(), 4);
        let path = &layer.features[1];
        assert_eq!(path.kind, Kind::Line);
        assert_eq!(path.text(layer, class), Some("path"));
        assert_eq!(path.number(layer, height), None);
        assert_eq!(
            path.paths(),
            vec![
                vec![[0.0, 0.0], [10.0, -5.0], [20.0, 0.0]],
                vec![[50.0, 50.0], [60.0, 60.0]]
            ]
        );
        assert!(path.polygons().is_empty());
    }

    #[test]
    fn two_outer_rings_are_two_polygons() {
        let bytes = tile(
            "water",
            4096,
            &[Written {
                kind: 3,
                paths: vec![
                    square(0, 0, 10, true),
                    square(2, 2, 2, false),
                    square(50, 50, 10, true),
                ],
                tags: vec![],
            }],
        );
        let tile = Tile::parse(&bytes).unwrap();
        let polygons = tile.layers[0].features[0].polygons();
        assert_eq!(polygons.len(), 2);
        assert_eq!((polygons[0].rings.len(), polygons[1].rings.len()), (2, 1));
    }

    #[test]
    fn junk_is_no_tile_and_never_panics() {
        assert!(Tile::parse(b"\x1f\x8b\x08 gzip, not a tile").is_none());
        assert!(Tile::parse(&[0x1a, 0xff, 0xff, 0xff, 0xff, 0x0f]).is_none());
        assert!(Tile::parse(&[]).unwrap().layers.is_empty());
        let bytes = tile(
            "road",
            4096,
            &[Written {
                kind: 2,
                paths: vec![vec![[0, 0], [10, 10], [20, 5]]],
                tags: vec![("class", Tag::Text("minor"))],
            }],
        );
        // Every tile cut short, and every byte of it changed: a tile or none, no panic
        for end in 0..bytes.len() {
            if let Some(tile) = Tile::parse(&bytes[..end]) {
                for layer in &tile.layers {
                    for feature in &layer.features {
                        feature.paths();
                        feature.get(layer, Some(0));
                    }
                }
            }
        }
        for index in 0..bytes.len() {
            for change in [0x01, 0x80, 0xff] {
                let mut changed = bytes.clone();
                changed[index] ^= change;
                if let Some(tile) = Tile::parse(&changed) {
                    for layer in &tile.layers {
                        for feature in &layer.features {
                            feature.paths();
                            feature.polygons();
                            feature.get(layer, Some(0));
                        }
                    }
                }
            }
        }
        // A command that announces more points than its bytes hold
        let feature = Feature {
            kind: Kind::Line,
            tags: &[],
            geometry: &[0xf9, 0xff, 0xff, 0xff, 0x0f, 2, 2],
        };
        assert!(feature.paths().is_empty());
    }
}
