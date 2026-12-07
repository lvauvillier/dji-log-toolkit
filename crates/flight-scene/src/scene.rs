//! What the scene draws, as plain geometry: the ground of the area with its imagery, the track at
//! its height with a curtain down to the ground, and the models of the aircraft and of the home
//! point. Heights are meters above the ground at the takeoff, which is at zero.

use crate::geo::{Area, Local};
use crate::imagery::Imagery;
use crate::math::{self, Vec3};
use crate::terrain::{ElevationTiles, Heightmap};

/// A vertex of the terrain
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct TerrainVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}

/// A vertex of a lit model, or of something flat with `normal` zero
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct SolidVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// sRGB, alpha not premultiplied
    pub color: [u8; 4],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mesh<V> {
    pub vertices: Vec<V>,
    pub indices: Vec<u32>,
}

impl<V> Default for Mesh<V> {
    fn default() -> Self {
        Mesh {
            vertices: Vec::new(),
            indices: Vec::new(),
        }
    }
}

/// The ground of the area, ready to draw: built once per flight, off the UI thread
#[derive(Debug, Clone)]
pub struct Ground {
    pub area: Area,
    /// Where east and north are measured from: the takeoff
    pub local: Local,
    /// Meters above sea level of the ground at the takeoff, the scene's zero
    pub base: f32,
    pub heightmap: Heightmap,
    pub terrain: Mesh<TerrainVertex>,
    /// The sides of the block of ground, down to below its lowest point
    pub sides: Mesh<SolidVertex>,
    pub imagery: Option<Imagery>,
}

/// The color of the sides of the block of ground
const SIDES: [u8; 4] = [0x1c, 0x1e, 0x22, 0xff];

impl Ground {
    /// The ground of the area from its heights and imagery, with the takeoff at the origin
    pub fn new(
        area: Area,
        heightmap: Heightmap,
        imagery: Option<Imagery>,
        takeoff: (f64, f64),
    ) -> Ground {
        let local = Local::new(takeoff.0, takeoff.1);
        let base = heightmap.height_at(takeoff.0, takeoff.1);
        let terrain = terrain_mesh(&heightmap, &local, base, imagery.as_ref(), None);
        let bottom = heightmap.lowest() - base - (area.size().0.max(area.size().1) as f32 * 0.03);
        let sides = sides_mesh(&terrain, heightmap.cols, heightmap.rows, bottom);
        Ground {
            area,
            local,
            base,
            heightmap,
            terrain,
            sides,
            imagery,
        }
    }

    /// The height of the ground at a position, above the takeoff
    pub fn ground_at(&self, lat: f64, lon: f64) -> f32 {
        self.heightmap.height_at(lat, lon) - self.base
    }

    /// The height of the ground under a point of the scene
    pub fn ground_at_local(&self, point: Vec3) -> f32 {
        let (lat, lon) = self.local.to_geo(f64::from(point[0]), f64::from(point[1]));
        self.ground_at(lat, lon)
    }

    /// A position at a height above the takeoff, in the scene
    pub fn position(&self, lat: f64, lon: f64, height: f32) -> Vec3 {
        let [east, north] = self.local.to_local(lat, lon);
        [east as f32, north as f32, height]
    }

    /// Half the diagonal of the area, in meters
    pub fn radius(&self) -> f32 {
        let (w, h) = self.area.size();
        ((w * w + h * h).sqrt() / 2.0) as f32
    }

    /// The middle of the area, on the ground
    pub fn center(&self) -> Vec3 {
        let (lat, lon) = self.area.center();
        self.position(lat, lon, self.ground_at(lat, lon))
    }
}

/// Cells of the first ring across the area, on its longer side; each ring has as many across the
/// one inside it, and as many again on each side of it: it is three times as wide
const RING_CELLS: usize = 32;

/// A ring of ground around the area, or around a smaller ring, so that the land goes on to the
/// horizon: three times as wide as what it surrounds, as many cells across, from tiles of lower
/// zooms. Its inner edge takes the heights of what it surrounds, so that the two meet.
#[derive(Debug, Clone)]
pub struct Ring {
    pub area: Area,
    /// What it surrounds
    pub hole: Area,
    pub heightmap: Heightmap,
    pub terrain: Mesh<TerrainVertex>,
    /// The walls of its outer edge
    pub sides: Mesh<SolidVertex>,
    pub imagery: Option<Imagery>,
}

impl Ring {
    /// The area of the ring around `hole`
    pub fn around(hole: Area) -> Area {
        let (width, height) = (hole.east - hole.west, hole.north - hole.south);
        Area {
            south: hole.south - height,
            west: hole.west - width,
            north: hole.north + height,
            east: hole.east + width,
        }
    }

    /// Its cells across its hole: [`RING_CELLS`] on the longer side of the ground's area, and on
    /// the other as many as keep them about square
    fn cells(ground: &Ground) -> (usize, usize) {
        let (width, height) = ground.area.size();
        let other = |a: f64, b: f64| ((RING_CELLS as f64 * a / b).round() as usize).max(4);
        if width >= height {
            (RING_CELLS, other(height, width))
        } else {
            (other(width, height), RING_CELLS)
        }
    }

    /// The ring around `inside`, the heightmap of the ground or of the ring it surrounds. Where
    /// its tiles have no height, the land of `inside` goes on from its edge.
    pub fn new(
        ground: &Ground,
        inside: &Heightmap,
        elevation: Option<&ElevationTiles>,
        imagery: Option<Imagery>,
    ) -> Ring {
        let hole = inside.area;
        let area = Ring::around(hole);
        let (nx, ny) = Ring::cells(ground);
        let (cols, rows) = (3 * nx + 1, 3 * ny + 1);
        let in_hole =
            |col: usize, row: usize| (nx..=2 * nx).contains(&col) && (ny..=2 * ny).contains(&row);
        let mut heightmap = Heightmap {
            area,
            cols,
            rows,
            heights: Vec::with_capacity(cols * rows),
        };
        for row in 0..rows {
            for col in 0..cols {
                let (lat, lon) = heightmap.point(col, row);
                let own = elevation.and_then(|tiles| tiles.height_at(lat, lon));
                let height = match own {
                    Some(h) if !in_hole(col, row) => h,
                    _ => inside.height_at(lat, lon),
                };
                heightmap.heights.push(height);
            }
        }
        let terrain = terrain_mesh(
            &heightmap,
            &ground.local,
            ground.base,
            imagery.as_ref(),
            Some((nx, 2 * nx, ny, 2 * ny)),
        );
        let bottom =
            heightmap.lowest() - ground.base - (area.size().0.max(area.size().1) as f32 * 0.03);
        let sides = sides_mesh(&terrain, cols, rows, bottom);
        Ring {
            area,
            hole,
            heightmap,
            terrain,
            sides,
            imagery,
        }
    }
}

/// The terrain of a heightmap; without the cells from columns `c0` to `c1` and rows `r0` to `r1`
/// when `hole` gives them
fn terrain_mesh(
    map: &Heightmap,
    local: &Local,
    base: f32,
    imagery: Option<&Imagery>,
    hole: Option<(usize, usize, usize, usize)>,
) -> Mesh<TerrainVertex> {
    let (cols, rows) = (map.cols, map.rows);
    let mut positions = Vec::with_capacity(cols * rows);
    let mut uvs = Vec::with_capacity(cols * rows);
    for row in 0..rows {
        for col in 0..cols {
            let (lat, lon) = map.point(col, row);
            let [east, north] = local.to_local(lat, lon);
            positions.push([east as f32, north as f32, map.get(col, row) - base]);
            uvs.push(imagery.map_or([0.0, 0.0], |i| i.uv(lat, lon)));
        }
    }
    let at = |col: usize, row: usize| positions[row * cols + col];
    let mut vertices = Vec::with_capacity(cols * rows);
    for row in 0..rows {
        for col in 0..cols {
            // From the neighbors on both sides
            let (l, r) = (col.saturating_sub(1), (col + 1).min(cols - 1));
            let (n, s) = (row.saturating_sub(1), (row + 1).min(rows - 1));
            let dx = math::sub(at(r, row), at(l, row));
            let dy = math::sub(at(col, n), at(col, s));
            let normal = math::normalize(math::cross(dx, dy));
            vertices.push(TerrainVertex {
                position: at(col, row),
                normal,
                uv: uvs[row * cols + col],
            });
        }
    }
    let mut indices = Vec::with_capacity((cols - 1) * (rows - 1) * 6);
    // The vertices of the hole stay: their heights shape the normals at its edge
    for row in 0..rows - 1 {
        for col in 0..cols - 1 {
            if hole
                .is_some_and(|(c0, c1, r0, r1)| (c0..c1).contains(&col) && (r0..r1).contains(&row))
            {
                continue;
            }
            let i = (row * cols + col) as u32;
            let (right, below) = (i + 1, i + cols as u32);
            // Counterclockwise seen from above: rows go south
            indices.extend([i, below, right, right, below, below + 1]);
        }
    }
    Mesh { vertices, indices }
}

/// Walls along the four edges of the terrain, from its edge down to `bottom`
fn sides_mesh(
    terrain: &Mesh<TerrainVertex>,
    cols: usize,
    rows: usize,
    bottom: f32,
) -> Mesh<SolidVertex> {
    let at = |col: usize, row: usize| terrain.vertices[row * cols + col].position;
    // The edge, clockwise seen from above from the north-west corner, so that the walls face out
    let mut edge = Vec::new();
    edge.extend((0..cols).map(|c| at(c, 0)));
    edge.extend((1..rows).map(|r| at(cols - 1, r)));
    edge.extend((0..cols - 1).rev().map(|c| at(c, rows - 1)));
    edge.extend((0..rows - 1).rev().map(|r| at(0, r)));
    let mut mesh = Mesh::default();
    for pair in edge.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let along = math::sub(b, a);
        let normal = math::normalize([along[1], -along[0], 0.0]);
        let first = mesh.vertices.len() as u32;
        for p in [a, b, [b[0], b[1], bottom], [a[0], a[1], bottom]] {
            mesh.vertices.push(SolidVertex {
                position: p,
                normal,
                color: SIDES,
            });
        }
        mesh.indices
            .extend([first, first + 3, first + 1, first + 1, first + 3, first + 2]);
    }
    mesh
}

/// A point of the track, given by its host
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathPoint {
    /// Seconds since the start of the log
    pub t: f64,
    pub lat: f64,
    pub lon: f64,
    /// Meters above the takeoff
    pub height: f32,
    /// sRGB
    pub color: [u8; 4],
    /// The line breaks before this point: a gap in the log
    pub breaks: bool,
}

/// The track in the scene
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub points: Vec<TrackPoint>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackPoint {
    pub t: f64,
    pub position: Vec3,
    /// The height of the ground under it
    pub ground: f32,
    pub color: [u8; 4],
    pub breaks: bool,
}

impl Track {
    pub fn new(ground: &Ground, path: &[PathPoint]) -> Track {
        let points = path
            .iter()
            .filter(|p| p.lat.is_finite() && p.lon.is_finite())
            .map(|p| {
                let floor = ground.ground_at(p.lat, p.lon);
                // Without a height, along the ground
                let height = if p.height.is_finite() {
                    p.height
                } else {
                    floor
                };
                TrackPoint {
                    t: p.t,
                    position: ground.position(p.lat, p.lon, height),
                    ground: floor,
                    color: p.color,
                    breaks: p.breaks,
                }
            })
            .collect();
        Track { points }
    }

    /// How many of its segments end at or before a time: all of them without one
    pub fn segments_until(&self, until: Option<f64>) -> usize {
        let count = self.points.len().saturating_sub(1);
        match until {
            None => count,
            Some(t) => self.points.partition_point(|p| p.t <= t).saturating_sub(1),
        }
    }

    /// Where the track is at a time, between its points; at a break, at the last point before it
    pub fn position_at(&self, t: f64) -> Option<Vec3> {
        let (first, last) = (self.points.first()?, self.points.last()?);
        if t < first.t || t > last.t {
            return None;
        }
        let next = self
            .points
            .partition_point(|p| p.t <= t)
            .min(self.points.len() - 1);
        let (a, b) = (self.points[next.saturating_sub(1)], self.points[next]);
        if b.breaks || b.t <= a.t || t <= a.t {
            return Some(if t >= b.t { b.position } else { a.position });
        }
        let f = ((t - a.t) / (b.t - a.t)) as f32;
        Some(math::add(
            a.position,
            math::scale(math::sub(b.position, a.position), f),
        ))
    }

    /// Where the aircraft is at a time, between the points of the track; across a break too, on
    /// its dashes, where the log lost it: then also the times of the points on both sides
    pub fn locate(&self, t: f64) -> Option<(Vec3, Option<(f64, f64)>)> {
        let (first, last) = (self.points.first()?, self.points.last()?);
        if t < first.t || t > last.t {
            return None;
        }
        let next = self
            .points
            .partition_point(|p| p.t <= t)
            .min(self.points.len() - 1);
        let (a, b) = (self.points[next.saturating_sub(1)], self.points[next]);
        if b.t <= a.t || t <= a.t || t >= b.t {
            return Some((if t >= b.t { b.position } else { a.position }, None));
        }
        let f = ((t - a.t) / (b.t - a.t)) as f32;
        let position = math::add(
            a.position,
            math::scale(math::sub(b.position, a.position), f),
        );
        Some((position, b.breaks.then_some((a.t, b.t))))
    }

    /// The part flown in the `seconds` up to `now`, fading out with age: from fully opaque at
    /// `now` to transparent `seconds` before, and cut where the track is at those times
    pub fn trail(&self, now: f64, seconds: f64) -> Track {
        let from = now - seconds;
        let fade = |mut p: TrackPoint| {
            let age = ((now - p.t) / seconds).clamp(0.0, 1.0);
            p.color[3] = (f64::from(p.color[3]) * (1.0 - age)).round() as u8;
            p
        };
        // On the segment that ends at index `next`, at a time; none across a break
        let between = |next: usize, t: f64| {
            let (a, b) = (
                *self.points.get(next.checked_sub(1)?)?,
                *self.points.get(next)?,
            );
            if b.breaks || b.t <= a.t {
                return None;
            }
            let f = ((t - a.t) / (b.t - a.t)).clamp(0.0, 1.0) as f32;
            let mix =
                |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * f).round() as u8;
            Some(TrackPoint {
                t,
                position: math::add(
                    a.position,
                    math::scale(math::sub(b.position, a.position), f),
                ),
                ground: a.ground + (b.ground - a.ground) * f,
                color: [
                    mix(a.color[0], b.color[0]),
                    mix(a.color[1], b.color[1]),
                    mix(a.color[2], b.color[2]),
                    mix(a.color[3], b.color[3]),
                ],
                breaks: false,
            })
        };
        let start = self.points.partition_point(|p| p.t <= from);
        let end = self.points.partition_point(|p| p.t <= now);
        let mut points = Vec::new();
        points.extend(between(start, from));
        points.extend(self.points[start..end.max(start)].iter().copied());
        points.extend(between(end, now));
        if let Some(first) = points.first_mut() {
            first.breaks = false;
        }
        Track {
            points: points.into_iter().map(fade).collect(),
        }
    }

    /// The vertices of its segments, each a quad widened on the screen by the shader
    pub fn line_vertices(&self) -> Vec<LineVertex> {
        let mut vertices = Vec::with_capacity(self.points.len() * 4);
        for pair in self.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            // Each end in its point's color, blended along the segment. Across a break, dashes
            // in the color of the side it leaves: the aircraft went from one end to the other,
            // by a way the log doesn't tell.
            let (from, to, dashed) = if b.breaks {
                (a.color, a.color, 1.0)
            } else {
                (a.color, b.color, 0.0)
            };
            for (corner, color) in [
                ([0.0, -1.0], from),
                ([0.0, 1.0], from),
                ([1.0, -1.0], to),
                ([1.0, 1.0], to),
            ] {
                vertices.push(LineVertex {
                    a: a.position,
                    b: b.position,
                    corner,
                    color,
                    dashed,
                });
            }
        }
        vertices
    }

    /// The curtain under each segment, down to the ground: opaque at the top, fading down
    pub fn curtain_vertices(&self, alpha: f32) -> Vec<SolidVertex> {
        let mut vertices = Vec::with_capacity(self.points.len() * 4);
        for pair in self.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            // Across a break, under the dashes: in their color, lighter, as what it shows is
            // guessed
            // Each end as opaque as its point's color allows
            let opacity =
                |color: [u8; 4], share: f32| (alpha * share * f32::from(color[3])).round() as u8;
            let (a_top, b_color, b_top) = if b.breaks {
                (
                    opacity(a.color, 0.5),
                    a.color,
                    opacity(b.color, 0.5).min(opacity(a.color, 0.5)),
                )
            } else {
                (opacity(a.color, 1.0), b.color, opacity(b.color, 1.0))
            };
            let under = |p: TrackPoint| [p.position[0], p.position[1], p.ground.min(p.position[2])];
            let tint = |p: TrackPoint, opacity: u8| [p.color[0], p.color[1], p.color[2], opacity];
            let b_tint = |opacity: u8| [b_color[0], b_color[1], b_color[2], opacity];
            for (position, color) in [
                (a.position, tint(a, a_top)),
                (b.position, b_tint(b_top)),
                (under(b), b_tint(b_top / 6)),
                (under(a), tint(a, a_top / 6)),
            ] {
                vertices.push(SolidVertex {
                    position,
                    normal: [0.0; 3],
                    color,
                });
            }
        }
        vertices
    }
}

/// The indices of quads of four vertices, two triangles each
pub fn quad_indices(quads: usize) -> Vec<u32> {
    (0..quads as u32)
        .flat_map(|q| {
            let i = q * 4;
            [i, i + 1, i + 2, i + 2, i + 1, i + 3]
        })
        .collect()
}

/// The indices of quads whose vertices go around them
pub fn ring_indices(quads: usize) -> Vec<u32> {
    (0..quads as u32)
        .flat_map(|q| {
            let i = q * 4;
            [i, i + 1, i + 2, i, i + 2, i + 3]
        })
        .collect()
}

/// A vertex of a line widened on the screen: its segment, which end and which side it is
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct LineVertex {
    pub a: [f32; 3],
    pub b: [f32; 3],
    /// 0 at `a` and 1 at `b`; -1 on the right and 1 on the left
    pub corner: [f32; 2],
    pub color: [u8; 4],
    /// 1 for a dashed segment
    pub dashed: f32,
}

/// The colors of the aircraft, as the attitude panel draws it
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AircraftColors {
    /// The front arms and their propellers, as the lights of a drone's front
    pub front: [u8; 4],
    /// The rear arms and their propellers
    pub rear: [u8; 4],
    pub body: [u8; 4],
    /// The sides of the body, as the outline of the attitude panel's
    pub edge: [u8; 4],
}

/// The arms of the frame, from the center to each motor, the front ones first: as in the
/// attitude panel, in its units
const MOTORS: [[f32; 2]; 4] = [[0.62, 0.62], [-0.62, 0.62], [-0.62, -0.62], [0.62, -0.62]];
const PROPELLER: f32 = 0.34;
/// The body, front first, and where the camera's lens is on it
const BODY: [[f32; 2]; 4] = [[0.2, 0.32], [-0.2, 0.32], [-0.22, -0.3], [0.22, -0.3]];
pub const LENS: Vec3 = [0.0, 0.3, 0.08];

/// The aircraft as the attitude panel draws it, nose to the north (+y), about two units wide,
/// in volumes as Rerun shows its model: an X frame of tubes with its front arms in their color,
/// motors, propellers as translucent discs in a ring, and a body over the roots of the arms with
/// the camera's gimbal under its nose
pub fn aircraft_mesh(colors: AircraftColors) -> Mesh<SolidVertex> {
    let mut mesh = Mesh::default();
    for (index, [x, y]) in MOTORS.into_iter().enumerate() {
        let color = if index < 2 { colors.front } else { colors.rear };
        // From just inside the body, so that no arm goes through it: a painter that sorts
        // triangles, with no depth, can draw it right
        add_tube(&mut mesh, [x * 0.3, y * 0.3, 0.0], [x, y, 0.0], 0.04, color);
        add_disc(&mut mesh, [x, y, 0.01], 0.07, 0.05, color);
        add_ring(&mut mesh, [x, y, 0.07], PROPELLER, 0.022, color);
    }
    // The body: its top and bottom, and its sides in the color of the outline
    let (top, bottom) = (0.1, -0.06);
    let at = |i: usize, z: f32| [BODY[i][0], BODY[i][1], z];
    for (z, normal) in [(top, [0.0, 0.0, 1.0]), (bottom, [0.0, 0.0, -1.0])] {
        let first = mesh.vertices.len() as u32;
        for i in 0..4 {
            mesh.vertices.push(SolidVertex {
                position: at(i, z),
                normal,
                color: colors.body,
            });
        }
        mesh.indices
            .extend(ring_indices(1).iter().map(|i| i + first));
    }
    for i in 0..4 {
        let j = (i + 1) % 4;
        let along = math::sub(at(j, 0.0), at(i, 0.0));
        // Out of the body, whose corners go counterclockwise
        let normal = math::normalize([along[1], -along[0], 0.0]);
        let first = mesh.vertices.len() as u32;
        for position in [at(i, bottom), at(j, bottom), at(j, top), at(i, top)] {
            mesh.vertices.push(SolidVertex {
                position,
                normal,
                color: colors.edge,
            });
        }
        mesh.indices
            .extend(ring_indices(1).iter().map(|i| i + first));
    }
    // The gimbal, a ball under the nose
    add_ball(&mut mesh, [0.0, 0.3, -0.03], 0.075, colors.edge);
    // Last, so that what they cover is drawn first: the propellers, translucent
    for (index, [x, y]) in MOTORS.into_iter().enumerate() {
        let [r, g, b, _] = if index < 2 { colors.front } else { colors.rear };
        add_flat_disc(&mut mesh, [x, y, 0.07], PROPELLER, [r, g, b, 40]);
    }
    mesh
}

/// The camera as a pinhole, as the attitude panel draws it: a pyramid from the lens at the
/// origin to a picture in 16:9 `depth` ahead (+y), its top up (+z) marked by a triangle. Flat
/// colors, unlit.
pub fn camera_mesh(color: [u8; 4], depth: f32) -> Mesh<SolidVertex> {
    let mut mesh = Mesh::default();
    let (w, h) = (depth * 0.5, depth * 0.5 * 9.0 / 16.0);
    let corner = |r: f32, u: f32| [r, depth, u];
    let picture = [corner(-w, h), corner(w, h), corner(w, -h), corner(-w, -h)];
    let [r, g, b, _] = color;
    // The picture, translucent
    let first = mesh.vertices.len() as u32;
    for position in picture {
        mesh.vertices.push(SolidVertex {
            position,
            normal: [0.0; 3],
            color: [r, g, b, 46],
        });
    }
    mesh.indices
        .extend(ring_indices(1).iter().map(|i| i + first));
    // Its top, as Rerun marks it
    let first = mesh.vertices.len() as u32;
    for position in [
        corner(-w * 0.3, h),
        corner(w * 0.3, h),
        corner(0.0, h * 1.5),
    ] {
        mesh.vertices.push(SolidVertex {
            position,
            normal: [0.0; 3],
            color: [r, g, b, 128],
        });
    }
    mesh.indices.extend([first, first + 1, first + 2]);
    // The edges: from the lens to each corner, and around the picture
    let thin = depth * 0.012;
    for (i, &p) in picture.iter().enumerate() {
        add_flat_beam(&mut mesh, [0.0; 3], p, thin, color);
        add_flat_beam(&mut mesh, p, picture[(i + 1) % 4], thin, color);
    }
    mesh
}

/// The home point: a pole with a ball on top, about a meter high
pub fn home_mesh(color: [u8; 4]) -> Mesh<SolidVertex> {
    let mut mesh = Mesh::default();
    add_box(&mut mesh, [0.0, 0.0, 0.4], [0.03, 0.03, 0.4], color);
    add_ball(&mut mesh, [0.0, 0.0, 0.92], 0.13, color);
    add_disc(&mut mesh, [0.0, 0.0, 0.005], 0.18, 0.005, color);
    mesh
}

/// A column one high from its base at the origin, for the line from the aircraft to the ground
pub fn stem_mesh(color: [u8; 4]) -> Mesh<SolidVertex> {
    let mut mesh = Mesh::default();
    add_box(&mut mesh, [0.0, 0.0, 0.5], [0.5, 0.5, 0.5], color);
    mesh
}

/// A beam of square section from `a` to `b`, in its flat color
fn add_flat_beam(mesh: &mut Mesh<SolidVertex>, a: Vec3, b: Vec3, radius: f32, color: [u8; 4]) {
    beam(mesh, a, b, radius, color, false);
}

fn beam(mesh: &mut Mesh<SolidVertex>, a: Vec3, b: Vec3, radius: f32, color: [u8; 4], lit: bool) {
    let along = math::normalize(math::sub(b, a));
    // Any direction across it
    let other = if along[2].abs() < 0.9 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let u = math::scale(math::normalize(math::cross(along, other)), radius);
    let v = math::scale(math::normalize(math::cross(along, u)), radius);
    let sides = [
        (u, v),
        (v, math::scale(u, -1.0)),
        (math::scale(u, -1.0), math::scale(v, -1.0)),
        (math::scale(v, -1.0), u),
    ];
    for (p, q) in sides {
        let normal = if lit {
            math::normalize(math::add(p, q))
        } else {
            [0.0; 3]
        };
        let first = mesh.vertices.len() as u32;
        for position in [
            math::add(a, p),
            math::add(b, p),
            math::add(b, q),
            math::add(a, q),
        ] {
            mesh.vertices.push(SolidVertex {
                position,
                normal,
                color,
            });
        }
        mesh.indices
            .extend(ring_indices(1).iter().map(|i| i + first));
    }
}

/// A flat disc facing up, unlit
fn add_flat_disc(mesh: &mut Mesh<SolidVertex>, center: Vec3, radius: f32, color: [u8; 4]) {
    let sides = 32;
    let middle = mesh.vertices.len() as u32;
    mesh.vertices.push(SolidVertex {
        position: center,
        normal: [0.0; 3],
        color,
    });
    for i in 0..sides {
        let a = i as f32 / sides as f32 * std::f32::consts::TAU;
        mesh.vertices.push(SolidVertex {
            position: [
                center[0] + radius * a.cos(),
                center[1] + radius * a.sin(),
                center[2],
            ],
            normal: [0.0; 3],
            color,
        });
    }
    for i in 0..sides as u32 {
        mesh.indices
            .extend([middle, middle + 1 + i, middle + 1 + (i + 1) % sides as u32]);
    }
}

/// A round tube from `a` to `b`, lit, its sides smooth
fn add_tube(mesh: &mut Mesh<SolidVertex>, a: Vec3, b: Vec3, radius: f32, color: [u8; 4]) {
    let sides = 10;
    let along = math::normalize(math::sub(b, a));
    let other = if along[2].abs() < 0.9 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let u = math::normalize(math::cross(along, other));
    let v = math::cross(along, u);
    let first = mesh.vertices.len() as u32;
    for i in 0..sides {
        let angle = i as f32 / sides as f32 * std::f32::consts::TAU;
        let normal = math::add(math::scale(u, angle.cos()), math::scale(v, angle.sin()));
        for end in [a, b] {
            mesh.vertices.push(SolidVertex {
                position: math::add(end, math::scale(normal, radius)),
                normal,
                color,
            });
        }
    }
    for i in 0..sides as u32 {
        let (p, q) = (first + 2 * i, first + 2 * ((i + 1) % sides as u32));
        mesh.indices.extend([p, p + 1, q, q, p + 1, q + 1]);
    }
}

/// A ring lying flat, of round section `thickness` thick: the edge of a propeller, lit
fn add_ring(
    mesh: &mut Mesh<SolidVertex>,
    center: Vec3,
    radius: f32,
    thickness: f32,
    color: [u8; 4],
) {
    let (around, section) = (32, 8);
    let first = mesh.vertices.len() as u32;
    for i in 0..around {
        let a = i as f32 / around as f32 * std::f32::consts::TAU;
        let out = [a.cos(), a.sin(), 0.0];
        for j in 0..section {
            let b = j as f32 / section as f32 * std::f32::consts::TAU;
            let normal = math::add(math::scale(out, b.cos()), [0.0, 0.0, b.sin()]);
            mesh.vertices.push(SolidVertex {
                position: math::add(
                    math::add(center, math::scale(out, radius)),
                    math::scale(normal, thickness),
                ),
                normal,
                color,
            });
        }
    }
    for i in 0..around as u32 {
        for j in 0..section as u32 {
            let next_i = (i + 1) % around as u32;
            let next_j = (j + 1) % section as u32;
            let at = |i: u32, j: u32| first + i * section as u32 + j;
            mesh.indices.extend([
                at(i, j),
                at(next_i, j),
                at(i, next_j),
                at(i, next_j),
                at(next_i, j),
                at(next_i, next_j),
            ]);
        }
    }
}

/// A box around a center, `half` its half sizes
fn add_box(mesh: &mut Mesh<SolidVertex>, center: Vec3, half: Vec3, color: [u8; 4]) {
    let faces: [(Vec3, Vec3, Vec3); 6] = [
        ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        ([-1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ];
    for (normal, u, v) in faces {
        let first = mesh.vertices.len() as u32;
        let c = math::add(center, mul(normal, half));
        for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let p = math::add(
                c,
                math::add(math::scale(mul(u, half), su), math::scale(mul(v, half), sv)),
            );
            mesh.vertices.push(SolidVertex {
                position: p,
                normal,
                color,
            });
        }
        mesh.indices
            .extend(ring_indices(1).iter().map(|i| i + first));
    }
}

fn mul(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}

/// A flat cylinder about a vertical axis
fn add_disc(mesh: &mut Mesh<SolidVertex>, center: Vec3, radius: f32, half: f32, color: [u8; 4]) {
    let sides = 16;
    let point = |i: usize, z: f32| {
        let a = i as f32 / sides as f32 * std::f32::consts::TAU;
        [
            center[0] + radius * a.cos(),
            center[1] + radius * a.sin(),
            center[2] + z,
        ]
    };
    for (z, normal) in [(half, [0.0, 0.0, 1.0]), (-half, [0.0, 0.0, -1.0])] {
        let middle = mesh.vertices.len() as u32;
        mesh.vertices.push(SolidVertex {
            position: [center[0], center[1], center[2] + z],
            normal,
            color,
        });
        for i in 0..sides {
            mesh.vertices.push(SolidVertex {
                position: point(i, z),
                normal,
                color,
            });
        }
        for i in 0..sides as u32 {
            let (a, b) = (middle + 1 + i, middle + 1 + (i + 1) % sides as u32);
            if z > 0.0 {
                mesh.indices.extend([middle, a, b]);
            } else {
                mesh.indices.extend([middle, b, a]);
            }
        }
    }
    for i in 0..sides {
        let first = mesh.vertices.len() as u32;
        let a = i as f32 / sides as f32 * std::f32::consts::TAU;
        let normal = [a.cos(), a.sin(), 0.0];
        for p in [
            point(i, -half),
            point(i + 1, -half),
            point(i + 1, half),
            point(i, half),
        ] {
            mesh.vertices.push(SolidVertex {
                position: p,
                normal,
                color,
            });
        }
        mesh.indices
            .extend(ring_indices(1).iter().map(|i| i + first));
    }
}

/// A ball, as an octahedron split twice
fn add_ball(mesh: &mut Mesh<SolidVertex>, center: Vec3, radius: f32, color: [u8; 4]) {
    let axes: [Vec3; 6] = [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
    ];
    let mut triangles: Vec<[Vec3; 3]> = Vec::new();
    for i in 0..4 {
        let (a, b) = (axes[i], axes[(i + 1) % 4]);
        triangles.push([a, b, axes[4]]);
        triangles.push([b, a, axes[5]]);
    }
    for _ in 0..2 {
        triangles = triangles
            .into_iter()
            .flat_map(|[a, b, c]| {
                let mid = |p: Vec3, q: Vec3| math::normalize(math::scale(math::add(p, q), 0.5));
                let (ab, bc, ca) = (mid(a, b), mid(b, c), mid(c, a));
                [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]
            })
            .collect();
    }
    for triangle in triangles {
        let first = mesh.vertices.len() as u32;
        for p in triangle {
            mesh.vertices.push(SolidVertex {
                position: math::add(center, math::scale(p, radius)),
                normal: p,
                color,
            });
        }
        mesh.indices.extend([first, first + 1, first + 2]);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn ground() -> Ground {
        let area = Area {
            south: 45.0,
            west: 6.0,
            north: 45.01,
            east: 6.01,
        };
        let mut map = Heightmap::flat(area, 4);
        // A slope up to the east
        for row in 0..map.rows {
            for col in 0..map.cols {
                map.heights[row * map.cols + col] = 1000.0 + col as f32 * 10.0;
            }
        }
        Ground::new(area, map, None, (45.005, 6.0))
    }

    #[test]
    fn a_ring_surrounds_the_ground_and_meets_it() {
        let ground = ground();
        let ring = Ring::new(&ground, &ground.heightmap, None, None);
        let (a, hole) = (ring.area, ring.hole);
        assert_eq!(hole, ground.area);
        assert!(((a.east - a.west) / (hole.east - hole.west) - 3.0).abs() < 1e-9);
        assert!(((a.north - a.south) / (hole.north - hole.south) - 3.0).abs() < 1e-9);
        let (cols, rows) = (ring.heightmap.cols, ring.heightmap.rows);
        assert_eq!(ring.terrain.vertices.len(), cols * rows);
        // No cell in the hole, where the ground is
        for t in ring.terrain.indices.as_chunks::<3>().0 {
            let c = t
                .iter()
                .map(|&i| ring.terrain.vertices[i as usize].position);
            let (x, y) = c.fold((0.0, 0.0), |(x, y), p| (x + p[0] / 3.0, y + p[1] / 3.0));
            let (lat, lon) = ground.local.to_geo(f64::from(x), f64::from(y));
            let inside = lat > hole.south + 1e-4
                && lat < hole.north - 1e-4
                && lon > hole.west + 1e-4
                && lon < hole.east - 1e-4;
            assert!(!inside, "a cell at {lat}, {lon}");
        }
        // Its inner edge has the heights of the ground's edge, and without tiles, the land goes
        // on from the ground's edge
        for row in 0..rows {
            for col in 0..cols {
                let (lat, lon) = ring.heightmap.point(col, row);
                let expected = ground.heightmap.height_at(lat, lon);
                assert!((ring.heightmap.get(col, row) - expected).abs() < 1e-3);
            }
        }
        // A ring around the ring
        let outer = Ring::new(&ground, &ring.heightmap, None, None);
        assert_eq!(outer.hole, ring.area);
    }

    #[test]
    fn the_ground_is_at_zero_under_the_takeoff() {
        let ground = ground();
        assert_eq!(ground.base, 1000.0);
        assert_eq!(ground.ground_at(45.005, 6.0), 0.0);
        assert!(ground.ground_at(45.005, 6.01) > 0.0);
        assert_eq!(ground.position(45.005, 6.0, 12.0), [0.0, 0.0, 12.0]);
        let (cols, rows) = (ground.heightmap.cols, ground.heightmap.rows);
        assert_eq!(ground.terrain.vertices.len(), cols * rows);
        assert_eq!(ground.terrain.indices.len(), (cols - 1) * (rows - 1) * 6);
        // A slope up to the east leans its normals to the west
        let n = ground.terrain.vertices[0].normal;
        assert!(n[0] < 0.0 && n[2] > 0.0, "{n:?}");
        // The walls go down below the lowest point
        let bottom = ground.sides.vertices.iter().map(|v| v.position[2]);
        assert!(bottom.fold(f32::INFINITY, f32::min) < 0.0);
        assert_eq!(
            ground.sides.vertices.len(),
            4 * (2 * (cols - 1) + 2 * (rows - 1))
        );
    }

    #[test]
    fn the_track_has_one_segment_per_pair_of_points() {
        let ground = ground();
        let point = |t: f64, lon: f64, breaks: bool| PathPoint {
            t,
            lat: 45.005,
            lon,
            height: 20.0,
            color: [255, 0, 0, 255],
            breaks,
        };
        let track = Track::new(
            &ground,
            &[
                point(0.0, 6.001, true),
                point(1.0, 6.002, false),
                point(2.0, 6.003, true),
                PathPoint {
                    lat: f64::NAN,
                    ..point(3.0, 6.0, false)
                },
            ],
        );
        assert_eq!(track.points.len(), 3);
        assert_eq!(track.segments_until(None), 2);
        assert_eq!(track.segments_until(Some(1.5)), 1);
        assert_eq!(track.segments_until(Some(-1.0)), 0);
        let lines = track.line_vertices();
        assert_eq!(lines.len(), 8);
        // The second segment crosses a break: dashed, in the color it leaves
        assert_eq!((lines[0].dashed, lines[4].dashed), (0.0, 1.0));
        assert_eq!(lines[7].color, track.points[1].color);
        let curtain = track.curtain_vertices(0.4);
        assert_eq!(curtain.len(), 8);
        // Under the dashes, lighter, in the color they leave
        assert_eq!(curtain[4].color[3], curtain[0].color[3] / 2);
        assert_eq!(curtain[5].color, curtain[4].color);
        assert_eq!(curtain[0].position[2], 20.0);
        assert_eq!(curtain[3].position[2], track.points[0].ground);
        assert_eq!(quad_indices(2).len(), 12);
        // Between two points, halfway; at a break, before it
        let [a, b] = [track.points[0].position, track.points[1].position];
        let half = track.position_at(0.5).unwrap();
        assert!((half[0] - (a[0] + b[0]) / 2.0).abs() < 1e-3);
        assert_eq!(track.position_at(1.5), Some(b));
        assert_eq!(track.position_at(5.0), None);
        // Where the log lost it: on the dashes, between the points around the break
        let (lost, around) = track.locate(1.5).unwrap();
        let c = track.points[2].position;
        assert!((lost[0] - (b[0] + c[0]) / 2.0).abs() < 1e-3);
        assert_eq!(around, Some((1.0, 2.0)));
        assert_eq!(track.locate(0.5).unwrap().1, None);
        assert_eq!(track.locate(1.0), Some((b, None)));
    }

    #[test]
    fn a_trail_fades_out_behind_now() {
        let ground = ground();
        let point = |t: f64, lon: f64, breaks: bool| PathPoint {
            t,
            lat: 45.005,
            lon,
            height: 20.0,
            color: [255, 0, 0, 255],
            breaks,
        };
        let path: Vec<_> = (0..10)
            .map(|i| point(f64::from(i), 6.001 + f64::from(i) * 0.0001, i == 7))
            .collect();
        let track = Track::new(&ground, &path);
        let trail = track.trail(5.5, 3.0);
        // Cut at 2.5 and 5.5, with the points between
        let times: Vec<f64> = trail.points.iter().map(|p| p.t).collect();
        assert_eq!(times, [2.5, 3.0, 4.0, 5.0, 5.5]);
        assert_eq!(trail.points[0].color[3], 0);
        assert_eq!(trail.points[4].color[3], 255);
        assert_eq!(trail.points[4].position, track.position_at(5.5).unwrap());
        assert!(trail
            .points
            .windows(2)
            .all(|w| w[0].color[3] < w[1].color[3]));
        // Not cut across a break: the trail ends at the last point before it
        let trail = track.trail(6.5, 3.0);
        assert_eq!(trail.points.last().unwrap().t, 6.0);
        // Before the flight, nothing
        assert!(track.trail(-1.0, 3.0).points.is_empty());
        let curtain = trail.curtain_vertices(0.4);
        assert_eq!(curtain[0].color[3], 0);
    }

    #[test]
    fn the_sides_of_the_body_face_out() {
        let edge = [200, 201, 202, 255];
        let mesh = aircraft_mesh(AircraftColors {
            front: [255, 0, 0, 255],
            rear: [128; 4],
            body: [40; 4],
            edge,
        });
        // The top corners of the sides: the gimbal under the nose doesn't reach so high
        let sides: Vec<_> = mesh
            .vertices
            .iter()
            .filter(|v| v.color == edge && v.normal[2] == 0.0 && v.position[2] == 0.1)
            .collect();
        assert_eq!(sides.len(), 8);
        assert!(sides.iter().all(|v| math::dot(v.normal, v.position) > 0.0));
    }

    #[test]
    fn the_models_are_closed_meshes() {
        for mesh in [
            aircraft_mesh(AircraftColors {
                front: [255, 0, 0, 255],
                rear: [128; 4],
                body: [40; 4],
                edge: [200; 4],
            }),
            camera_mesh([0, 0, 255, 255], 1.0),
            home_mesh([255; 4]),
            stem_mesh([255; 4]),
        ] {
            assert_eq!(mesh.indices.len() % 3, 0);
            assert!(mesh
                .indices
                .iter()
                .all(|&i| (i as usize) < mesh.vertices.len()));
        }
    }
}
