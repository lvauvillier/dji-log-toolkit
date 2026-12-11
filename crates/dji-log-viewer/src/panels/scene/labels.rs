//! The names of the map over the scene, kept steady as the view moves, as MapLibre places its
//! symbols:
//!
//! - a road's name stands only at anchors fixed along its road in its tile, a step apart, so
//!   that it stays on the land as the view pans, rather than sliding along the part of the road
//!   on the screen;
//! - each name fades in and out over a quarter of a second, so that one losing its room to
//!   another for a frame doesn't blink;
//! - a name is known from one frame to the next by its text, its kind and its place, within a
//!   cell of the grid around, so that it keeps its state when its tile gives way to another of
//!   another zoom;
//! - where names go is settled again only every few tenths of a second, each keeping its room
//!   in between, so that the names don't trade places frame after frame as the view moves;
//! - among names of a kind, those shown are placed first, whatever their rank, so that they
//!   keep their room.

use std::collections::HashMap;

use egui::{Align2, Color32, FontId, Pos2, Rect};
use flight_scene::geo::{mercator_inverse, Local, TileId};
use flight_scene::vector::drawing::{Label, LabelKind};
use flight_scene::vector::style::Palette;
use flight_scene::globe::Globe;
use flight_scene::OrbitCamera;

/// Points kept clear around a name of the map
const LABEL_ROOM: f32 = 6.0;
/// Points between a road's name and the same name again along it
const SAME_ROAD: f32 = 320.0;
/// The most a road may turn under a name within the height of a letter, as on web maps: more
/// and its letters would run into one another
const MAX_TURN: f32 = std::f32::consts::FRAC_PI_4;
/// The step between the anchors of a road's name along its road, in shares of its tile
const ANCHOR_STEP: f32 = 1.0 / 16.0;
/// Seconds a name takes to fade in or out
const FADE: f32 = 0.25;
/// The grid a name's place is known on from one frame to the next: the tiles of this zoom
const CELL_ZOOM: i32 = 18;
/// Frames a name is remembered after it was last among the map's
const FORGET: u64 = 120;
/// Seconds between two placings of the names, as MapLibre does
const PLACING: f64 = 0.3;

/// A name as known from one frame to the next
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    text: String,
    kind: LabelKind,
    /// Its place's cell of the grid
    cell: [i64; 2],
}

#[derive(Debug, Clone, Copy)]
struct State {
    /// From 0, gone, to 1, shown
    opacity: f32,
    /// Whether it had its room in the last frame
    placed: bool,
    /// The last frame it was among the map's
    frame: u64,
}

/// The names of the map between frames
#[derive(Debug, Default)]
pub(super) struct Labels {
    states: HashMap<Key, State>,
    frame: u64,
    /// When the last frame was drawn, in seconds
    time: Option<f64>,
    /// When the names were last placed, in seconds
    placed: Option<f64>,
}

/// A name as it would stand in this frame
struct Candidate<'a> {
    key: Key,
    label: &'a Label,
    /// Whether it had its room in the last frame
    was: bool,
    /// Its letters on the view, each with its middle and its angle; none where it can't stand,
    /// off the view or behind the camera
    letters: Option<Vec<(String, Pos2, f32)>>,
    covered: Option<Covered>,
    /// How much of it the fog leaves
    seen: f32,
    /// The point of the view it stands at, for the same name further along the road
    at: Pos2,
}

impl Labels {
    /// Draws the names of the map, each over its place on the land: the ones that matter the
    /// most first, and none over another; the roads' last, each following its road letter by
    /// letter, again and again along a long one, where the road does not turn too sharply.
    /// They fade with the land toward the horizon, between the two distances of `fog` from the
    /// camera's target, on the globe as far as `globe` is. Each stands on the land at the height `height_at` gives there, where it
    /// is known. Gives whether to draw again: some are still fading, or wait to be placed.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw(
        &mut self,
        painter: &egui::Painter,
        rect: Rect,
        camera: &OrbitCamera,
        globe: &Globe,
        height_at: &dyn Fn(f64, f64) -> Option<f32>,
        fog: [f32; 2],
        palette: Palette,
        labels: &[(TileId, Label)],
        now: f64,
    ) -> bool {
        self.frame += 1;
        let elapsed = self
            .time
            .map_or(0.0, |time| (now - time) as f32)
            .clamp(0.0, 0.1);
        self.time = Some(now);
        let step = elapsed / FADE;
        let placing = self.placed.is_none_or(|placed| now - placed >= PLACING);
        if placing {
            self.placed = Some(now);
        }

        let middle = camera.target;
        let size = [rect.width(), rect.height()];
        let mut order: Vec<&(TileId, Label)> = labels.iter().collect();
        order.sort_by_key(|(_, label)| (label.kind, label.rank));
        let mut candidates: Vec<Candidate> = Vec::new();
        for (tile, label) in order {
            let font = font(label.kind);
            let fogged = |place: flight_scene::math::Vec3| {
                let away =
                    (f64::from(place[0]) - middle[0]).hypot(f64::from(place[1]) - middle[1]) as f32;
                1.0 - ((away - fog[0]) / (fog[1] - fog[0]).max(1.0)).clamp(0.0, 1.0)
            };
            if label.kind != LabelKind::Road {
                // In its own tile only: a tile's edge holds its neighbors' names too
                if !inside(label.at) {
                    continue;
                }
                let key = self.key(&label.text, label.kind, cell(*tile, label.at));
                let place = on_land(&globe.local, height_at, *tile, label.at);
                let at = place
                    .and_then(|place| globe.project(camera, place, size))
                    .map(|[x, y]| rect.min + egui::vec2(x, y));
                let galley = painter.layout_no_wrap(label.text.clone(), font, Color32::WHITE);
                let covered =
                    at.map(|at| Covered::new(vec![Rect::from_center_size(at, galley.size())]));
                candidates.push(Candidate {
                    was: self.was(&key),
                    key,
                    label,
                    letters: at.map(|at| vec![(label.text.clone(), at, 0.0)]),
                    covered,
                    seen: place.map_or(0.0, fogged),
                    at: at.unwrap_or_default(),
                });
                continue;
            }
            // Its letters: where the middle of each is in the name, and its width
            let galley = painter.layout_no_wrap(label.text.clone(), font.clone(), Color32::WHITE);
            let Some(row) = galley.rows.first() else {
                continue;
            };
            let letters: Vec<(char, f32, f32)> = row
                .glyphs
                .iter()
                .map(|glyph| {
                    (
                        glyph.chr,
                        glyph.pos.x + glyph.advance_width / 2.0,
                        glyph.advance_width,
                    )
                })
                .collect();
            let (width, height) = (galley.size().x, galley.size().y);
            // The road on the view, point by point; none where it leaves the land or goes
            // behind the camera
            let places: Vec<Option<flight_scene::math::Vec3>> = label
                .path
                .iter()
                .map(|&point| on_land(&globe.local, height_at, *tile, point))
                .collect();
            let points: Vec<Option<Pos2>> = places
                .iter()
                .map(|place| {
                    place
                        .and_then(|place| globe.project(camera, place, size))
                        .map(|[x, y]| rect.min + egui::vec2(x, y))
                })
                .collect();
            for (segment, share, point) in anchors(&label.path) {
                let key = self.key(&label.text, label.kind, cell(*tile, point));
                let placed = along(&points, segment, share).and_then(|(line, center)| {
                    let placed = line.follow(center, &letters, width, height)?;
                    Some((line.point(center), placed))
                });
                let seen = places[segment].map_or(0.0, fogged);
                let (at, letters) = match placed {
                    Some((at, placed)) => (
                        at,
                        Some(
                            placed
                                .into_iter()
                                .map(|(letter, at, angle)| (letter.to_string(), at, angle))
                                .collect::<Vec<_>>(),
                        ),
                    ),
                    None => (Pos2::ZERO, None),
                };
                let covered = letters.as_ref().map(|letters| {
                    Covered::new(
                        letters
                            .iter()
                            .map(|(_, at, _)| {
                                Rect::from_center_size(*at, egui::Vec2::splat(height))
                            })
                            .collect(),
                    )
                });
                candidates.push(Candidate {
                    was: self.was(&key),
                    key,
                    label,
                    letters,
                    covered,
                    seen,
                    at,
                });
            }
        }

        // Those shown first among names of a kind
        let mut order: Vec<usize> = (0..candidates.len()).collect();
        order.sort_by_key(|&index| {
            let candidate = &candidates[index];
            (candidate.label.kind, !candidate.was, candidate.label.rank)
        });
        let mut taken: Vec<Covered> = Vec::new();
        let mut roads: Vec<(&str, Pos2)> = Vec::new();
        let mut fading = false;
        // A name once: tiles of two zooms over the same land both have it
        let mut done: std::collections::HashSet<&Key> = std::collections::HashSet::new();
        for index in order {
            let candidate = &candidates[index];
            if !done.insert(&candidate.key) {
                continue;
            }
            // Between two placings, each keeps where it stands
            let room = candidate.covered.as_ref().is_some_and(|covered| {
                if !placing {
                    return candidate.was && candidate.seen > 0.0;
                }
                candidate.seen >= 0.15
                    && rect.contains_rect(covered.around)
                    && !taken.iter().any(|it| it.meets(covered))
                    && !(candidate.label.kind == LabelKind::Road
                        && roads.iter().any(|(text, other)| {
                            *text == candidate.label.text
                                && other.distance(candidate.at) < SAME_ROAD
                        }))
            });
            if room {
                if let Some(covered) = &candidate.covered {
                    taken.push(Covered::new(covered.boxes.clone()));
                }
                if candidate.label.kind == LabelKind::Road {
                    roads.push((&candidate.label.text, candidate.at));
                }
            }
            let frame = self.frame;
            let state = self.states.entry(candidate.key.clone()).or_insert(State {
                opacity: 0.0,
                placed: false,
                frame,
            });
            state.frame = frame;
            state.placed = room;
            state.opacity = match (&candidate.letters, room) {
                // Off the view: gone at once, as nothing shows it fade
                (None, _) => 0.0,
                (Some(_), true) => (state.opacity + step).min(1.0),
                (Some(_), false) => (state.opacity - step).max(0.0),
            };
            let opacity = state.opacity * candidate.seen;
            fading |= state.opacity > 0.0 && state.opacity < 1.0;
            if let (Some(letters), true) = (&candidate.letters, opacity > 0.0) {
                write(painter, palette, candidate.label, letters, opacity);
            }
        }
        // The names no longer among the map's are forgotten after a while
        let frame = self.frame;
        self.states
            .retain(|_, state| frame.saturating_sub(state.frame) <= FORGET);
        // Drawn again until the names are placed for where the view stopped
        fading || !placing
    }

    /// Whether a name had its room in the last frame
    fn was(&self, key: &Key) -> bool {
        self.states.get(key).is_some_and(|state| state.placed)
    }

    /// The name known in the last frames with this text and kind, in its cell or one around it,
    /// not yet taken in this frame; else a new one. A road's name in its own cell only: its
    /// anchors are a cell or so apart, and fixed in their tile.
    fn key(&mut self, text: &str, kind: LabelKind, cell: [i64; 2]) -> Key {
        let frame = self.frame;
        let mut found = None;
        let around: &[i64] = if kind == LabelKind::Road {
            &[0]
        } else {
            &[0, -1, 1]
        };
        'search: for &dy in around {
            for &dx in around {
                let key = Key {
                    text: text.to_owned(),
                    kind,
                    cell: [cell[0] + dx, cell[1] + dy],
                };
                if self
                    .states
                    .get(&key)
                    .is_some_and(|state| state.frame < frame)
                {
                    found = Some(key);
                    break 'search;
                }
            }
        }
        let key = found.unwrap_or(Key {
            text: text.to_owned(),
            kind,
            cell,
        });
        // Taken in this frame
        if let Some(state) = self.states.get_mut(&key) {
            state.frame = frame;
        }
        key
    }
}

fn font(kind: LabelKind) -> FontId {
    let points = match kind {
        LabelKind::City => 15.0,
        LabelKind::Town => 13.0,
        LabelKind::Village => 12.0,
        LabelKind::Suburb | LabelKind::Water | LabelKind::Peak => 11.0,
        LabelKind::Road => 10.5,
    };
    FontId::proportional(points)
}

/// Writes a name, letter by letter, each turned around its middle, with the color of the land
/// around its letters: read on roads and water alike
fn write(
    painter: &egui::Painter,
    palette: Palette,
    label: &Label,
    letters: &[(String, Pos2, f32)],
    opacity: f32,
) {
    let (ink, around) = palette.label(label.kind == LabelKind::Water);
    let color = |[r, g, b, _]: [u8; 4]| Color32::from_rgb(r, g, b).gamma_multiply(opacity);
    let (ink, around) = (color(ink), color(around));
    let font = font(label.kind);
    for (text, at, angle) in letters {
        if text.trim().is_empty() {
            continue;
        }
        let galley = painter.layout_no_wrap(text.clone(), font.clone(), ink);
        let copy = |offset: (f32, f32), color: Color32| {
            let corner = *at - galley.size() / 2.0 + egui::vec2(offset.0, offset.1);
            painter.add(
                egui::epaint::TextShape::new(corner, galley.clone(), color)
                    .with_override_text_color(color)
                    .with_angle_and_anchor(*angle, Align2::CENTER_CENTER),
            );
        };
        for offset in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
            copy(offset, around);
        }
        copy((0.0, 0.0), ink);
    }
}

/// Whether a point of a tile is in it, rather than in the edge it shares with its neighbors
fn inside(at: [f32; 2]) -> bool {
    (0.0..1.0).contains(&at[0]) && (0.0..1.0).contains(&at[1])
}

/// The cell of the grid a point of a tile is in
fn cell(tile: TileId, at: [f32; 2]) -> [i64; 2] {
    let scale = 2f64.powi(CELL_ZOOM - i32::from(tile.z));
    [
        ((f64::from(tile.x) + f64::from(at[0])) * scale).floor() as i64,
        ((f64::from(tile.y) + f64::from(at[1])) * scale).floor() as i64,
    ]
}

/// Where a road's name may stand along its line in its tile, as MapLibre's anchors: a step
/// apart from half a step in, those in the tile only, from the middle of the line outward; a
/// line shorter than a step has one, at its middle. Each as the segment it is on, how far along
/// it, and the point.
fn anchors(path: &[[f32; 2]]) -> Vec<(usize, f32, [f32; 2])> {
    if path.len() < 2 {
        return Vec::new();
    }
    let lengths: Vec<f32> = path
        .windows(2)
        .map(|pair| (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]))
        .collect();
    let total: f32 = lengths.iter().sum();
    if total <= 0.0 {
        return Vec::new();
    }
    let mut distances: Vec<f32> = Vec::new();
    let mut at = ANCHOR_STEP / 2.0;
    while at < total {
        distances.push(at);
        at += ANCHOR_STEP;
    }
    if distances.is_empty() {
        distances.push(total / 2.0);
    }
    distances.sort_by(|a, b| (a - total / 2.0).abs().total_cmp(&(b - total / 2.0).abs()));
    distances
        .into_iter()
        .filter_map(|distance| {
            let mut start = 0.0;
            for (segment, &length) in lengths.iter().enumerate() {
                if distance <= start + length && length > 0.0 {
                    let share = (distance - start) / length;
                    let (a, b) = (path[segment], path[segment + 1]);
                    let point = [a[0] + (b[0] - a[0]) * share, a[1] + (b[1] - a[1]) * share];
                    return inside(point).then_some((segment, share, point));
                }
                start += length;
            }
            None
        })
        .collect()
}

/// The part of the road on the view that holds a point of a segment, and how far along it the
/// point is; none where the segment isn't on the view
fn along(points: &[Option<Pos2>], segment: usize, share: f32) -> Option<(Line, f32)> {
    let (a, b) = (
        points.get(segment)?.as_ref()?,
        points.get(segment + 1)?.as_ref()?,
    );
    let mut first = segment;
    while first > 0 && points[first - 1].is_some() {
        first -= 1;
    }
    let mut last = segment + 1;
    while last + 1 < points.len() && points[last + 1].is_some() {
        last += 1;
    }
    let run: Vec<Pos2> = points[first..=last].iter().flatten().copied().collect();
    let before: f32 = run[..=segment - first]
        .windows(2)
        .map(|pair| pair[0].distance(pair[1]))
        .sum();
    let center = before + a.distance(*b) * share;
    Some((Line::new(run), center))
}

/// What a name covers on the view: a box per letter for a name that follows a road, and the
/// box around them all
struct Covered {
    around: Rect,
    boxes: Vec<Rect>,
}

impl Covered {
    fn new(boxes: Vec<Rect>) -> Self {
        let around = boxes
            .iter()
            .fold(Rect::NOTHING, |around, each| around.union(*each));
        Self { around, boxes }
    }

    fn meets(&self, other: &Covered) -> bool {
        self.around.expand(LABEL_ROOM).intersects(other.around)
            && self.boxes.iter().any(|mine| {
                let mine = mine.expand(LABEL_ROOM);
                other.boxes.iter().any(|theirs| mine.intersects(*theirs))
            })
    }
}

/// Where a point of a tile, 0 to 1 from its north-west corner, is in the frame of the view: on
/// the land; none where its height isn't known
fn on_land(
    local: &Local,
    height_at: &dyn Fn(f64, f64) -> Option<f32>,
    tile: TileId,
    at: [f32; 2],
) -> Option<flight_scene::math::Vec3> {
    let tiles = f64::from(1u32 << tile.z);
    let (lat, lon) = mercator_inverse(
        (f64::from(tile.x) + f64::from(at[0])) / tiles,
        (f64::from(tile.y) + f64::from(at[1])) / tiles,
    );
    Some(local.position(lat, lon, height_at(lat, lon)?))
}

/// A line of the view that a name follows, with how far along it each of its points is
struct Line {
    points: Vec<Pos2>,
    along: Vec<f32>,
}

impl Line {
    fn new(mut points: Vec<Pos2>) -> Self {
        points.dedup();
        let mut along = Vec::with_capacity(points.len());
        let mut length = 0.0;
        for (index, point) in points.iter().enumerate() {
            if index > 0 {
                length += points[index - 1].distance(*point);
            }
            along.push(length);
        }
        Self { points, along }
    }

    fn length(&self) -> f32 {
        self.along.last().copied().unwrap_or(0.0)
    }

    /// The point that far along the line
    fn point(&self, at: f32) -> Pos2 {
        let next = self.along.partition_point(|&along| along < at).max(1);
        let Some(&to) = self.points.get(next) else {
            return self.points.last().copied().unwrap_or_default();
        };
        let (from, start) = (self.points[next - 1], self.along[next - 1]);
        from + (to - from) * ((at - start) / (self.along[next] - start)).clamp(0.0, 1.0)
    }

    /// Whether the line turns too sharply for letters of that height between two distances
    /// along it: more than `MAX_TURN` in all within the height of a letter
    fn turns(&self, from: f32, to: f32, height: f32) -> bool {
        let angle = |a: Pos2, b: Pos2| (b.y - a.y).atan2(b.x - a.x);
        // Each corner of the line there: where, and by how much it turns
        let corners: Vec<(f32, f32)> = (1..self.points.len().saturating_sub(1))
            .filter(|&index| self.along[index] > from && self.along[index] < to)
            .map(|index| {
                let turn = angle(self.points[index], self.points[index + 1])
                    - angle(self.points[index - 1], self.points[index]);
                let turn = (turn + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                    - std::f32::consts::PI;
                (self.along[index], turn.abs())
            })
            .collect();
        corners.iter().enumerate().any(|(first, (start, _))| {
            let within: f32 = corners[first..]
                .iter()
                .take_while(|(at, _)| at - start <= height)
                .map(|(_, turn)| turn)
                .sum();
            within > MAX_TURN
        })
    }

    /// Each letter of a name written along the line around a distance along it: the letter,
    /// where its middle is and its angle. The name reads from left to right whichever way the
    /// line goes. None where the line turns too sharply under it.
    fn follow(
        &self,
        center: f32,
        letters: &[(char, f32, f32)],
        width: f32,
        height: f32,
    ) -> Option<Vec<(char, Pos2, f32)>> {
        let (from, to) = (center - width / 2.0, center + width / 2.0);
        if from < 0.0 || to > self.length() || self.turns(from, to, height) {
            return None;
        }
        // Written back along the line when the line goes to the left there
        let back = self.point(to).x < self.point(from).x;
        let at = |inside: f32| if back { to - inside } else { from + inside };
        Some(
            letters
                .iter()
                .map(|&(letter, middle, advance)| {
                    // Its angle: the line's from one side of the letter to the other
                    let (left, right) = (
                        self.point(at(middle - advance / 2.0)),
                        self.point(at(middle + advance / 2.0)),
                    );
                    let angle = (right.y - left.y).atan2(right.x - left.x);
                    (letter, self.point(at(middle)), angle)
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Letters 10 wide, of a name 50 wide
    fn letters() -> Vec<(char, f32, f32)> {
        "abcde"
            .chars()
            .enumerate()
            .map(|(index, letter)| (letter, 5.0 + 10.0 * index as f32, 10.0))
            .collect()
    }

    #[test]
    fn a_name_follows_the_curve_of_its_road() {
        // A quarter of a circle of radius 100, turning from east to south (y down)
        let arc: Vec<Pos2> = (0..=30)
            .map(|step| {
                let angle = step as f32 / 30.0 * std::f32::consts::FRAC_PI_2;
                Pos2::new(100.0 * angle.sin(), 100.0 - 100.0 * angle.cos())
            })
            .collect();
        let line = Line::new(arc);
        let center = line.length() / 2.0;
        let placed = line.follow(center, &letters(), 50.0, 12.0).unwrap();
        assert_eq!(placed.len(), 5);
        // Each letter on the circle, and turned more than the one before
        for (_, at, _) in &placed {
            assert!((at.distance(Pos2::new(0.0, 100.0)) - 100.0).abs() < 0.5);
        }
        assert!(placed.windows(2).all(|pair| pair[1].2 > pair[0].2));
        let middle = placed[2].2;
        assert!((middle - std::f32::consts::FRAC_PI_4).abs() < 0.05);
        // No room at the ends of the line
        assert!(line.follow(10.0, &letters(), 50.0, 12.0).is_none());
    }

    #[test]
    fn a_name_reads_from_left_to_right_and_not_around_a_sharp_corner() {
        let west = Line::new(vec![Pos2::new(200.0, 0.0), Pos2::new(0.0, 0.0)]);
        let placed = west.follow(100.0, &letters(), 50.0, 12.0).unwrap();
        assert!(placed.windows(2).all(|pair| pair[1].1.x > pair[0].1.x));
        assert!(placed.iter().all(|(_, _, angle)| angle.abs() < 1e-3));
        // A right angle under the name
        let corner = Line::new(vec![
            Pos2::new(0.0, 0.0),
            Pos2::new(100.0, 0.0),
            Pos2::new(100.0, 100.0),
        ]);
        assert!(corner.follow(100.0, &letters(), 50.0, 12.0).is_none());
        assert!(corner.follow(40.0, &letters(), 50.0, 12.0).is_some());
    }

    #[test]
    fn a_roads_anchors_stand_a_step_apart_in_its_tile_from_its_middle_outward() {
        // Across the tile and past its east edge, by half a tile
        let path = [[0.25, 0.5], [1.5, 0.5]];
        let placed = anchors(&path);
        let xs: Vec<f32> = placed.iter().map(|(_, _, p)| p[0]).collect();
        // From a quarter of a tile in, a step apart, up to the edge
        assert!(xs.iter().all(|&x| (0.25..1.0).contains(&x)));
        assert_eq!(xs.len(), 12);
        let mut sorted = xs.clone();
        sorted.sort_by(f32::total_cmp);
        assert!((sorted[0] - (0.25 + ANCHOR_STEP / 2.0)).abs() < 1e-5);
        assert!(sorted
            .windows(2)
            .all(|w| (w[1] - w[0] - ANCHOR_STEP).abs() < 1e-5));
        // The nearest the middle of the line first, though out of the tile
        assert!(xs[0] > xs[xs.len() - 1]);
        // A short line: one, at its middle
        let short = anchors(&[[0.5, 0.5], [0.52, 0.5]]);
        assert_eq!(short.len(), 1);
        assert!((short[0].2[0] - 0.51).abs() < 1e-5);
        // The same anchors whatever the view: they are of the tile alone
        assert_eq!(anchors(&path), placed);
    }

    #[test]
    fn a_name_keeps_its_state_from_a_tile_to_another_of_another_zoom() {
        let mut labels = Labels::default();
        let tile = TileId {
            z: 14,
            x: 13000,
            y: 7000,
        };
        labels.frame = 1;
        let key = labels.key("Pingshan", LabelKind::Town, cell(tile, [0.5, 0.5]));
        labels.states.insert(
            key.clone(),
            State {
                opacity: 1.0,
                placed: true,
                frame: 1,
            },
        );
        // The next frame, from the tile's parent, a little off: the same name
        labels.frame = 2;
        let parent = tile.parent().unwrap();
        let again = labels.key("Pingshan", LabelKind::Town, cell(parent, [0.2503, 0.2501]));
        assert_eq!(again, key);
        assert!(labels.was(&again));
        // Another name in the same place is another
        let other = labels.key("Kuichong", LabelKind::Town, cell(tile, [0.5, 0.5]));
        assert_ne!(other, key);
    }

    #[test]
    fn a_road_on_the_view_gives_how_far_along_it_a_point_is() {
        let points = [
            None,
            Some(Pos2::new(0.0, 0.0)),
            Some(Pos2::new(100.0, 0.0)),
            Some(Pos2::new(100.0, 50.0)),
            None,
        ];
        let (line, center) = along(&points, 2, 0.5).unwrap();
        assert!((line.length() - 150.0).abs() < 1e-3);
        assert!((center - 125.0).abs() < 1e-3);
        assert!(along(&points, 3, 0.5).is_none());
        assert!(along(&points, 0, 0.5).is_none());
    }
}
