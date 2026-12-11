//! The tiles of land a view draws, chosen from its camera as MapLibre chooses its tiles: a
//! quadtree from a few tiles around where the camera looks, each split while its pixels look
//! larger than about one of the screen, out to where the land fades into the background. The
//! host fetches what the tiles chosen need, and forgets what no view uses: the land is there
//! wherever the camera goes. A tile not there yet is drawn as the part of its nearest ancestor
//! that is over it, until it comes.

use std::collections::HashSet;
use std::sync::Arc;

use crate::camera::{OrbitCamera, FOV_Y};
use crate::geo::{mercator, Local, TileId};
use crate::imagery::mips;
use crate::globe::Globe;
use crate::math::{self, DVec3, Vec3};
use crate::vector::drawing::Drawing;
use crate::vector::style::Palette;

/// Pixels of the screen a pixel of a tile may cover before the tile is split: a little over one,
/// as the land seen aslant shows its pixels shorter than they are
const SPLIT: f32 = 1.25;
/// The most tiles a view draws: enough for a screen of 4K looking far
pub const MOST: usize = 160;
/// Zooms below a tile not there yet whose tiles there are drawn in its place, as the view
/// zooms out from them
const KEPT_BELOW: u8 = 2;
/// How much wider than the view the tiles go, so that those just out of it are there when the
/// camera turns
const MARGIN: f32 = 1.15;
/// Meters above and below the camera's target the land is taken to be where its heights aren't
/// known yet
const UNKNOWN: f32 = 300.0;

/// A tile of imagery, decoded, with its mipmaps
#[derive(Debug, Clone)]
pub struct ImageTile {
    pub id: TileId,
    pub size: u32,
    pub rgba: Vec<u8>,
    pub mips: Vec<(u32, u32, Vec<u8>)>,
}

impl ImageTile {
    /// The tile from its encoded image (JPEG, PNG, WebP); none if it doesn't decode or isn't
    /// square
    pub fn decode(id: TileId, bytes: &[u8]) -> Option<ImageTile> {
        let image = image::load_from_memory(bytes).ok()?.to_rgba8();
        let size = image.width();
        if size == 0 || image.height() != size {
            return None;
        }
        let rgba = image.into_raw();
        let mips = mips(size, size, &rgba);
        Some(ImageTile {
            id,
            size,
            rgba,
            mips,
        })
    }

    /// Its color at a place, from the pixel there; none out of the tile
    pub fn color_at(&self, lat: f64, lon: f64) -> Option<[u8; 3]> {
        let (x, y) = mercator(lat, lon);
        let n = f64::from(1u32 << self.id.z);
        let size = f64::from(self.size);
        let (px, py) = (
            (x * n - f64::from(self.id.x)) * size,
            (y * n - f64::from(self.id.y)) * size,
        );
        if !(0.0..size).contains(&px) || !(0.0..size).contains(&py) {
            return None;
        }
        let at = (py as usize * self.size as usize + px as usize) * 4;
        Some([self.rgba[at], self.rgba[at + 1], self.rgba[at + 2]])
    }
}

/// A part of the map: a tile painted from the drawing of a vector tile, its own or the one of
/// a lower zoom that holds it, when the vector tiles stop before its zoom
#[derive(Debug, Clone)]
pub struct MapTile {
    pub id: TileId,
    /// The vector tile it is painted from
    pub source: TileId,
    pub drawing: Arc<Drawing>,
    pub palette: Palette,
    /// Pixels of the screen for one of the map's: its lines as wide on every screen
    pub scale: f32,
}

/// A tile drawn on the land
#[derive(Debug, Clone)]
pub enum Draped {
    Image(Arc<ImageTile>),
    Map(Arc<MapTile>),
}

impl Draped {
    pub fn id(&self) -> TileId {
        match self {
            Draped::Image(tile) => tile.id,
            Draped::Map(tile) => tile.id,
        }
    }

    /// Whether it is the very same tile, not one like it
    pub fn same(&self, other: &Draped) -> bool {
        match (self, other) {
            (Draped::Image(a), Draped::Image(b)) => Arc::ptr_eq(a, b),
            (Draped::Map(a), Draped::Map(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// A tile seen from the camera: the pixels of the screen one of its pixels covers, and how
/// far it is
struct Measured {
    id: TileId,
    on_screen: f32,
    distance: f32,
}

impl PartialEq for Measured {
    fn eq(&self, other: &Self) -> bool {
        self.on_screen == other.on_screen
    }
}

impl Eq for Measured {}

impl PartialOrd for Measured {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Measured {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.on_screen.total_cmp(&other.on_screen)
    }
}

/// What a view sees: its camera and its size in pixels, the frame its camera is in, and how far
/// from the camera's target the land goes before it is gone into the background
#[derive(Debug, Clone, Copy)]
pub struct Sight<'a> {
    pub camera: &'a OrbitCamera,
    pub size: [u32; 2],
    pub local: &'a Local,
    pub reach: f32,
    /// How far the view is on the globe: see [`crate::globe`]
    pub globe: f32,
}

/// A part of the land drawn: a tile's terrain and texture, over the area of itself or of one of
/// its descendants
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Piece {
    /// The tile whose terrain and texture are drawn
    pub tile: TileId,
    /// The tile whose area is drawn: the same, or one of its descendants that isn't there yet
    pub clip: TileId,
}

impl Piece {
    /// The area drawn, in the texture coordinates of the tile: its west, north, east and south
    /// edges, from 0 to 1 from its north-west corner
    pub fn rect(&self) -> [f32; 4] {
        let depth = self.clip.z.saturating_sub(self.tile.z);
        let n = f64::from(1u32 << depth);
        let x = f64::from(self.clip.x) - f64::from(self.tile.x) * n;
        let y = f64::from(self.clip.y) - f64::from(self.tile.y) * n;
        [
            (x / n) as f32,
            (y / n) as f32,
            ((x + 1.0) / n) as f32,
            ((y + 1.0) / n) as f32,
        ]
    }
}

/// The tiles a view chooses: the parts it draws, and the tiles it wants that aren't there, the
/// first to fetch first
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Chosen {
    pub draw: Vec<Piece>,
    pub want: Vec<TileId>,
}

/// The tiles a view draws, of `tile_size` pixels up to `max_zoom`: `ready` tells those whose
/// terrain and texture are there, and `heights` the lowest and highest points of those whose
/// heights are known. The few coarse tiles the quadtree starts from are wanted first, so that
/// the land shows soon, then the tiles it ends with, the nearest first.
pub fn choose(
    sight: &Sight,
    tile_size: u32,
    max_zoom: u8,
    ready: impl Fn(TileId) -> bool,
    heights: impl Fn(TileId) -> Option<(f32, f32)>,
) -> Chosen {
    let camera = sight.camera;
    let target = camera.target;
    let globe = Globe {
        local: *sight.local,
        transition: sight.globe,
        at: [target[0], target[1]],
    };
    let [x, y] = sight.local.to_world(target[0], target[1]);
    // The tiles the quadtree starts from: one or a few, each as wide as all the land seen
    let meters_across = Local::at_world([x, y]).meters();
    let reach = f64::from(sight.reach.max(1.0)) / meters_across;
    let base_zoom = (-(2.0 * reach).log2())
        .floor()
        .clamp(0.0, f64::from(max_zoom)) as u8;
    let n = f64::from(1u32 << base_zoom);
    let count = 1i64 << base_zoom;
    let row = |v: f64| ((v * n).floor() as i64).clamp(0, count - 1) as u32;
    // Across the antimeridian, the columns on the other side of the world
    let column = |v: f64| (v * n).floor() as i64;
    let mut base = Vec::new();
    for ty in row(y - reach)..=row(y + reach) {
        let (first, last) = (column(x - reach), column(x + reach));
        for tx in first..=last.min(first + count - 1) {
            base.push(TileId {
                z: base_zoom,
                x: tx.rem_euclid(count) as u32,
                y: ty,
            });
        }
    }

    let view_proj = camera.view_projection(sight.size[0] as f32 / sight.size[1].max(1) as f32);
    let eye = camera.eye();
    // Meters a pixel of the screen covers at a meter from the eye
    let per_meter = 2.0 * (FOV_Y / 2.0).tan() / sight.size[1].max(1) as f32;
    // The heights of a tile, or of its nearest ancestor that has them
    let bounds = |id: TileId| -> (f32, f32) {
        let mut at = Some(id);
        while let Some(tile) = at {
            if let Some(known) = heights(tile) {
                return known;
            }
            at = tile.parent();
        }
        (target[2] as f32 - UNKNOWN, target[2] as f32 + UNKNOWN)
    };
    // How a tile looks: none out of the view or beyond the land's reach, else the pixels of
    // the screen one of its pixels covers, and its distance
    let measure = |id: TileId| -> Option<Measured> {
        let [west, north, east, south] = sight.local.tile_edges(id);
        let near = [
            target[0].clamp(west, east) - target[0],
            target[1].clamp(south, north) - target[1],
        ];
        if near[0].hypot(near[1]) > f64::from(sight.reach) {
            return None;
        }
        let (lo, hi) = bounds(id);
        // Its corners, the middle of its sides, and its points nearest the eye and the target,
        // on the globe as far as the view is: from the eye, as the view projection takes them.
        // On the globe, a tile wider than the land seen to the horizon has all its corners
        // past it: its points under the camera keep it.
        let mid = ((west + east) / 2.0, (south + north) / 2.0);
        let inside = |p: DVec3| (p[0].clamp(west, east), p[1].clamp(south, north));
        let points: Vec<DVec3> = [lo - 2.0, hi + 2.0]
            .into_iter()
            .flat_map(|z| {
                [
                    (west, south),
                    (east, south),
                    (west, north),
                    (east, north),
                    (mid.0, south),
                    (mid.0, north),
                    (west, mid.1),
                    (east, mid.1),
                    inside(eye),
                    inside(target),
                ]
                .map(|(x, y)| [x, y, f64::from(z)])
            })
            .collect();
        // The tiles of the first zooms are as wide as the globe: always in the view
        let wide = id.z <= 2 && globe.transition > 0.0;
        // At the top or the bottom of the world's square, on the globe, its cap up to the pole
        // as well: in the view while the tile itself is out of it
        let last = (1u32 << id.z) - 1;
        // as the land draws it: out from the edge of the square as the view turns into it,
        // from half way
        let t = ((f64::from(globe.transition) - 0.5) / 0.5).clamp(0.0, 1.0);
        let out = t * t * (3.0 - 2.0 * t);
        let pole = match id.y {
            _ if out <= 0.0 => None,
            0 => Some(-out),
            y if y == last => Some(1.0 + out),
            _ => None,
        };
        let cap: Vec<DVec3> = pole
            .into_iter()
            .flat_map(|pole| {
                let [x0, _] = sight.local.to_world(west, mid.1);
                let [x1, _] = sight.local.to_world(east, mid.1);
                [x0, (x0 + x1) / 2.0, x1].map(|x| {
                    let [east, north] = sight.local.from_world([x, pole]);
                    [east, north, f64::from(lo)]
                })
            })
            .collect();
        // On the far side of the globe, past its horizon
        if !wide && !points.iter().chain(&cap).any(|&p| globe.faces(camera, p)) {
            return None;
        }
        let corners: Vec<Vec3> = points
            .iter()
            .map(|&p| math::between(eye, globe.bend(p)))
            .collect();
        let seen: Vec<Vec3> = cap
            .iter()
            .map(|&p| math::between(eye, globe.bend(p)))
            .chain(corners.iter().copied())
            .collect();
        if !wide && !in_view(&view_proj, &seen) {
            return None;
        }
        // From the eye to the nearest point of the tile's box; on the globe, to the nearest of
        // its points
        let nearest = [
            eye[0].clamp(west, east),
            eye[1].clamp(south, north),
            eye[2].clamp(f64::from(lo), f64::from(hi)),
        ];
        let distance = corners
            .iter()
            .map(|&c| math::length(c))
            .fold(math::length(math::between(eye, globe.bend(nearest))), f32::min)
            .max(0.1);
        // Its meters in the view's frame, those of Mercator at the view's latitude; on the
        // globe, its own at its side nearest the equator, as wide as the sphere has it: a tile
        // toward the equator from a view near a pole is many times wider than Mercator says
        let n = f64::from(1u32 << id.z);
        let equator = 0.5f64.clamp(f64::from(id.y) / n, f64::from(id.y + 1) / n);
        let own = Local::at_world([0.0, equator]).meters() / sight.local.meters();
        let scale = 1.0 + (own - 1.0) * f64::from(globe.transition);
        let pixel = ((east - west) * scale) as f32 / tile_size as f32;
        Some(Measured {
            id,
            on_screen: pixel / (distance * per_meter),
            distance,
        })
    };

    // The tile that looks the coarsest split first, so that the tiles there may be go where
    // the camera looks: near it, not over the far land
    let mut open: std::collections::BinaryHeap<Measured> =
        base.iter().filter_map(|&id| measure(id)).collect();
    let mut leaves: Vec<(TileId, f32)> = Vec::new();
    while let Some(top) = open.pop() {
        let room = open.len() + leaves.len() + 4 <= MOST;
        if top.on_screen <= SPLIT || !room {
            leaves.push((top.id, top.distance));
            leaves.extend(open.drain().map(|m| (m.id, m.distance)));
            break;
        }
        if top.id.z >= max_zoom {
            leaves.push((top.id, top.distance));
            continue;
        }
        open.extend(top.id.children().into_iter().filter_map(measure));
    }
    leaves.sort_by(|a, b| a.1.total_cmp(&b.1));

    let mut chosen = Chosen::default();
    for &id in base.iter().chain(leaves.iter().map(|(id, _)| id)) {
        if !ready(id) && !chosen.want.contains(&id) {
            chosen.want.push(id);
        }
    }
    // Each tile as itself; else as its sharper tiles there, as the view zooms out from them;
    // else as the part of its nearest ancestor there over it
    let mut pieces: HashSet<Piece> = HashSet::new();
    for &(clip, _) in &leaves {
        cover(clip, KEPT_BELOW, &ready, &mut pieces);
    }
    chosen.draw = merged(pieces);
    chosen
}

/// Covers a tile with what is there: itself; else, as MapLibre keeps a tile's children while
/// it comes, those of its descendants down `depth` zooms that are there, each part of it
/// without them from its nearest ancestor there; else all of it from that ancestor. Zooming
/// out would otherwise show the land sharp a moment ago coarser than it was, until its tiles
/// come.
fn cover(id: TileId, depth: u8, ready: &impl Fn(TileId) -> bool, pieces: &mut HashSet<Piece>) {
    if ready(id) {
        pieces.insert(Piece { tile: id, clip: id });
        return;
    }
    if depth > 0 && any_below(id, depth, ready) {
        for child in id.children() {
            cover(child, depth - 1, ready, pieces);
        }
        return;
    }
    let mut at = id.parent();
    while let Some(tile) = at {
        if ready(tile) {
            pieces.insert(Piece { tile, clip: id });
            return;
        }
        at = tile.parent();
    }
}

/// Whether some descendant of a tile down `depth` zooms is there
fn any_below(id: TileId, depth: u8, ready: &impl Fn(TileId) -> bool) -> bool {
    depth > 0
        && id
            .children()
            .into_iter()
            .any(|child| ready(child) || any_below(child, depth - 1, ready))
}

/// For each part drawn, the parts on its north, east, south and west as large as it or larger:
/// those whose edge it shares whole. Where smaller ones are there, none: they share the edge.
pub fn neighbors(draw: &[Piece]) -> Vec<[Option<usize>; 4]> {
    let at: std::collections::HashMap<TileId, usize> = draw
        .iter()
        .enumerate()
        .map(|(index, piece)| (piece.clip, index))
        .collect();
    draw.iter()
        .map(|piece| {
            let TileId { z, x, y } = piece.clip;
            let last = (1u32 << z) - 1;
            let sides = [
                (y > 0).then(|| (x, y - 1)),
                (x < last).then(|| (x + 1, y)),
                (y < last).then(|| (x, y + 1)),
                (x > 0).then(|| (x - 1, y)),
            ];
            sides.map(|side| {
                let (x, y) = side?;
                let mut tile = Some(TileId { z, x, y });
                while let Some(id) = tile {
                    if let Some(&index) = at.get(&id) {
                        return Some(index);
                    }
                    tile = id.parent();
                }
                None
            })
        })
        .collect()
}

/// The parts of a same tile over four tiles side by side, drawn as one over the tile they make
fn merged(mut pieces: HashSet<Piece>) -> Vec<Piece> {
    loop {
        let found = pieces.iter().find_map(|piece| {
            let parent = piece.clip.parent()?;
            let whole = parent.z >= piece.tile.z
                && parent.children().iter().all(|&clip| {
                    pieces.contains(&Piece {
                        tile: piece.tile,
                        clip,
                    })
                });
            whole.then_some((piece.tile, parent))
        });
        let Some((tile, parent)) = found else {
            break;
        };
        for clip in parent.children() {
            pieces.remove(&Piece { tile, clip });
        }
        pieces.insert(Piece { tile, clip: parent });
    }
    let mut pieces: Vec<Piece> = pieces.into_iter().collect();
    // In the same order from a frame to the next, as long as they are the same
    pieces.sort_unstable();
    pieces
}

/// Whether some of a box, by its corners, may be in the view, or just out of it
fn in_view(view_proj: &math::Mat4, corners: &[Vec3]) -> bool {
    let clips: Vec<[f32; 4]> = corners.iter().map(|&c| view_proj.transform(c)).collect();
    // Out if all the corners are beyond one plane of the view
    let beyond = |plane: &dyn Fn(&[f32; 4]) -> bool| clips.iter().all(plane);
    !(beyond(&|c| c[0] < -c[3] * MARGIN)
        || beyond(&|c| c[0] > c[3] * MARGIN)
        || beyond(&|c| c[1] < -c[3] * MARGIN)
        || beyond(&|c| c[1] > c[3] * MARGIN)
        || beyond(&|c| c[2] > c[3])
        || beyond(&|c| c[3] <= 0.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::tile_area;

    fn local() -> Local {
        Local::new(45.0, 6.0)
    }

    fn sight<'a>(camera: &'a OrbitCamera, local: &'a Local) -> Sight<'a> {
        Sight {
            camera,
            size: [1600, 1000],
            local,
            reach: 6000.0,
            globe: 0.0,
        }
    }

    #[test]
    fn a_part_knows_the_parts_as_large_or_larger_beside_it() {
        let id = |z: u8, x: u32, y: u32| TileId { z, x, y };
        let piece = |clip: TileId| Piece { tile: clip, clip };
        // Two tiles of 11 side by side, the west one split in four tiles of 12
        let draw = [
            piece(id(11, 11, 10)),
            piece(id(12, 20, 20)),
            piece(id(12, 21, 20)),
            piece(id(12, 20, 21)),
            piece(id(12, 21, 21)),
        ];
        let near = neighbors(&draw);
        // The large tile has smaller ones on its west: they share its edge, none for it
        assert_eq!(near[0], [None, None, None, None]);
        // The north-east one of 12 has the large one on its east, and its sisters
        assert_eq!(near[2], [None, Some(0), Some(4), Some(1)]);
        assert_eq!(near[3], [Some(1), Some(4), None, None]);
    }

    #[test]
    fn on_the_globe_low_over_the_land_the_tiles_under_the_camera_are_drawn() {
        // Seen low from tens of kilometers: the first tiles are thousands of kilometers wide,
        // their corners all past the horizon
        let local = local();
        for distance in [16_000.0, 40_000.0, 270_000.0] {
            let camera = OrbitCamera {
                target: [0.0, 0.0, 2000.0],
                yaw: 0.0,
                pitch: 0.15,
                distance,
            };
            let chosen = choose(
                &Sight {
                    reach: distance * 14.0,
                    globe: 1.0,
                    ..sight(&camera, &local)
                },
                256,
                19,
                |_| true,
                |_| Some((0.0, 3000.0)),
            );
            assert!(!chosen.draw.is_empty(), "{distance}");
        }
    }

    #[test]
    fn on_the_globe_from_near_a_pole_the_land_is_as_sharp_as_from_elsewhere() {
        // The whole globe seen from straight above: from a place at 40°, and from one near
        // the pole, where Mercator's meters are many times smaller than the land's
        let deepest = |lat: f64| {
            let local = Local::new(lat, 0.0);
            let camera = OrbitCamera::top([0.0; 3], 14_000_000.0);
            let chosen = choose(
                &Sight {
                    reach: 1e9,
                    globe: 1.0,
                    ..sight(&camera, &local)
                },
                256,
                19,
                |_| true,
                |_| Some((0.0, 0.0)),
            );
            chosen.draw.iter().map(|piece| piece.clip.z).max().unwrap()
        };
        let (mid, pole) = (deepest(40.0), deepest(84.0));
        assert!(pole + 1 >= mid, "{pole} {mid}");
    }

    #[test]
    fn on_the_globe_with_the_pole_in_view_the_caps_of_the_tiles_out_of_it_are_drawn() {
        // Over 84° north, the pole in the view: all the way round it, the tiles of the top row
        // whose caps meet there, those out of the view as well
        let local = Local::new(84.0, 0.0);
        let camera = OrbitCamera::top([0.0; 3], 2_000_000.0);
        let chosen = choose(
            &Sight {
                reach: 1e9,
                globe: 1.0,
                ..sight(&camera, &local)
            },
            256,
            19,
            |_| true,
            |_| Some((0.0, 0.0)),
        );
        let around: f64 = chosen
            .draw
            .iter()
            .filter(|piece| piece.clip.y == 0)
            .map(|piece| 1.0 / f64::from(1u32 << piece.clip.z))
            .sum();
        assert!((around - 1.0).abs() < 1e-9, "{around} of the way round");
    }

    #[test]
    fn a_tile_has_four_children_inside_it() {
        let id = TileId {
            z: 15,
            x: 16_930,
            y: 11_720,
        };
        let area = tile_area(id);
        assert!(area.north > area.south && area.east > area.west);
        for child in id.children() {
            let inner = tile_area(child);
            assert_eq!(child.parent(), Some(id));
            assert!(inner.south >= area.south - 1e-9 && inner.north <= area.north + 1e-9);
            assert!(inner.west >= area.west - 1e-9 && inner.east <= area.east + 1e-9);
        }
    }

    #[test]
    fn the_nearer_the_camera_the_sharper_the_tiles() {
        let local = local();
        let zooms = |distance: f32| {
            let camera = OrbitCamera::top([0.0; 3], distance);
            let chosen = choose(
                &sight(&camera, &local),
                256,
                19,
                |_| true,
                |_| Some((0.0, 0.0)),
            );
            let z: Vec<u8> = chosen.draw.iter().map(|p| p.clip.z).collect();
            (z.iter().copied().min(), z.iter().copied().max(), chosen)
        };
        let (_, far, _) = zooms(3000.0);
        let (near_lo, near, close) = zooms(600.0);
        assert!(near > far, "{near:?} {far:?}");
        assert_eq!(near_lo, near, "one zoom over a flat view from the top");
        assert!(close.draw.len() <= MOST && !close.draw.is_empty());
        // All there: each tile drawn as itself, nothing wanted
        assert!(close.want.is_empty());
        assert!(close.draw.iter().all(|p| p.tile == p.clip));
        // A pixel of the tiles looks about one pixel of the screen
        let area = tile_area(close.draw[0].clip);
        let width = area.size().0 as f32;
        let per_pixel = 600.0 * 2.0 * (FOV_Y / 2.0).tan() / 1000.0;
        let on_screen = width / 256.0 / per_pixel;
        assert!((0.5..=SPLIT).contains(&on_screen), "{on_screen}");
    }

    #[test]
    fn the_land_goes_on_to_its_reach_coarser_with_the_distance() {
        let local = local();
        // Low over the land, looking toward the horizon
        let camera = OrbitCamera {
            target: [0.0; 3],
            yaw: 0.0,
            pitch: 0.25,
            distance: 120.0,
        };
        let sight = sight(&camera, &local);
        let chosen = choose(&sight, 256, 19, |_| true, |_| Some((0.0, 0.0)));
        assert!(chosen.draw.len() <= MOST);
        let zooms: Vec<u8> = chosen.draw.iter().map(|p| p.clip.z).collect();
        let (lo, hi) = (*zooms.iter().min().unwrap(), *zooms.iter().max().unwrap());
        assert!(hi >= 18 && lo <= 14, "{lo} {hi}");
        // None beyond the reach
        for piece in &chosen.draw {
            let area = tile_area(piece.clip);
            let [west, south] = local.to_local(area.south, area.west);
            let [east, north] = local.to_local(area.north, area.east);
            let near = (0.0f64.clamp(west, east)).hypot(0.0f64.clamp(south, north));
            assert!(near <= f64::from(sight.reach), "{piece:?}");
        }
        // Anywhere: far from where the scene is measured from, the land is there too
        let mut away = camera;
        away.target = [250_000.0, -120_000.0, 800.0];
        let far = choose(
            &Sight {
                camera: &away,
                ..sight
            },
            256,
            19,
            |_| true,
            |_| None,
        );
        assert!(!far.draw.is_empty());
    }

    #[test]
    fn zooming_out_the_sharper_tiles_there_stand_in_for_the_coarser_ones_to_come() {
        let local = local();
        let heights = |_: TileId| Some((0.0, 0.0));
        // Close, everything there
        let near = OrbitCamera::top([0.0; 3], 600.0);
        let close = choose(&sight(&near, &local), 256, 19, |_| true, heights);
        let z = close.draw[0].clip.z;
        let sharp: HashSet<TileId> = close.draw.iter().map(|p| p.tile).collect();
        // Farther: its tiles one zoom up aren't there, only the sharper ones and the far coarse
        let far = OrbitCamera::top([0.0; 3], 1200.0);
        let ready = |id: TileId| sharp.contains(&id) || id.z <= z - 4;
        let out = choose(&sight(&far, &local), 256, 19, ready, heights);
        // Where the sharp tiles were seen, they are drawn as themselves, not from far up
        let kept = out.draw.iter().filter(|p| sharp.contains(&p.clip)).count();
        assert!(
            kept > close.draw.len() / 2,
            "{kept} of {}",
            close.draw.len()
        );
        assert!(out
            .draw
            .iter()
            .filter(|p| sharp.contains(&p.clip))
            .all(|p| p.tile == p.clip));
        // A tile with none of its own below falls to the coarse one over it
        assert!(out
            .draw
            .iter()
            .all(|p| p.tile == p.clip || p.tile.z <= z - 4));
    }

    #[test]
    fn a_tile_not_there_is_drawn_as_the_part_of_its_ancestor_over_it() {
        let local = local();
        let camera = OrbitCamera::top([0.0; 3], 600.0);
        let sight = sight(&camera, &local);
        let heights = |_: TileId| Some((0.0, 0.0));
        let all = choose(&sight, 256, 19, |_| true, heights);
        let z = all.draw[0].clip.z;
        // Nothing there: nothing drawn, the coarse tiles wanted first, then all of those seen
        let none = choose(&sight, 256, 19, |_| false, heights);
        assert!(none.draw.is_empty());
        assert!(none.want[0].z < z - 2);
        for piece in &all.draw {
            assert!(none.want.contains(&piece.clip));
        }
        // Only the tiles two zooms up: each drawn over its tiles seen, in fewer parts where
        // they are side by side
        let up = |id: TileId| id.parent().unwrap().parent().unwrap();
        let there: Vec<TileId> = all.draw.iter().map(|p| up(p.clip)).collect();
        let some = choose(&sight, 256, 19, |id| there.contains(&id), heights);
        assert!(!some.draw.is_empty());
        assert!(some
            .draw
            .iter()
            .all(|p| p.tile.z == z - 2 && p.clip.z >= z - 2));
        assert!(some.draw.iter().any(|p| p.clip.z < z));
        assert!(some.draw.len() < all.draw.len());
        // One tile missing among its brothers: the three as themselves, and the part of their
        // parent over the fourth
        let missing = all.draw[all.draw.len() / 2].clip;
        let parent = missing.parent().unwrap();
        let ready = |id: TileId| id != missing && (id.z <= z);
        let one = choose(&sight, 256, 19, ready, heights);
        assert!(one.draw.contains(&Piece {
            tile: parent,
            clip: missing
        }));
        for brother in parent.children().into_iter().filter(|&b| b != missing) {
            if all.draw.iter().any(|p| p.clip == brother) {
                assert!(one.draw.contains(&Piece {
                    tile: brother,
                    clip: brother
                }));
            }
        }
        assert_eq!(one.want, vec![missing]);
    }

    #[test]
    fn a_part_is_drawn_from_the_texture_of_its_tile_over_its_area() {
        let tile = TileId { z: 10, x: 4, y: 6 };
        assert_eq!(Piece { tile, clip: tile }.rect(), [0.0, 0.0, 1.0, 1.0]);
        // Two zooms down, the second column and the last row
        let clip = TileId {
            z: 12,
            x: 4 * 4 + 1,
            y: 6 * 4 + 3,
        };
        assert_eq!(Piece { tile, clip }.rect(), [0.25, 0.75, 0.5, 1.0]);
    }
}
