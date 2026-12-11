//! OpenMapTiles' schema, as OpenFreeMap and MapTiler serve it: <https://openmaptiles.org/schema/>

use super::{BuildingZooms, Labels, Role, Storeys, TileSchema};
use crate::vector::drawing::LabelKind;
use crate::vector::mvt::{Feature, Kind, Layer, Value};
use crate::vector::style::Paint;

pub struct OpenMapTiles;

pub struct Keys {
    class: Option<u32>,
    brunnel: Option<u32>,
    ramp: Option<u32>,
    admin_level: Option<u32>,
    maritime: Option<u32>,
    name: Option<u32>,
    latin: Option<u32>,
    rank: Option<u32>,
    hide_3d: Option<u32>,
    height: Option<u32>,
    min_height: Option<u32>,
}

impl TileSchema for OpenMapTiles {
    type Keys = Keys;
    const BUILDINGS: &'static str = "building";
    /// All of them on its last zoom
    const BUILDING_ZOOMS: BuildingZooms = BuildingZooms { all: 14, tall: 14 };

    fn keys(layer: &Layer) -> Keys {
        Keys {
            class: layer.key("class"),
            brunnel: layer.key("brunnel"),
            ramp: layer.key("ramp"),
            admin_level: layer.key("admin_level"),
            maritime: layer.key("maritime"),
            name: layer.key("name"),
            latin: layer.key("name:latin"),
            rank: layer.key("rank"),
            hide_3d: layer.key("hide_3d"),
            height: layer.key("render_height"),
            min_height: layer.key("render_min_height"),
        }
    }

    fn role(layer: &str) -> Role {
        match layer {
            "water" | "waterway" | "landcover" | "landuse" | "park" | "aeroway"
            | "transportation" | "boundary" | "building" => Role::PAINTED,
            "place" | "water_name" | "mountain_peak" => Role::PLACES,
            "transportation_name" => Role {
                painted: false,
                labels: Labels::Roads,
            },
            _ => Role::default(),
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
                "cemetery" | "pitch" | "playground" | "stadium" | "track" | "zoo"
                | "theme_park" => Some(Paint::Park),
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
                road.in_tunnel(tunnel)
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

    fn name<'a>(layer: &Layer<'a>, keys: &Keys, feature: &Feature<'a>) -> Option<&'a str> {
        feature
            .text(layer, keys.latin)
            .or_else(|| feature.text(layer, keys.name))
    }

    fn place(layer: &Layer, keys: &Keys, feature: &Feature) -> Option<(LabelKind, u32)> {
        let kind = match layer.name {
            "place" => match feature.text(layer, keys.class).unwrap_or("") {
                "city" => LabelKind::City,
                "town" => LabelKind::Town,
                "village" | "hamlet" | "isolated_dwelling" => LabelKind::Village,
                "suburb" | "quarter" | "neighbourhood" => LabelKind::Suburb,
                // Countries, states and continents: wider than any flight
                _ => return None,
            },
            "water_name" => LabelKind::Water,
            "mountain_peak" => LabelKind::Peak,
            _ => return None,
        };
        let rank = feature
            .number(layer, keys.rank)
            .map_or(u32::MAX, |rank| rank.max(0.0) as u32);
        Some((kind, rank))
    }

    fn road(layer: &Layer, keys: &Keys, feature: &Feature) -> Option<u32> {
        match feature.text(layer, keys.class).unwrap_or("") {
            "motorway" | "trunk" => Some(0),
            "primary" => Some(1),
            "secondary" => Some(2),
            "tertiary" => Some(3),
            "minor" | "service" => Some(4),
            "path" | "track" => Some(5),
            // Rails, ferries, runways: their names aren't the roads'
            "rail" | "transit" | "ferry" | "aerialway" | "aeroway" => None,
            _ => Some(4),
        }
    }

    fn building(layer: &Layer, keys: &Keys, feature: &Feature) -> Option<Storeys> {
        if feature.get(layer, keys.hide_3d) == Some(Value::Bool(true)) {
            return None;
        }
        Some(Storeys {
            height: feature.number(layer, keys.height).map(|h| h as f32),
            min_height: feature
                .number(layer, keys.min_height)
                .map_or(0.0, |h| h as f32),
        })
    }
}
