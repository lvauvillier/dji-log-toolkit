//! The schemas of vector tiles: how the layers and properties of a tile name what the scene
//! draws. Each schema reads its tiles into the same paints, names and buildings, so that the map
//! and the buildings don't depend on the server the tiles come from.
//!
//! A schema is a type that implements `TileSchema`, its layers and properties read without a
//! lookup per feature; `Schema` names one at run time. Another schema is a module here and a
//! variant of `Schema`.

mod mapbox_streets;
mod openmaptiles;

pub use mapbox_streets::MapboxStreets;
pub use openmaptiles::OpenMapTiles;

use super::drawing::{Drawing, LabelKind};
use super::mvt::{Feature, Layer};
use super::style::Paint;
use crate::buildings::Footprint;
use crate::geo::TileId;

/// What a layer of a tile holds for the map
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Role {
    /// Its features are painted
    pub painted: bool,
    pub labels: Labels,
}

/// The names a layer holds
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Labels {
    #[default]
    None,
    /// Names of places, at points: towns, waters, peaks
    Places,
    /// Names of roads, along their lines
    Roads,
}

impl Role {
    pub const PAINTED: Role = Role {
        painted: true,
        labels: Labels::None,
    };
    pub const PLACES: Role = Role {
        painted: false,
        labels: Labels::Places,
    };
}

/// A building of a tile: its top and its bottom, in meters above the ground; its top unknown
/// where the tile doesn't tell
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Storeys {
    pub height: Option<f32>,
    pub min_height: f32,
}

/// The zooms of a schema's buildings: where all of them are, and where those that stand out
/// from afar are, the lower
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildingZooms {
    pub all: u8,
    pub tall: u8,
}

/// A schema of vector tiles: what its layers and properties are to the scene
pub trait TileSchema {
    /// The properties read in a layer, found once per layer
    type Keys;
    /// The layer of the buildings
    const BUILDINGS: &'static str;
    const BUILDING_ZOOMS: BuildingZooms;

    fn keys(layer: &Layer) -> Self::Keys;
    /// What a layer is for, by its name
    fn role(layer: &str) -> Role;
    /// What a feature of a painted layer is painted as; none for what the map leaves out
    fn paint(layer: &Layer, keys: &Self::Keys, feature: &Feature) -> Option<Paint>;
    /// The name of a feature, in Latin letters where it has them
    fn name<'a>(layer: &Layer<'a>, keys: &Self::Keys, feature: &Feature<'a>) -> Option<&'a str>;
    /// What the name of a place is and its rank, the lower the more it matters; none for the
    /// names the map leaves out, as those of countries
    fn place(layer: &Layer, keys: &Self::Keys, feature: &Feature) -> Option<(LabelKind, u32)>;
    /// How much the name of a road matters, the lower the more; none for lines that aren't
    /// roads
    fn road(layer: &Layer, keys: &Self::Keys, feature: &Feature) -> Option<u32>;
    /// A building's heights; none for one not raised: under the ground, or the outline of a
    /// building raised from its parts
    fn building(layer: &Layer, keys: &Self::Keys, feature: &Feature) -> Option<Storeys>;
}

/// A schema, chosen at run time
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Schema {
    /// OpenMapTiles', as OpenFreeMap and MapTiler serve
    #[default]
    OpenMapTiles,
    /// Mapbox Streets v8's
    MapboxStreets,
}

impl Schema {
    /// What the map draws of a tile, from its bytes; none if they aren't a tile's
    pub fn drawing(self, bytes: &[u8]) -> Option<Drawing> {
        match self {
            Schema::OpenMapTiles => Drawing::new::<OpenMapTiles>(bytes),
            Schema::MapboxStreets => Drawing::new::<MapboxStreets>(bytes),
        }
    }

    /// The buildings of a tile at least `lowest` meters high
    pub fn footprints(self, id: TileId, bytes: &[u8], lowest: f32) -> Vec<Footprint> {
        use super::footprints::footprints;
        match self {
            Schema::OpenMapTiles => footprints::<OpenMapTiles>(id, bytes, lowest),
            Schema::MapboxStreets => footprints::<MapboxStreets>(id, bytes, lowest),
        }
    }

    pub fn building_zooms(self) -> BuildingZooms {
        match self {
            Schema::OpenMapTiles => OpenMapTiles::BUILDING_ZOOMS,
            Schema::MapboxStreets => MapboxStreets::BUILDING_ZOOMS,
        }
    }
}
