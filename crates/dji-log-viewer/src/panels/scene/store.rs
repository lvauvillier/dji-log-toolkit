//! The tiles of the land around the camera, as on web maps: its elevation, its imagery or the
//! map painted from vector tiles, and the buildings near where it looks. Chosen from the camera
//! each frame, fetched as the view needs them, the nearest first, decoded off the UI thread,
//! and forgotten once no longer used: the land is there wherever the camera goes.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

use flight_scene::geo::{Area, Local, TileId};
use flight_scene::land::cells_for;
use flight_scene::terrain::Dem;
use flight_scene::tiles::{self, Piece, Sight};
use flight_scene::vector::drawing::{Drawing, Label};
use flight_scene::vector::footprints::footprints as footprints_of;
use flight_scene::vector::style::Palette;
use flight_scene::{
    Buildings, Draped, Footprint, ImageTile, LandPiece, MapTile, OrbitCamera, Site, TileTerrain,
    MAP_TILE,
};

use super::fetch::{self, Failure, PARALLEL};
use crate::jobs::Jobs;
use crate::panels::map::TileServer;

/// Tiles kept, those used last: the imagery about 90 MB with its mipmaps, the parts of the map
/// only names for what the renderer painted
const IMAGES_KEPT: usize = 256;
const VECTORS_KEPT: usize = 96;
const MAP_TILES_KEPT: usize = 512;
const DEMS_KEPT: usize = 128;
const TERRAINS_KEPT: usize = 384;
const STITCHED_KEPT: usize = 384;
const BUILDINGS_KEPT: usize = 64;
/// Zooms the map goes past the last of its vector tiles: drawn from them, it stays sharp
const PAST: u8 = 5;
/// The size and last zoom of the tiles of a land with nothing on it
const BARE: (u32, u8) = (256, 16);
/// The zoom of the vector tiles whose buildings are raised, and the walls' color: a light stone,
/// that reads on the imagery in both themes
const BUILDINGS_ZOOM: u8 = 14;
const WALLS: [u8; 4] = [0xe2, 0xde, 0xd6, 0xff];
/// The meters around the camera's target the buildings stand in, from the camera's distance,
/// the most tiles of them, and those built at once
const BUILDINGS_REACH: (f32, f32, f32) = (3.0, 800.0, 5000.0);
const BUILDING_TILES: usize = 48;
const BUILDING_JOBS: usize = 4;
/// The zoom of the tiles of land kept along the track, whatever the view, and the cells of their
/// terrain on a side, as a tile of 512 pixels: they hold the track's heights where the view
/// doesn't look
pub(super) const ALONG_ZOOM: u8 = 15;
const ALONG_CELLS: usize = 128;
/// Times a tile is asked for again after a failure, and the seconds before the first: twice as
/// long before each of the next
const RETRIES: u32 = 4;
const RETRY_AFTER: f64 = 2.0;

/// A terrain stitched: its tile and elevation, and on each side the tile and elevation of the
/// coarser terrain its edge is put on
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Stitch {
    tile: TileId,
    dem: Option<TileId>,
    cells: usize,
    to: [Option<(TileId, Option<TileId>)>; 4],
}

/// What a tile is of
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Imagery,
    Vector,
    Elevation,
}

/// A vector tile, decoded: what the map paints, and the buildings on its zoom
struct VectorTile {
    drawing: Arc<Drawing>,
    footprints: Option<Arc<Vec<Footprint>>>,
}

/// A tile, decoded
enum Decoded {
    Image(ImageTile),
    Vector(VectorTile),
    Elevation(Dem),
}

/// A tile that came, or didn't
struct Arrived {
    kind: Kind,
    id: TileId,
    tile: Result<Decoded, Failure>,
}

/// A tile that failed: how many times, and when to ask again
struct Retry {
    failures: u32,
    at: f64,
}

/// What the land is painted with
#[derive(Debug, Clone, Copy)]
pub(super) enum Skin<'a> {
    Imagery(&'a TileServer),
    /// The map in a palette, for a screen of that many pixels a point
    Map(&'a TileServer, Palette, f32),
    /// The land in its color
    Bare,
}

/// The servers of the land
#[derive(Debug, Clone, Copy)]
pub(super) struct Sources<'a> {
    pub(super) elevation: Option<&'a TileServer>,
    pub(super) skin: Skin<'a>,
}

/// The heights a tile's terrain is made from: there, none to have (at sea level), or a tile
/// to fetch first
enum Heights {
    Ready(Option<Arc<Dem>>),
    Want(TileId),
}

/// The buildings of a vector tile: those at least `lowest` meters high, how far they have risen,
/// and the frame they were last wanted in
pub(super) struct Built {
    lowest: f32,
    pub(super) buildings: Arc<Buildings>,
    pub(super) risen: f32,
    used: u64,
}

/// Buildings made off the UI thread, for a tile and the lowest of them
type Raised = (TileId, f32, Buildings);

/// The tiles of the land
pub(super) struct Store {
    ctx: egui::Context,
    sender: Sender<Arrived>,
    receiver: Receiver<Arrived>,
    /// Each tile kept with the frame it was last used in
    images: HashMap<TileId, (Arc<ImageTile>, u64)>,
    vectors: HashMap<TileId, (Arc<VectorTile>, u64)>,
    dems: HashMap<TileId, (Arc<Dem>, u64)>,
    terrains: HashMap<TileId, (Arc<TileTerrain>, u64)>,
    /// The terrains with their edges on their coarser neighbors, for their neighbors
    stitched: HashMap<Stitch, (Arc<TileTerrain>, u64)>,
    /// The parts of the map, and what they were made for: a palette, and the pixels a point
    /// Keyed by the tile and the vector tile it is painted from
    map: HashMap<(TileId, TileId), (Arc<MapTile>, u64)>,
    look: (Palette, f32),
    pending: HashSet<(Kind, TileId)>,
    /// Those the server doesn't have
    missing: HashSet<(Kind, TileId)>,
    failed: HashMap<(Kind, TileId), Retry>,
    /// The land drawn in the last frame, each part's terrain by the tile it covers, and its
    /// highest zoom
    drawn: HashMap<TileId, Arc<TileTerrain>>,
    drawn_zoom: u8,
    /// The terrains kept along the track, made once their heights came
    along: HashMap<TileId, Arc<TileTerrain>>,
    /// Counts the changes of the land drawn or kept along the track: what stands on the land
    /// is placed again when it changes
    revision: u64,
    /// The buildings near the camera, and those being built
    pub(super) buildings: HashMap<TileId, Built>,
    raising: Jobs<Raised>,
    being_raised: HashSet<TileId>,
}

impl Store {
    pub(super) fn new(ctx: &egui::Context) -> Self {
        let (sender, receiver) = channel();
        Store {
            ctx: ctx.clone(),
            sender,
            receiver,
            images: HashMap::new(),
            vectors: HashMap::new(),
            dems: HashMap::new(),
            terrains: HashMap::new(),
            stitched: HashMap::new(),
            map: HashMap::new(),
            look: (Palette::default(), 1.0),
            pending: HashSet::new(),
            missing: HashSet::new(),
            failed: HashMap::new(),
            drawn: HashMap::new(),
            drawn_zoom: 0,
            along: HashMap::new(),
            revision: 0,
            buildings: HashMap::new(),
            raising: Jobs::new(ctx),
            being_raised: HashSet::new(),
        }
    }

    /// Forgets the imagery: another server
    pub(super) fn clear_imagery(&mut self) {
        self.images.clear();
        self.pending.retain(|(kind, _)| *kind != Kind::Imagery);
        self.missing.retain(|(kind, _)| *kind != Kind::Imagery);
        self.failed.retain(|(kind, _), _| *kind != Kind::Imagery);
    }

    /// Whether tiles or buildings are on their way
    pub(super) fn is_busy(&self) -> bool {
        !self.pending.is_empty() || self.raising.is_busy()
    }

    /// Whether vector tiles came: the map or buildings are made of them
    pub(super) fn has_vectors(&self) -> bool {
        !self.vectors.is_empty()
    }

    /// The land the camera sees, in parts side by side: each tile as soon as its heights and
    /// its skin are there, the part of its nearest ancestor there over it until then
    pub(super) fn land(&mut self, sight: &Sight, sources: &Sources) -> Vec<LandPiece> {
        let (now, frame) = self.begin();
        if let Skin::Map(_, palette, scale) = sources.skin {
            if self.look != (palette, scale) {
                self.look = (palette, scale);
                self.map.clear();
            }
        }
        let (tile_size, max_zoom) = match sources.skin {
            Skin::Imagery(server) => (server.tile_size, server.max_zoom),
            Skin::Map(server, ..) => (MAP_TILE, server.max_zoom.saturating_add(PAST)),
            Skin::Bare => BARE,
        };
        let cells = cells_for(tile_size);
        let chosen = tiles::choose(
            sight,
            tile_size,
            max_zoom,
            |id| {
                self.skin_ready(id, sources)
                    && matches!(
                        self.heights(id, sources.elevation, cells),
                        Heights::Ready(_)
                    )
            },
            |id| self.terrains.get(&id).map(|(terrain, _)| terrain.heights),
        );

        // What the tiles wanted need, in their order, while requests are left
        for &id in &chosen.want {
            if self.pending.len() >= PARALLEL {
                break;
            }
            if let Heights::Want(dem) = self.heights(id, sources.elevation, cells) {
                if let Some(server) = sources.elevation {
                    self.request(Kind::Elevation, dem, server, now);
                }
            }
            match sources.skin {
                Skin::Imagery(server) => self.request(Kind::Imagery, id, server, now),
                Skin::Map(server, ..) => {
                    self.request(Kind::Vector, source(id, server), server, now)
                }
                Skin::Bare => {}
            }
        }
        self.retry_later(now);

        let mut land = Vec::with_capacity(chosen.draw.len());
        let mut drawn = Vec::with_capacity(chosen.draw.len());
        for piece in &chosen.draw {
            let Heights::Ready(dem) = self.heights(piece.tile, sources.elevation, cells) else {
                continue;
            };
            let dem_id = dem.as_ref().map(|dem| dem.id);
            let terrain = match self.terrains.get(&piece.tile) {
                Some((terrain, _)) if terrain.dem == dem_id && terrain.cells == cells => {
                    terrain.clone()
                }
                _ => {
                    let terrain = Arc::new(TileTerrain::new(piece.tile, dem.as_deref(), cells));
                    self.terrains.insert(piece.tile, (terrain.clone(), frame));
                    terrain
                }
            };
            let skin = self.skin(*piece, sources, frame);
            land.push(LandPiece {
                terrain,
                skin,
                clip: piece.clip,
            });
            drawn.push(*piece);
        }
        self.stitch(&mut land, &drawn, frame);
        let now_drawn: HashMap<TileId, Arc<TileTerrain>> = land
            .iter()
            .map(|piece| (piece.clip, piece.terrain.clone()))
            .collect();
        let same = now_drawn.len() == self.drawn.len()
            && now_drawn.iter().all(|(clip, terrain)| {
                self.drawn
                    .get(clip)
                    .is_some_and(|other| Arc::ptr_eq(other, terrain))
            });
        if !same {
            self.drawn_zoom = now_drawn.keys().map(|id| id.z).max().unwrap_or(0);
            self.drawn = now_drawn;
            self.revision += 1;
        }
        // What is drawn, and the tiles above it the view starts from, are kept the longest
        for piece in &chosen.draw {
            let mut at = Some(piece.tile);
            while let Some(id) = at {
                if let Some((_, used)) = self.images.get_mut(&id) {
                    *used = frame;
                }
                if let Some((_, used)) = self.terrains.get_mut(&id) {
                    *used = frame;
                }
                if let Skin::Map(server, ..) = sources.skin {
                    if let Some((_, used)) = self.vectors.get_mut(&source(id, server)) {
                        *used = frame;
                    }
                }
                if let Heights::Ready(Some(dem)) = self.heights(id, sources.elevation, cells) {
                    if let Some((_, used)) = self.dems.get_mut(&dem.id) {
                        *used = frame;
                    }
                }
                at = id.parent();
            }
        }
        forget(&mut self.images, IMAGES_KEPT, frame);
        forget(&mut self.map, MAP_TILES_KEPT, frame);
        forget(&mut self.dems, DEMS_KEPT, frame);
        forget(&mut self.terrains, TERRAINS_KEPT, frame);
        land
    }

    /// Puts the edges of each tile drawn whole on the surface of the coarser parts beside it, as
    /// engines of terrain stitch their tiles: where two zooms meet, or two elevations of other
    /// sharpness, no step shows between them. The coarser one keeps its edge: a terrain by zoom,
    /// then by the sharpness of its elevation; of two alike, the one first in order.
    fn stitch(&mut self, land: &mut [LandPiece], drawn: &[Piece], frame: u64) {
        let rank = |terrain: &TileTerrain| (terrain.id.z, terrain.dem.map_or(0, |dem| dem.z + 1));
        let near = tiles::neighbors(drawn);
        let mut stitched: Vec<Option<Arc<TileTerrain>>> = vec![None; land.len()];
        for (index, sides) in near.iter().enumerate() {
            let piece = &land[index];
            let terrain = &piece.terrain;
            // A part of a larger tile keeps its tile's terrain: its other parts are drawn too
            if piece.clip != terrain.id {
                continue;
            }
            let to: [Option<&Arc<TileTerrain>>; 4] = sides.map(|side| {
                let other = &land[side?].terrain;
                let coarser = rank(other) < rank(terrain)
                    || rank(other) == rank(terrain)
                        && other.dem != terrain.dem
                        && other.id < terrain.id;
                coarser.then_some(other)
            });
            if to.iter().all(Option::is_none) {
                continue;
            }
            let key = Stitch {
                tile: terrain.id,
                dem: terrain.dem,
                cells: terrain.cells,
                to: to.map(|other| other.map(|other| (other.id, other.dem))),
            };
            if let Some((done, used)) = self.stitched.get_mut(&key) {
                *used = frame;
                stitched[index] = Some(done.clone());
                continue;
            }
            // A point along a side, from its west or north end, on the other's surface
            let TileId { z, x, y } = terrain.id;
            let along = |side: usize, other: Arc<TileTerrain>| {
                let scale = f64::from(1u32 << (z - other.id.z.min(z)));
                let (ox, oy) = (f64::from(other.id.x), f64::from(other.id.y));
                let (x, y) = (f64::from(x), f64::from(y));
                move |t: f32| {
                    let t = f64::from(t);
                    let (px, py) = match side {
                        0 => (x + t, y),
                        1 => (x + 1.0, y + t),
                        2 => (x + t, y + 1.0),
                        _ => (x, y + t),
                    };
                    other.height_at_uv((px / scale - ox) as f32, (py / scale - oy) as f32)
                }
            };
            let heights: [Option<_>; 4] =
                std::array::from_fn(|side| to[side].map(|other| along(side, other.clone())));
            let sides: [Option<&dyn Fn(f32) -> f32>; 4] = std::array::from_fn(|side| {
                heights[side]
                    .as_ref()
                    .map(|height| height as &dyn Fn(f32) -> f32)
            });
            let done = Arc::new(terrain.stitched(sides));
            self.stitched.insert(key, (done.clone(), frame));
            stitched[index] = Some(done);
        }
        for (piece, done) in land.iter_mut().zip(stitched) {
            if let Some(done) = done {
                piece.terrain = done;
            }
        }
        forget(&mut self.stitched, STITCHED_KEPT, frame);
    }

    /// Whether what a tile is painted with is there
    fn skin_ready(&self, id: TileId, sources: &Sources) -> bool {
        match sources.skin {
            Skin::Imagery(_) => self.images.contains_key(&id),
            Skin::Map(server, ..) => self.vectors.contains_key(&source(id, server)),
            Skin::Bare => true,
        }
    }

    /// What a part of the land is painted with, marked as used. Imagery: the image of its tile.
    /// The map: the part's own area, painted at its zoom from the sharpest vector tile there, as
    /// MapLibre draws a tile from its parent's data while its own comes; the parent's image
    /// would show its lines and names as wide as at its zoom, roads hundreds of meters wide.
    fn skin(&mut self, piece: Piece, sources: &Sources, frame: u64) -> Option<Draped> {
        match sources.skin {
            Skin::Imagery(_) => self.images.get_mut(&piece.tile).map(|(tile, used)| {
                *used = frame;
                Draped::Image(tile.clone())
            }),
            Skin::Map(server, palette, scale) => {
                let id = piece.clip;
                let mut from = source(id, server);
                while !self.vectors.contains_key(&from) {
                    from = from.parent()?;
                }
                let (vector, used) = self.vectors.get_mut(&from)?;
                *used = frame;
                let drawing = vector.drawing.clone();
                let (tile, used) = self.map.entry((id, from)).or_insert_with(|| {
                    let tile = MapTile {
                        id,
                        source: from,
                        drawing,
                        palette,
                        scale,
                    };
                    (Arc::new(tile), frame)
                });
                *used = frame;
                Some(Draped::Map(tile.clone()))
            }
            Skin::Bare => None,
        }
    }

    /// The heights a tile's terrain of `cells` on a side is made from: the elevation tile with
    /// about a pixel for each cell of its grid, or the nearest above it the server has
    fn heights(&self, id: TileId, elevation: Option<&TileServer>, cells: usize) -> Heights {
        let Some(server) = elevation else {
            return Heights::Ready(None);
        };
        let shift = (server.tile_size / cells as u32).max(1).ilog2() as u8;
        self.heights_at_zoom(id, id.z.saturating_sub(shift), server)
    }

    /// The elevation tile of a zoom over a tile, or the nearest above it the server has
    fn heights_at_zoom(&self, id: TileId, z: u8, server: &TileServer) -> Heights {
        let mut at = ancestor(id, z.min(server.max_zoom));
        loop {
            if let Some((dem, _)) = self.dems.get(&at) {
                return Heights::Ready(Some(dem.clone()));
            }
            if !self.missing.contains(&(Kind::Elevation, at)) {
                return Heights::Want(at);
            }
            match at.parent() {
                Some(parent) => at = parent,
                None => return Heights::Ready(None),
            }
        }
    }

    /// Keeps the terrain of the tiles along the track, whatever the view: their elevation asked
    /// for before the view's, their terrain made once it came, and kept until another flight
    pub(super) fn keep_along(&mut self, tiles: &[TileId], elevation: Option<&TileServer>) {
        let (now, _) = self.begin();
        let mut added = false;
        for &id in tiles {
            if self.along.contains_key(&id) {
                continue;
            }
            match self.heights(id, elevation, ALONG_CELLS) {
                Heights::Ready(dem) => {
                    let terrain = Arc::new(TileTerrain::new(id, dem.as_deref(), ALONG_CELLS));
                    self.along.insert(id, terrain);
                    added = true;
                }
                Heights::Want(dem) => {
                    if let (Some(server), true) = (elevation, self.pending.len() < PARALLEL) {
                        self.request(Kind::Elevation, dem, server, now);
                    }
                }
            }
        }
        if added {
            self.revision += 1;
        }
    }

    /// Forgets the tiles kept along the track: another flight
    pub(super) fn forget_along(&mut self) {
        self.along.clear();
        self.revision += 1;
    }

    /// The height of the land at a place of the world, above the sea, as it is drawn: on the
    /// land drawn there, else on the tiles along the track; none where neither is yet
    pub(super) fn land_at(&self, world: [f64; 2]) -> Option<f32> {
        surface(&self.drawn, self.drawn_zoom, world)
            .or_else(|| surface(&self.along, ALONG_ZOOM, world))
    }

    /// The height of the land at a place of the world on the tiles along the track only: the
    /// same whatever the view; none until its tile's heights came
    pub(super) fn land_along(&self, world: [f64; 2]) -> Option<f32> {
        surface(&self.along, ALONG_ZOOM, world)
    }

    /// Changes whenever the land drawn or kept along the track changes
    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    /// The names on the parts of the map drawn: each with the vector tile it is in, once
    pub(super) fn labels(&self, land: &[LandPiece]) -> Vec<(TileId, Label)> {
        let mut sources: Vec<TileId> = Vec::new();
        let mut labels = Vec::new();
        for piece in land {
            let Some(Draped::Map(tile)) = &piece.skin else {
                continue;
            };
            if sources.contains(&tile.source) {
                continue;
            }
            sources.push(tile.source);
            labels.extend(
                tile.drawing
                    .labels
                    .iter()
                    .map(|label| (tile.source, label.clone())),
            );
        }
        labels
    }

    /// Raises the buildings of the vector tiles around the camera's target: all of them near
    /// it, only the higher ones farther, those that stand out from afar. Each tile's buildings
    /// are built off the UI thread once its tile and the heights under it are there.
    pub(super) fn raise(
        &mut self,
        local: &Local,
        camera: &OrbitCamera,
        vector: &TileServer,
        elevation: Option<&TileServer>,
    ) {
        let (now, frame) = self.begin();
        for ended in self.raising.poll() {
            let Ok((id, lowest, buildings)) = ended else {
                continue;
            };
            self.being_raised.remove(&id);
            // Built again for another distance, they are up already
            let risen = self.buildings.get(&id).map_or(0.0, |built| built.risen);
            self.buildings.insert(
                id,
                Built {
                    lowest,
                    buildings: Arc::new(buildings),
                    risen,
                    used: frame,
                },
            );
        }

        let z = BUILDINGS_ZOOM.min(vector.max_zoom);
        let (per_distance, least, most) = BUILDINGS_REACH;
        let reach = (camera.distance * per_distance).clamp(least, most);
        let target = camera.target;
        let corner = |east: f32, north: f32| {
            local.to_geo(target[0] + f64::from(east), target[1] + f64::from(north))
        };
        let (south, west) = corner(-reach, -reach);
        let (north, east) = corner(reach, reach);
        let area = Area {
            south,
            west,
            north,
            east,
        };
        // The tiles nearest the target first, with how far they are
        let mut near: Vec<(TileId, f32)> = area
            .tiles(z)
            .into_iter()
            .filter_map(|id| {
                let tiles = f64::from(1u32 << id.z);
                let [w, n] = local.from_world([f64::from(id.x) / tiles, f64::from(id.y) / tiles]);
                let [e, s] =
                    local.from_world([f64::from(id.x + 1) / tiles, f64::from(id.y + 1) / tiles]);
                let dx = target[0] - target[0].clamp(w, e);
                let dy = target[1] - target[1].clamp(s, n);
                let away = dx.hypot(dy) as f32;
                (away <= reach).then_some((id, away))
            })
            .collect();
        near.sort_by(|a, b| a.1.total_cmp(&b.1));
        near.truncate(BUILDING_TILES);

        for &(id, away) in &near {
            let lowest = if away < reach / 3.0 {
                0.0
            } else if away < reach * 2.0 / 3.0 {
                12.0
            } else {
                40.0
            };
            if let Some(built) = self.buildings.get_mut(&id) {
                built.used = frame;
                if built.lowest == lowest {
                    continue;
                }
            }
            if self.being_raised.contains(&id) || self.being_raised.len() >= BUILDING_JOBS {
                continue;
            }
            let Some((tile, used)) = self.vectors.get_mut(&id) else {
                if self.pending.len() < PARALLEL {
                    self.request(Kind::Vector, id, vector, now);
                }
                continue;
            };
            *used = frame;
            let Some(footprints) = tile.footprints.clone() else {
                continue;
            };
            // Their ground as sharp as the land drawn around them up close: from the elevation
            // tile of their own zoom, not one that holds the whole tile in a pixel a cell
            let heights = match elevation {
                Some(server) => self.heights_at_zoom(id, id.z, server),
                None => Heights::Ready(None),
            };
            let dem = match heights {
                Heights::Ready(dem) => dem,
                Heights::Want(dem) => {
                    if let (Some(server), true) = (elevation, self.pending.len() < PARALLEL) {
                        self.request(Kind::Elevation, dem, server, now);
                    }
                    continue;
                }
            };
            // The colors of the land under them, from the sharpest imagery over the tile
            let mut images: Vec<Arc<ImageTile>> = self
                .images
                .iter()
                .filter(|(image, _)| {
                    let (top, low) = if image.z <= id.z {
                        (*image, &id)
                    } else {
                        (&id, *image)
                    };
                    ancestor(*low, top.z) == *top
                })
                .map(|(_, (image, _))| image.clone())
                .collect();
            images.sort_by_key(|image| std::cmp::Reverse(image.id.z));
            self.being_raised.insert(id);
            self.raising.spawn(async move {
                let height =
                    |lat: f64, lon: f64| dem.as_ref().map_or(0.0, |dem| dem.height_at(lat, lon));
                let color =
                    |lat: f64, lon: f64| images.iter().find_map(|image| image.color_at(lat, lon));
                let site = Site {
                    height: &height,
                    color: &color,
                    bands: lowest == 0.0,
                };
                let standing: Vec<Footprint> = footprints
                    .iter()
                    .filter(|footprint| footprint.height >= lowest)
                    .cloned()
                    .collect();
                (id, lowest, Buildings::new(&site, &standing, WALLS))
            });
        }
        self.retry_later(now);
        if self.buildings.len() > BUILDINGS_KEPT {
            let mut by_use: Vec<(u64, TileId)> = self
                .buildings
                .iter()
                .map(|(id, built)| (built.used, *id))
                .collect();
            by_use.sort_unstable_by_key(|(used, _)| *used);
            for (_, id) in by_use
                .into_iter()
                .take(self.buildings.len() - BUILDINGS_KEPT)
            {
                self.buildings.remove(&id);
            }
        }
        forget(&mut self.vectors, VECTORS_KEPT, frame);
    }

    /// The tiles that came, then the time and the frame
    fn begin(&mut self) -> (f64, u64) {
        let now = self.ctx.input(|i| i.time);
        let frame = self.ctx.cumulative_pass_nr();
        self.receive(now, frame);
        (now, frame)
    }

    /// Takes in the tiles that came. They come as used now: forgotten before they are drawn,
    /// they would be asked for again and again.
    fn receive(&mut self, now: f64, frame: u64) {
        for arrived in self.receiver.try_iter() {
            let key = (arrived.kind, arrived.id);
            self.pending.remove(&key);
            match arrived.tile {
                Ok(decoded) => {
                    self.failed.remove(&key);
                    match decoded {
                        Decoded::Image(tile) => {
                            self.images.insert(arrived.id, (Arc::new(tile), frame));
                        }
                        Decoded::Vector(tile) => {
                            self.vectors.insert(arrived.id, (Arc::new(tile), frame));
                        }
                        Decoded::Elevation(dem) => {
                            self.dems.insert(arrived.id, (Arc::new(dem), frame));
                        }
                    }
                }
                // No vector tile where there is nothing to draw: the bare land
                Err(Failure::Missing) if arrived.kind == Kind::Vector => {
                    let empty = VectorTile {
                        drawing: Arc::new(Drawing::default()),
                        footprints: Some(Arc::new(Vec::new())),
                    };
                    self.vectors.insert(arrived.id, (Arc::new(empty), frame));
                }
                Err(Failure::Missing) => {
                    self.missing.insert(key);
                }
                Err(Failure::Failed(_)) => {
                    let retry = self.failed.entry(key).or_insert(Retry {
                        failures: 0,
                        at: now,
                    });
                    retry.failures += 1;
                    retry.at = now + RETRY_AFTER * f64::from(1u32 << retry.failures.min(8));
                    if retry.failures > RETRIES {
                        self.failed.remove(&key);
                        self.missing.insert(key);
                    }
                }
            }
        }
    }

    /// Asks for a tile unless it is there, on its way, missing or waiting to be asked again
    fn request(&mut self, kind: Kind, id: TileId, server: &TileServer, now: f64) {
        let key = (kind, id);
        let there = match kind {
            Kind::Imagery => self.images.contains_key(&id),
            Kind::Vector => self.vectors.contains_key(&id),
            Kind::Elevation => self.dems.contains_key(&id),
        };
        if there
            || self.missing.contains(&key)
            || self.failed.get(&key).is_some_and(|retry| retry.at > now)
            || !self.pending.insert(key)
        {
            return;
        }
        let (sender, ctx) = (self.sender.clone(), self.ctx.clone());
        let buildings = id.z == BUILDINGS_ZOOM.min(server.max_zoom);
        fetch::get(id.url(&server.url), move |bytes| {
            let undecoded = || Failure::Failed("not a tile".to_owned());
            let tile = bytes.and_then(|bytes| match kind {
                Kind::Imagery => ImageTile::decode(id, &bytes)
                    .map(Decoded::Image)
                    .ok_or_else(undecoded),
                Kind::Vector => Drawing::new(&bytes)
                    .map(|drawing| {
                        let footprints =
                            buildings.then(|| Arc::new(footprints_of(id, &bytes, 0.0)));
                        Decoded::Vector(VectorTile {
                            drawing: Arc::new(drawing),
                            footprints,
                        })
                    })
                    .ok_or_else(undecoded),
                Kind::Elevation => Dem::decode(id, &bytes)
                    .map(Decoded::Elevation)
                    .ok_or_else(undecoded),
            });
            // The receiver only goes away with the view
            let _ = sender.send(Arrived { kind, id, tile });
            ctx.request_repaint();
        });
    }

    /// A frame when the next tile that failed is asked for again
    fn retry_later(&self, now: f64) {
        if let Some(at) = self
            .failed
            .values()
            .map(|retry| retry.at)
            .min_by(f64::total_cmp)
        {
            self.ctx
                .request_repaint_after(std::time::Duration::from_secs_f64((at - now).max(0.1)));
        }
    }
}

/// The height at a place of the world on the surface of the terrains by the tile they cover,
/// the sharpest first, up to `zoom`: as their triangles go, as the land is drawn
fn surface(terrains: &HashMap<TileId, Arc<TileTerrain>>, zoom: u8, world: [f64; 2]) -> Option<f32> {
    if terrains.is_empty() {
        return None;
    }
    (0..=zoom).rev().find_map(|z| {
        let n = f64::from(1u32 << z);
        let last = (1u32 << z) - 1;
        let index = |v: f64| ((v * n).floor().max(0.0) as u32).min(last);
        let terrain = terrains.get(&TileId {
            z,
            x: index(world[0]),
            y: index(world[1]),
        })?;
        let TileId { z, x, y } = terrain.id;
        let n = f64::from(1u32 << z);
        let (u, v) = (world[0] * n - f64::from(x), world[1] * n - f64::from(y));
        Some(terrain.height_at_uv(u as f32, v as f32))
    })
}

/// The tile of a lower zoom that holds a tile; itself at its zoom or higher
fn ancestor(id: TileId, z: u8) -> TileId {
    let up = id.z.saturating_sub(z);
    TileId {
        z: id.z - up,
        x: id.x >> up,
        y: id.y >> up,
    }
}

/// The vector tile a part of the map is painted from: its own, or the last zoom's that holds it
fn source(id: TileId, server: &TileServer) -> TileId {
    ancestor(id, server.max_zoom)
}

/// Forgets the tiles used the longest ago, down to `kept`
fn forget<K: Copy + Eq + std::hash::Hash, T>(
    tiles: &mut HashMap<K, (T, u64)>,
    kept: usize,
    frame: u64,
) {
    if tiles.len() <= kept {
        return;
    }
    let mut by_use: Vec<(u64, K)> = tiles
        .iter()
        .filter(|(_, (_, used))| *used < frame)
        .map(|(id, (_, used))| (*used, *id))
        .collect();
    by_use.sort_unstable_by_key(|(used, _)| *used);
    for (_, id) in by_use.into_iter().take(tiles.len() - kept) {
        tiles.remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tiles_used_the_longest_ago_are_forgotten() {
        let id = |x: u32| TileId { z: 10, x, y: 0 };
        let mut tiles: HashMap<TileId, ((), u64)> =
            (0..10).map(|x| (id(x), ((), u64::from(x)))).collect();
        forget(&mut tiles, 4, 10);
        assert_eq!(tiles.len(), 4);
        assert!((6..10).all(|x| tiles.contains_key(&id(x))));
        forget(&mut tiles, 8, 10);
        assert_eq!(tiles.len(), 4);
    }

    #[test]
    fn the_tiles_drawn_now_are_kept_past_the_limit() {
        let id = |x: u32| TileId { z: 10, x, y: 0 };
        let mut tiles: HashMap<TileId, ((), u64)> = (0..10)
            .map(|x| (id(x), ((), if x < 6 { 7 } else { 3 })))
            .collect();
        forget(&mut tiles, 4, 7);
        assert_eq!(tiles.len(), 6);
        assert!((0..6).all(|x| tiles.contains_key(&id(x))));
    }

    #[test]
    fn a_tile_is_held_by_one_of_each_lower_zoom() {
        let id = TileId {
            z: 12,
            x: 2101,
            y: 1403,
        };
        assert_eq!(ancestor(id, 12), id);
        assert_eq!(ancestor(id, 15), id);
        assert_eq!(
            ancestor(id, 9),
            TileId {
                z: 9,
                x: 262,
                y: 175
            }
        );
    }

    #[test]
    fn the_land_takes_the_elevation_tile_with_a_pixel_a_cell_or_the_nearest_above() {
        let store = Store::new(&egui::Context::default());
        let server = TileServer {
            url: String::new(),
            credit: String::new(),
            credit_url: String::new(),
            tile_size: 256,
            max_zoom: 15,
        };
        let id = TileId {
            z: 16,
            x: 33000,
            y: 22000,
        };
        // 256 pixels for 32 cells: three zooms up
        let Heights::Want(dem) = store.heights(id, Some(&server), 32) else {
            panic!("no heights yet");
        };
        assert_eq!(dem, ancestor(id, 13));
        // Past the server's last zoom: its last
        let deep = TileId {
            z: 20,
            x: 33000 << 4,
            y: 22000 << 4,
        };
        let Heights::Want(dem) = store.heights(deep, Some(&server), 32) else {
            panic!("no heights yet");
        };
        assert_eq!(dem.z, 15);
        // Without elevation: at sea level at once
        // 256 pixels for 64 cells, as tiles of 256 pixels have: two zooms up
        let Heights::Want(dem) = store.heights(id, Some(&server), cells_for(256)) else {
            panic!("no heights yet");
        };
        assert_eq!(dem, ancestor(id, 14));
        assert!(matches!(store.heights(id, None, 32), Heights::Ready(None)));
    }

    #[test]
    fn a_part_of_the_map_drawn_from_an_ancestor_is_painted_at_its_own_zoom() {
        let mut store = Store::new(&egui::Context::default());
        let server = TileServer {
            url: String::new(),
            credit: String::new(),
            credit_url: String::new(),
            tile_size: 512,
            max_zoom: 14,
        };
        let sources = Sources {
            elevation: None,
            skin: Skin::Map(&server, Palette::Dark, 1.0),
        };
        let clip = TileId {
            z: 16,
            x: 33000,
            y: 22000,
        };
        // Only the vector tile two zooms above the clip's own source is there
        let loaded = ancestor(clip, 12);
        let vector = VectorTile {
            drawing: Arc::new(Default::default()),
            footprints: None,
        };
        store.vectors.insert(loaded, (Arc::new(vector), 0));
        let piece = Piece {
            tile: ancestor(clip, 11),
            clip,
        };
        let Some(Draped::Map(map)) = store.skin(piece, &sources, 1) else {
            panic!("no part of the map");
        };
        // The clip's own area at its zoom, from the sharpest vector tile there
        assert_eq!((map.id, map.source), (clip, loaded));
        // Once its own vector tile comes, painted from it
        let own = ancestor(clip, 14);
        let vector = VectorTile {
            drawing: Arc::new(Default::default()),
            footprints: None,
        };
        store.vectors.insert(own, (Arc::new(vector), 0));
        let Some(Draped::Map(map)) = store.skin(piece, &sources, 2) else {
            panic!("no part of the map");
        };
        assert_eq!(map.source, own);
    }
}
