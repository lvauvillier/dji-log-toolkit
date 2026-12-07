//! What is drawn over the scene's image, by egui: the names of the map, and a note while there
//! is no scene; and which point of the track a click picks.

use egui::{Align2, Color32, FontId, Pos2, Rect};
use flight_scene::geo::{mercator_inverse, TileId};
use flight_scene::vector::drawing::{Label, LabelKind};
use flight_scene::vector::style::Palette;
use flight_scene::{Ground, OrbitCamera, Track, TrackShown};

use crate::theme;

/// How far from the track a click still picks it, in points
const PICK_DISTANCE: f32 = 10.0;
/// Points kept clear around a name of the map
const LABEL_ROOM: f32 = 6.0;

/// Points between a road's name and the same name again along it
const SAME_ROAD: f32 = 320.0;
/// Points between the places tried for a name along its road
const ROAD_STEP: f32 = 80.0;
/// The most a road may turn under a name within the height of a letter, as on web maps: more
/// and its letters would run into one another
const MAX_TURN: f32 = std::f32::consts::FRAC_PI_4;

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

/// The names of the map, each over its place on the land: the ones that matter the most first,
/// and none over another; the roads' last, each following its road letter by letter, again
/// and again along a long one, where the road does not turn too sharply. They fade with the
/// land toward the horizon, between the two distances of `fog` from the camera's target. Each
/// stands on the land at the height `height_at` gives there, where it is known.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_labels(
    painter: &egui::Painter,
    rect: Rect,
    camera: &OrbitCamera,
    ground: &Ground,
    height_at: &dyn Fn(f64, f64) -> Option<f32>,
    fog: [f32; 2],
    palette: Palette,
    labels: &[(TileId, Label)],
) {
    let middle = camera.target;
    let size = [rect.width(), rect.height()];
    let mut order: Vec<&(TileId, Label)> = labels.iter().collect();
    order.sort_by_key(|(_, label)| (label.kind, label.rank));
    let mut taken: Vec<Covered> = Vec::new();
    let mut roads: Vec<(&str, Pos2)> = Vec::new();
    for (tile, label) in order {
        let Some(place) = on_land(ground, height_at, *tile, label.at) else {
            continue;
        };
        let away = (f64::from(place[0]) - middle[0]).hypot(f64::from(place[1]) - middle[1]) as f32;
        let seen = 1.0 - ((away - fog[0]) / (fog[1] - fog[0]).max(1.0)).clamp(0.0, 1.0);
        if seen < 0.15 {
            continue;
        }
        let points = match label.kind {
            LabelKind::City => 15.0,
            LabelKind::Town => 13.0,
            LabelKind::Village => 12.0,
            LabelKind::Suburb | LabelKind::Water | LabelKind::Peak => 11.0,
            LabelKind::Road => 10.5,
        };
        let font = FontId::proportional(points);
        let (ink, around) = palette.label(label.kind == LabelKind::Water);
        let color = |[r, g, b, _]: [u8; 4]| Color32::from_rgb(r, g, b).gamma_multiply(seen);
        let (ink, around) = (color(ink), color(around));
        let galley = painter.layout_no_wrap(label.text.clone(), font.clone(), ink);
        // A piece of text turned around its middle, with the color of the land around its
        // letters: read on roads and water alike
        let write = |galley: &std::sync::Arc<egui::Galley>, at: Pos2, angle: f32| {
            let copy = |offset: (f32, f32), color: Color32| {
                let corner = at - galley.size() / 2.0 + egui::vec2(offset.0, offset.1);
                painter.add(
                    egui::epaint::TextShape::new(corner, galley.clone(), color)
                        .with_override_text_color(color)
                        .with_angle_and_anchor(angle, Align2::CENTER_CENTER),
                );
            };
            for offset in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                copy(offset, around);
            }
            copy((0.0, 0.0), ink);
        };
        if label.kind != LabelKind::Road {
            let Some([x, y]) = camera.project(place, size) else {
                continue;
            };
            let at = rect.min + egui::vec2(x, y);
            let covered = Covered::new(vec![Rect::from_center_size(at, galley.size())]);
            if rect.contains_rect(covered.around) && !taken.iter().any(|it| it.meets(&covered)) {
                taken.push(covered);
                write(&galley, at, 0.0);
            }
            continue;
        }
        // Its letters: where the middle of each is in the name, and its width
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
        // The road on the view, cut where it leaves the land or goes behind the camera
        let mut runs: Vec<Vec<Pos2>> = vec![Vec::new()];
        for &point in &label.path {
            let on_view = on_land(ground, height_at, *tile, point)
                .and_then(|place| camera.project(place, size))
                .map(|[x, y]| rect.min + egui::vec2(x, y));
            match on_view {
                Some(point) => runs.last_mut().unwrap().push(point),
                None => runs.push(Vec::new()),
            }
        }
        for run in runs {
            let line = Line::new(run);
            for center in line.places(width) {
                let at = line.point(center);
                if !rect.contains(at)
                    || roads
                        .iter()
                        .any(|(text, other)| *text == label.text && other.distance(at) < SAME_ROAD)
                {
                    continue;
                }
                let Some(placed) = line.follow(center, &letters, width, height) else {
                    continue;
                };
                let covered = Covered::new(
                    placed
                        .iter()
                        .map(|(_, at, _)| Rect::from_center_size(*at, egui::Vec2::splat(height)))
                        .collect(),
                );
                if !rect.contains_rect(covered.around) || taken.iter().any(|it| it.meets(&covered))
                {
                    continue;
                }
                taken.push(covered);
                roads.push((&label.text, at));
                for (letter, at, angle) in placed {
                    if !letter.is_whitespace() {
                        let galley = painter.layout_no_wrap(letter.to_string(), font.clone(), ink);
                        write(&galley, at, angle);
                    }
                }
            }
        }
    }
}

/// Where a point of a tile, 0 to 1 from its north-west corner, is in the scene: on the land;
/// none where its height isn't known
fn on_land(
    ground: &Ground,
    height_at: &dyn Fn(f64, f64) -> Option<f32>,
    tile: TileId,
    at: [f32; 2],
) -> Option<flight_scene::math::Vec3> {
    let tiles = f64::from(1u32 << tile.z);
    let (lat, lon) = mercator_inverse(
        (f64::from(tile.x) + f64::from(at[0])) / tiles,
        (f64::from(tile.y) + f64::from(at[1])) / tiles,
    );
    Some(ground.position(lat, lon, height_at(lat, lon)?))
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

    /// How far along the line the middles of a name of that width may be: the line's middle
    /// first, then away from it on both sides, a step at a time. None on a line too short.
    fn places(&self, width: f32) -> Vec<f32> {
        let (length, room) = (self.length(), width / 2.0 + 2.0);
        let mut places = Vec::new();
        if self.points.len() < 2 || length < 2.0 * room {
            return places;
        }
        places.push(length / 2.0);
        let mut away = ROAD_STEP;
        while length / 2.0 - away >= room {
            places.extend([length / 2.0 - away, length / 2.0 + away]);
            away += ROAD_STEP;
        }
        places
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

/// A line of text in the middle of the view
pub(super) fn note(painter: &egui::Painter, rect: Rect, text: &str) {
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(13.0),
        theme::ink_3(),
    );
}

pub(super) fn pick(
    camera: &OrbitCamera,
    track: &Track,
    rect: Rect,
    pointer: Pos2,
    shown: TrackShown,
) -> Option<f64> {
    let size = [rect.width(), rect.height()];
    let shows = |t: f64| match shown {
        TrackShown::All => true,
        TrackShown::Until(until) => t <= until,
        TrackShown::Trail { now, seconds } => t <= now && t >= now - seconds,
        TrackShown::Hidden => false,
    };
    track
        .points
        .iter()
        .filter(|p| shows(p.t))
        .filter_map(|p| {
            let [x, y] = camera.project(p.position, size)?;
            Some((p.t, (rect.min + egui::vec2(x, y)).distance(pointer)))
        })
        .filter(|&(_, d)| d <= PICK_DISTANCE)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(t, _)| t)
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
    fn a_name_is_tried_from_the_middle_of_its_road_outward() {
        let line = Line::new(vec![Pos2::new(0.0, 0.0), Pos2::new(400.0, 0.0)]);
        assert_eq!(line.places(50.0), vec![200.0, 120.0, 280.0, 40.0, 360.0]);
        assert!(line.places(500.0).is_empty());
        assert!(Line::new(Vec::new()).places(10.0).is_empty());
    }
}
