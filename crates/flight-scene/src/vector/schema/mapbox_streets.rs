//! Mapbox Streets v8's schema:
//! <https://docs.mapbox.com/data/tilesets/reference/mapbox-streets-v8/>

use super::{BuildingZooms, Labels, Role, Storeys, TileSchema};
use crate::vector::drawing::LabelKind;
use crate::vector::mvt::{Feature, Kind, Layer, Value};
use crate::vector::style::Paint;

pub struct MapboxStreets;

pub struct Keys {
    class: Option<u32>,
    kind: Option<u32>,
    structure: Option<u32>,
    admin_level: Option<u32>,
    maritime: Option<u32>,
    name: Option<u32>,
    english: Option<u32>,
    script: Option<u32>,
    symbol_rank: Option<u32>,
    size_rank: Option<u32>,
    maki: Option<u32>,
    underground: Option<u32>,
    extrude: Option<u32>,
    height: Option<u32>,
    min_height: Option<u32>,
}

/// Whether a property is true: Mapbox writes some as the texts "true" and "false"
fn is_true(value: Option<Value>) -> bool {
    matches!(value, Some(Value::Bool(true) | Value::Text("true")))
}

impl TileSchema for MapboxStreets {
    type Keys = Keys;
    const BUILDINGS: &'static str = "building";
    /// All of them from zoom 16; from 13, only the large ones, most of them on zoom 15
    const BUILDING_ZOOMS: BuildingZooms = BuildingZooms { all: 16, tall: 15 };

    fn keys(layer: &Layer) -> Keys {
        Keys {
            class: layer.key("class"),
            kind: layer.key("type"),
            structure: layer.key("structure"),
            admin_level: layer.key("admin_level"),
            maritime: layer.key("maritime"),
            name: layer.key("name"),
            english: layer.key("name_en"),
            script: layer.key("name_script"),
            symbol_rank: layer.key("symbolrank"),
            size_rank: layer.key("sizerank"),
            maki: layer.key("maki"),
            underground: layer.key("underground"),
            extrude: layer.key("extrude"),
            height: layer.key("height"),
            min_height: layer.key("min_height"),
        }
    }

    fn role(layer: &str) -> Role {
        match layer {
            "water" | "waterway" | "landuse" | "landuse_overlay" | "aeroway" | "structure"
            | "admin" | "building" => Role::PAINTED,
            // The roads' lines carry their names
            "road" => Role {
                painted: true,
                labels: Labels::Roads,
            },
            "place_label" | "natural_label" => Role::PLACES,
            _ => Role::default(),
        }
    }

    fn paint(layer: &Layer, keys: &Keys, feature: &Feature) -> Option<Paint> {
        let class = feature.text(layer, keys.class).unwrap_or("");
        let polygon = feature.kind == Kind::Polygon;
        let line = feature.kind == Kind::Line;
        match layer.name {
            "water" if polygon => Some(Paint::Water),
            "waterway" if line => match class {
                "river" | "canal" => Some(Paint::River),
                _ => Some(Paint::Stream),
            },
            "landuse" if polygon => match class {
                "wood" | "scrub" => Some(Paint::Wood),
                "grass" | "park" | "pitch" | "cemetery" => Some(Paint::Park),
                "agriculture" => Some(Paint::Farmland),
                "sand" => Some(Paint::Sand),
                "glacier" => Some(Paint::Ice),
                "residential" => Some(Paint::Residential),
                "commercial_area" | "industrial" | "parking" | "facility" => {
                    Some(Paint::Industrial)
                }
                "school" | "hospital" => Some(Paint::Institution),
                _ => None,
            },
            "landuse_overlay" if polygon => match class {
                "wetland" | "wetland_noveg" => Some(Paint::Wetland),
                _ => None,
            },
            "aeroway" => match (feature.text(layer, keys.kind).unwrap_or(""), polygon) {
                ("runway" | "taxiway" | "helipad", true) => Some(Paint::RunwayArea),
                (_, true) => Some(Paint::Apron),
                ("runway", false) if line => Some(Paint::Runway),
                ("taxiway", false) if line => Some(Paint::Taxiway),
                _ => None,
            },
            // Piers and breakwaters
            "structure" if class == "land" => Some(if polygon {
                Paint::Pier
            } else {
                Paint::PierLine
            }),
            "road" if polygon => match class {
                "pedestrian" | "path" => Some(Paint::Pedestrian),
                _ => None,
            },
            "road" if line => {
                let tunnel = feature.text(layer, keys.structure) == Some("tunnel");
                let road = match class {
                    "motorway" | "trunk" => Paint::Motorway,
                    "primary" | "secondary" => Paint::Major,
                    "motorway_link" | "trunk_link" | "primary_link" | "secondary_link"
                    | "tertiary" | "tertiary_link" | "street" | "street_limited" => Paint::Minor,
                    "service" => Paint::Service,
                    "track" => Paint::Track,
                    "path" | "pedestrian" => Paint::Path,
                    "major_rail" | "minor_rail" | "service_rail" => Paint::Rail,
                    _ => return None,
                };
                road.in_tunnel(tunnel)
            }
            "admin" if line => {
                if is_true(feature.get(layer, keys.maritime)) {
                    return None;
                }
                match feature.number(layer, keys.admin_level)? as i64 {
                    0 => Some(Paint::Country),
                    1 => Some(Paint::Region),
                    _ => None,
                }
            }
            "building" if polygon => {
                (!is_true(feature.get(layer, keys.underground))).then_some(Paint::Building)
            }
            _ => None,
        }
    }

    fn name<'a>(layer: &Layer<'a>, keys: &Keys, feature: &Feature<'a>) -> Option<&'a str> {
        let name = feature.text(layer, keys.name);
        if feature.text(layer, keys.script) == Some("Latin") {
            return name;
        }
        feature.text(layer, keys.english).or(name)
    }

    fn place(layer: &Layer, keys: &Keys, feature: &Feature) -> Option<(LabelKind, u32)> {
        let class = feature.text(layer, keys.class).unwrap_or("");
        let (kind, rank) = match layer.name {
            "place_label" => {
                let kind = match (class, feature.text(layer, keys.kind).unwrap_or("")) {
                    // The numbers of the blocks of Japan: one on every block, not a place
                    ("settlement_subdivision", "block") => return None,
                    ("settlement_subdivision", _) => LabelKind::Suburb,
                    ("settlement", "city") => LabelKind::City,
                    ("settlement", "town") => LabelKind::Town,
                    ("settlement", _) => LabelKind::Village,
                    // Countries and states: wider than any flight
                    _ => return None,
                };
                (kind, keys.symbol_rank)
            }
            "natural_label" => {
                let peak = matches!(feature.text(layer, keys.maki), Some("mountain" | "volcano"));
                let kind = match class {
                    _ if peak => LabelKind::Peak,
                    "water" | "sea" | "ocean" | "bay" | "reservoir" => LabelKind::Water,
                    _ => return None,
                };
                (kind, keys.size_rank)
            }
            _ => return None,
        };
        let rank = feature
            .number(layer, rank)
            .map_or(u32::MAX, |rank| rank.max(0.0) as u32);
        Some((kind, rank))
    }

    fn road(layer: &Layer, keys: &Keys, feature: &Feature) -> Option<u32> {
        match feature.text(layer, keys.class).unwrap_or("") {
            "motorway" | "trunk" => Some(0),
            "primary" => Some(1),
            "secondary" => Some(2),
            "tertiary" => Some(3),
            "path" | "track" | "pedestrian" => Some(5),
            // Rails, ferries, lifts: their names aren't the roads'
            "major_rail" | "minor_rail" | "service_rail" | "ferry" | "aerialway" | "golf" => None,
            _ => Some(4),
        }
    }

    fn building(layer: &Layer, keys: &Keys, feature: &Feature) -> Option<Storeys> {
        // The outline of a building of parts is not raised: its parts are
        if is_true(feature.get(layer, keys.underground))
            || feature.text(layer, keys.extrude) == Some("false")
        {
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
