//! How the map is painted: what each feature of a tile in OpenMapTiles' schema is drawn as, in
//! which order, in which color and how wide. A quiet map, in a light and a dark palette, so that
//! the track stands out on it; written here rather than read from a style sheet, as the scene
//! draws one map only.

use super::mvt::{Feature, Kind, Layer};

/// What a feature is painted as. Their order is the order they are drawn in, the first under
/// the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Paint {
    Residential,
    Industrial,
    Institution,
    Farmland,
    Park,
    Wood,
    Wetland,
    Sand,
    Ice,
    Apron,
    Water,
    Stream,
    River,
    RunwayArea,
    Pedestrian,
    Pier,
    Building,
    Runway,
    Taxiway,
    PierLine,
    TunnelMinor,
    TunnelMajor,
    ServiceCasing,
    MinorCasing,
    MajorCasing,
    MotorwayCasing,
    Track,
    Path,
    Service,
    Minor,
    Major,
    Motorway,
    RailCasing,
    Rail,
    Region,
    Country,
}

impl Paint {
    pub const COUNT: usize = Paint::Country as usize + 1;

    pub const ALL: [Paint; Paint::COUNT] = [
        Paint::Residential,
        Paint::Industrial,
        Paint::Institution,
        Paint::Farmland,
        Paint::Park,
        Paint::Wood,
        Paint::Wetland,
        Paint::Sand,
        Paint::Ice,
        Paint::Apron,
        Paint::Water,
        Paint::Stream,
        Paint::River,
        Paint::RunwayArea,
        Paint::Pedestrian,
        Paint::Pier,
        Paint::Building,
        Paint::Runway,
        Paint::Taxiway,
        Paint::PierLine,
        Paint::TunnelMinor,
        Paint::TunnelMajor,
        Paint::ServiceCasing,
        Paint::MinorCasing,
        Paint::MajorCasing,
        Paint::MotorwayCasing,
        Paint::Track,
        Paint::Path,
        Paint::Service,
        Paint::Minor,
        Paint::Major,
        Paint::Motorway,
        Paint::RailCasing,
        Paint::Rail,
        Paint::Region,
        Paint::Country,
    ];

    /// Whether it fills polygons; else it strokes lines
    pub fn fills(self) -> bool {
        matches!(
            self,
            Paint::Residential
                | Paint::Industrial
                | Paint::Institution
                | Paint::Farmland
                | Paint::Park
                | Paint::Wood
                | Paint::Wetland
                | Paint::Sand
                | Paint::Ice
                | Paint::Apron
                | Paint::Water
                | Paint::RunwayArea
                | Paint::Pedestrian
                | Paint::Pier
                | Paint::Building
        )
    }

    /// The edge drawn under a road, wider than it, so that roads read on any land
    fn casing(self) -> Option<Paint> {
        match self {
            Paint::Service => Some(Paint::ServiceCasing),
            Paint::Minor => Some(Paint::MinorCasing),
            Paint::Major => Some(Paint::MajorCasing),
            Paint::Motorway => Some(Paint::MotorwayCasing),
            Paint::Rail => Some(Paint::RailCasing),
            _ => None,
        }
    }
}

/// The paints of a feature of a layer: its own, and its casing under it when it has one. None
/// for what the map leaves out.
pub fn paints(layer: &Layer, keys: &Keys, feature: &Feature) -> (Option<Paint>, Option<Paint>) {
    let paint = paint(layer, keys, feature);
    (paint, paint.and_then(Paint::casing))
}

/// The properties the map reads in a layer, found once per layer
#[derive(Debug, Clone, Copy)]
pub struct Keys {
    class: Option<u32>,
    brunnel: Option<u32>,
    ramp: Option<u32>,
    admin_level: Option<u32>,
    maritime: Option<u32>,
}

impl Keys {
    pub fn of(layer: &Layer) -> Keys {
        Keys {
            class: layer.key("class"),
            brunnel: layer.key("brunnel"),
            ramp: layer.key("ramp"),
            admin_level: layer.key("admin_level"),
            maritime: layer.key("maritime"),
        }
    }
}

fn paint(layer: &Layer, keys: &Keys, feature: &Feature) -> Option<Paint> {
    let class = feature.text(layer, keys.class).unwrap_or("");
    let polygon = feature.kind == Kind::Polygon;
    let line = feature.kind == Kind::Line;
    match layer.name {
        "water" if polygon => Some(Paint::Water),
        "waterway" if line => {
            if feature.text(layer, keys.brunnel) == Some("tunnel") {
                return None;
            }
            match class {
                "river" | "canal" => Some(Paint::River),
                _ => Some(Paint::Stream),
            }
        }
        "landcover" if polygon => match class {
            "wood" => Some(Paint::Wood),
            "grass" => Some(Paint::Park),
            "farmland" => Some(Paint::Farmland),
            "sand" => Some(Paint::Sand),
            "ice" => Some(Paint::Ice),
            "wetland" => Some(Paint::Wetland),
            _ => None,
        },
        "landuse" if polygon => match class {
            "residential" | "suburb" | "neighbourhood" => Some(Paint::Residential),
            "industrial" | "commercial" | "retail" | "railway" | "quarry" | "military"
            | "garages" => Some(Paint::Industrial),
            "school" | "university" | "college" | "kindergarten" | "hospital" => {
                Some(Paint::Institution)
            }
            "cemetery" | "pitch" | "playground" | "stadium" | "track" | "zoo" | "theme_park" => {
                Some(Paint::Park)
            }
            _ => None,
        },
        "park" if polygon => Some(Paint::Park),
        "aeroway" => match (class, polygon) {
            ("runway" | "taxiway" | "helipad", true) => Some(Paint::RunwayArea),
            (_, true) => Some(Paint::Apron),
            ("runway", false) if line => Some(Paint::Runway),
            ("taxiway", false) if line => Some(Paint::Taxiway),
            _ => None,
        },
        "transportation" if polygon => match class {
            "pier" => Some(Paint::Pier),
            _ => Some(Paint::Pedestrian),
        },
        "transportation" if line => {
            let tunnel = feature.text(layer, keys.brunnel) == Some("tunnel");
            let ramp = feature.number(layer, keys.ramp) == Some(1.0);
            let road = match class {
                "motorway" | "trunk" if ramp => Paint::Minor,
                "motorway" | "trunk" => Paint::Motorway,
                "primary" | "secondary" => Paint::Major,
                "tertiary" | "minor" | "busway" | "raceway" => Paint::Minor,
                "service" => Paint::Service,
                "track" => Paint::Track,
                "path" => Paint::Path,
                "pier" => Paint::PierLine,
                "rail" | "transit" => Paint::Rail,
                _ => return None,
            };
            match (tunnel, road) {
                (false, road) => Some(road),
                (true, Paint::Motorway | Paint::Major) => Some(Paint::TunnelMajor),
                (true, Paint::Minor | Paint::Service) => Some(Paint::TunnelMinor),
                (true, _) => None,
            }
        }
        "boundary" if line => {
            if feature.number(layer, keys.maritime) == Some(1.0) {
                return None;
            }
            match feature.number(layer, keys.admin_level)? as i64 {
                ..=2 => Some(Paint::Country),
                3..=4 => Some(Paint::Region),
                _ => None,
            }
        }
        "building" if polygon => Some(Paint::Building),
        _ => None,
    }
}

/// The map's colors, in sRGB
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Palette {
    Light,
    #[default]
    Dark,
}

const fn rgb(hex: u32) -> [u8; 4] {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255]
}

impl Palette {
    /// The land where nothing is painted
    pub fn land(self) -> [u8; 4] {
        match self {
            Palette::Light => rgb(0xf1efe9),
            Palette::Dark => rgb(0x1e2128),
        }
    }

    /// The walls of the buildings raised from the map
    pub fn walls(self) -> [u8; 4] {
        match self {
            Palette::Light => rgb(0xe4e0d8),
            Palette::Dark => rgb(0x3a3f4b),
        }
    }

    /// The names on the map and what is around their letters, for the water's names and the
    /// others
    pub fn label(self, water: bool) -> ([u8; 4], [u8; 4]) {
        match (self, water) {
            (Palette::Light, false) => (rgb(0x3c4048), rgb(0xf1efe9)),
            (Palette::Light, true) => (rgb(0x3f6f9c), rgb(0xf1efe9)),
            (Palette::Dark, false) => (rgb(0xb6bcc8), rgb(0x1e2128)),
            (Palette::Dark, true) => (rgb(0x6f9bc4), rgb(0x1e2128)),
        }
    }

    pub fn color(self, paint: Paint) -> [u8; 4] {
        let (light, dark) = match paint {
            Paint::Residential => (0xeceae3, 0x22252d),
            Paint::Industrial => (0xe6e4e4, 0x252830),
            Paint::Institution => (0xefe9dc, 0x27282f),
            Paint::Farmland => (0xeef0e0, 0x20262a),
            Paint::Park => (0xd9ead0, 0x1f2c2a),
            Paint::Wood => (0xc8dfc0, 0x1c2b27),
            Paint::Wetland => (0xd5e6dc, 0x1c2a2c),
            Paint::Sand => (0xf2e9c9, 0x2c2b27),
            Paint::Ice => (0xf4f8fa, 0x2e333c),
            Paint::Apron => (0xe6e5e8, 0x262931),
            Paint::Water | Paint::Stream | Paint::River => (0xaacfea, 0x14212f),
            Paint::RunwayArea | Paint::Runway | Paint::Taxiway => (0xcfd0d6, 0x3b404b),
            Paint::Pedestrian => (0xe9e7e2, 0x282b33),
            Paint::Pier | Paint::PierLine => (0xe9e7e2, 0x2b2e37),
            Paint::Building => (0xdedad2, 0x2c3039),
            Paint::TunnelMinor | Paint::TunnelMajor => (0xe4e2dd, 0x2a2d35),
            Paint::ServiceCasing | Paint::MinorCasing | Paint::MajorCasing => (0xcfcbc2, 0x14161b),
            Paint::MotorwayCasing => (0xd9a65c, 0x14161b),
            Paint::Track | Paint::Path => (0xa89b86, 0x5b5f6b),
            Paint::Service | Paint::Minor => (0xffffff, 0x3d424e),
            Paint::Major => (0xfdf2c4, 0x4d5361),
            Paint::Motorway => (0xf9d18c, 0x646b7c),
            Paint::RailCasing => (0xb9b6b0, 0x4a4e59),
            Paint::Rail => (0xf1efe9, 0x1e2128),
            Paint::Region | Paint::Country => (0x9a8fa8, 0x6c6480),
        };
        rgb(match self {
            Palette::Light => light,
            Palette::Dark => dark,
        })
    }
}

/// How a line is stroked: its width in pixels, and the lengths of its dashes and of the gaps
/// between them, zero for a solid line
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Stroke {
    pub width: f32,
    pub dash: f32,
    pub gap: f32,
}

/// The width of a minor road at a zoom, in pixels of a tile of 512: thin from far, then
/// growing as fast as the ground does, as roads have a width on the ground
fn road(zoom: f32) -> f32 {
    const BASE: f32 = 1.6;
    const STOPS: [(f32, f32); 6] = [
        (5.0, 0.0),
        (8.0, 0.5),
        (12.0, 0.9),
        (15.0, 2.0),
        (18.0, 11.0),
        (22.0, 110.0),
    ];
    let first = STOPS[0];
    if zoom <= first.0 {
        return first.1;
    }
    for pair in STOPS.windows(2) {
        let ((z0, w0), (z1, w1)) = (pair[0], pair[1]);
        if zoom <= z1 {
            // Exponential between two stops, as MapLibre's `interpolate`
            let share = (BASE.powf(zoom - z0) - 1.0) / (BASE.powf(z1 - z0) - 1.0);
            return w0 + (w1 - w0) * share;
        }
    }
    STOPS[STOPS.len() - 1].1
}

/// How a paint strokes its lines on a tile of a zoom; a width of zero for what isn't drawn there
pub fn stroke(paint: Paint, zoom: u8) -> Stroke {
    let z = f32::from(zoom);
    let w = road(z);
    // Under a road, a pixel wider on each side, less under the thinnest
    let cased = |width: f32| width + 2.0 * width.min(1.0);
    let solid = |width: f32| Stroke {
        width,
        ..Stroke::default()
    };
    let from = |min: f32, width: f32| if z >= min { width } else { 0.0 };
    // Dashes and gaps in widths of the line, a few pixels at least
    let dashed = |width: f32, dash: f32, gap: f32| Stroke {
        width,
        dash: (dash * width).max(4.0),
        gap: (gap * width).max(3.0),
    };
    match paint {
        Paint::Stream => solid(from(12.0, (w * 0.8).max(0.8))),
        Paint::River => solid((w * 2.0).max(1.0)),
        Paint::Runway => solid(from(10.0, w * 6.0)),
        Paint::Taxiway => solid(from(12.0, w * 1.5)),
        Paint::PierLine => solid(from(13.0, w)),
        Paint::TunnelMinor => Stroke {
            width: from(12.0, w),
            dash: 4.0,
            gap: 3.0,
        },
        Paint::TunnelMajor => Stroke {
            width: w * 1.6,
            dash: 4.0,
            gap: 3.0,
        },
        Paint::ServiceCasing => solid(from(14.0, cased(w * 0.6))),
        Paint::MinorCasing => solid(from(12.0, cased(w))),
        Paint::MajorCasing => solid(from(9.0, cased(w * 1.6))),
        Paint::MotorwayCasing => solid(from(7.0, cased(w * 2.4))),
        // Dashes as long as a few widths, so that they still read as dashes from near
        Paint::Track => dashed(from(13.0, (w * 0.5).clamp(0.8, 3.0)), 4.0, 1.5),
        Paint::Path => dashed(from(14.0, (w * 0.4).clamp(0.8, 2.5)), 2.5, 1.5),
        Paint::Service => solid(from(14.0, w * 0.6)),
        Paint::Minor => solid(from(11.0, w)),
        Paint::Major => solid((w * 1.6).max(0.8)),
        Paint::Motorway => solid((w * 2.4).max(1.0)),
        Paint::RailCasing => solid(from(11.0, (w * 0.5).clamp(0.8, 4.0))),
        Paint::Rail => Stroke {
            width: from(14.0, (w * 0.5).clamp(0.8, 4.0) * 0.6),
            dash: 6.0,
            gap: 6.0,
        },
        Paint::Region => Stroke {
            width: 1.0,
            dash: 5.0,
            gap: 3.0,
        },
        Paint::Country => solid(1.6),
        _ => Stroke::default(),
    }
}

/// How opaque a paint is on a tile of a zoom: buildings come in as the map gets near
pub fn opacity(paint: Paint, zoom: u8) -> f32 {
    match paint {
        Paint::Building => ((f32::from(zoom) - 12.0) / 2.0).clamp(0.0, 1.0),
        _ => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_paints_are_listed_in_their_order() {
        for (index, paint) in Paint::ALL.into_iter().enumerate() {
            assert_eq!(paint as usize, index);
        }
        // Every casing is drawn before any road
        assert!(Paint::MotorwayCasing < Paint::Track);
        assert_eq!(Paint::Minor.casing(), Some(Paint::MinorCasing));
        assert!(Paint::Water.fills() && !Paint::River.fills());
    }

    #[test]
    fn roads_get_wider_as_the_map_gets_near() {
        let widths: Vec<f32> = (6..=20).map(|z| stroke(Paint::Major, z).width).collect();
        assert!(widths.windows(2).all(|w| w[1] >= w[0]), "{widths:?}");
        assert!(stroke(Paint::Major, 15).width > stroke(Paint::Minor, 15).width);
        assert!(stroke(Paint::MinorCasing, 16).width > stroke(Paint::Minor, 16).width);
        // Small roads only from near
        assert_eq!(stroke(Paint::Service, 12).width, 0.0);
        assert!(stroke(Paint::Service, 15).width > 0.0);
        assert!(stroke(Paint::Path, 16).dash > 0.0);
        assert_eq!(opacity(Paint::Building, 12), 0.0);
        assert_eq!(opacity(Paint::Building, 14), 1.0);
    }
}
