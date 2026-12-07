//! The 3D scene of a flight: the terrain of its area from elevation tiles, aerial imagery draped
//! on it and rings of land around it to the horizon, buildings, the track at its height with a
//! curtain to the ground, the aircraft turned as it was and the home point. Drawn with wgpu into an image of its own, which its host shows: it has no UI
//! code and fetches nothing, its host gives it the tiles.

pub mod buildings;
pub mod camera;
pub mod geo;
pub mod imagery;
pub mod math;
mod render;
pub mod scene;
pub mod terrain;

pub use buildings::{BuildingVertex, Buildings, Footprint};
pub use camera::OrbitCamera;
pub use render::{Frame, Pose, Renderer, Style, TrackShown};
pub use scene::{AircraftColors, Ground, PathPoint, Ring, Track};
