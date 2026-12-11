//! The 3D scene of a flight: the land around the camera in tiles, as on web maps, each on its
//! heights from elevation tiles with aerial imagery or a map painted from vector tiles on it,
//! out to the horizon and wherever the camera goes, buildings, the track at its height with a
//! curtain to the ground, the aircraft turned as it was and the home point. Drawn with wgpu into
//! an image of its own, which its host shows: it has no UI code and fetches nothing, its host
//! gives it the tiles the views choose.

pub mod buildings;
pub mod camera;
pub mod geo;
pub mod globe;
pub mod imagery;
pub mod land;
pub mod math;
pub mod mesh;
pub mod models;
mod render;
pub mod terrain;
pub mod tiles;
pub mod track;
mod triangulate;
pub mod vector;

pub use buildings::{BuildingVertex, Buildings, Footprint, Site};
pub use camera::{FlightArc, OrbitCamera, FOV_Y};
pub use land::TileTerrain;
pub use mesh::{Mesh, SolidVertex};
pub use models::AircraftColors;
pub use render::{FlightLayer, Frame, LandPiece, Pose, Renderer, Sky, Style, TrackShown, MAP_TILE};
pub use tiles::{Draped, ImageTile, MapTile, Piece};
pub use track::{PathPoint, Track};
