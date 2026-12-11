//! A vector tile as the map draws it: the polygons it fills and the lines it strokes, each with
//! its paint, in the order they are painted. Made once per tile, off the UI thread; the
//! renderer paints it into an image, at the tile's zoom or at a higher one for a part of it.
//!
//! Polygons are kept as fans of triangles around their first point, not cut into the triangles
//! that fill them: the renderer counts, with the stencil, how many times each pixel is covered
//! by the fans of a paint, turning one way minus the other, and fills those covered. Holes and
//! polygons that aren't simple cost nothing.

use super::mvt::{Kind, Layer, Tile};
use super::schema::{Labels, TileSchema};
use super::style::Paint;

/// A vertex of a polygon, in the tile: 0 to 1 from its north-west corner
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct FillVertex {
    pub position: [f32; 2],
}

/// A vertex of a segment of a line, widened by the shader: the segment, which of its corners
/// it is, and its paint
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct StrokeVertex {
    pub a: [f32; 2],
    pub b: [f32; 2],
    /// How far `a` is along its line, in the tile's units: where its dashes are
    pub along: f32,
    /// 0 at `a` and 1 at `b`; 0 on the right and 1 on the left; the paint
    pub corner: [u8; 4],
}

/// A step of the painting of a tile
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// The polygons of a paint: a range of the fills' indices
    Fill(Paint, std::ops::Range<u32>),
    /// Lines of some paints, in their order: a range of the strokes' indices
    Stroke(std::ops::Range<u32>),
}

/// A name on the map
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    /// In the tile, 0 to 1 from its north-west corner
    pub at: [f32; 2],
    pub text: String,
    pub kind: LabelKind,
    /// The lower, the more it matters among its kind
    pub rank: u32,
    /// The line a road's name is written along, in the tile as `at`; empty for the other names
    pub path: Vec<[f32; 2]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LabelKind {
    City,
    Town,
    Village,
    Suburb,
    Water,
    Peak,
    Road,
}

/// What the map draws of a tile
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drawing {
    pub fills: Vec<FillVertex>,
    pub fill_indices: Vec<u32>,
    pub strokes: Vec<StrokeVertex>,
    pub stroke_indices: Vec<u32>,
    pub steps: Vec<Step>,
    pub labels: Vec<Label>,
}

impl Drawing {
    /// The drawing of a tile in a schema, from its bytes; none if they aren't a tile's
    pub fn new<S: TileSchema>(bytes: &[u8]) -> Option<Drawing> {
        let tile = Tile::parse(bytes)?;
        // The paths of each paint, in the tile's units
        let mut paths: Vec<Vec<Vec<[f32; 2]>>> = vec![Vec::new(); Paint::COUNT];
        let mut labels = Vec::new();
        for layer in &tile.layers {
            let scale = 1.0 / layer.extent as f32;
            let scaled = |path: Vec<[f32; 2]>| -> Vec<[f32; 2]> {
                path.into_iter()
                    .map(|p| [p[0] * scale, p[1] * scale])
                    .collect()
            };
            let role = S::role(layer.name);
            if role == Default::default() {
                continue;
            }
            let keys = S::keys(layer);
            match role.labels {
                Labels::Places => labels.extend(names::<S>(layer, &keys, scale)),
                Labels::Roads => labels.extend(roads::<S>(layer, &keys, scale)),
                Labels::None => {}
            }
            if !role.painted {
                continue;
            }
            for feature in &layer.features {
                let Some(paint) = S::paint(layer, &keys, feature) else {
                    continue;
                };
                let casing = paint.casing();
                if paint.fills() != (feature.kind == Kind::Polygon) {
                    continue;
                }
                for path in feature.paths() {
                    let path = scaled(path);
                    if let Some(casing) = casing {
                        paths[casing as usize].push(path.clone());
                    }
                    paths[paint as usize].push(path);
                }
            }
        }
        let mut drawing = Drawing {
            labels,
            ..Drawing::default()
        };
        for paint in Paint::ALL {
            let paths = &paths[paint as usize];
            if paths.is_empty() {
                continue;
            }
            if paint.fills() {
                let first = drawing.fill_indices.len() as u32;
                for ring in paths {
                    drawing.fan(ring);
                }
                let last = drawing.fill_indices.len() as u32;
                if last > first {
                    drawing.steps.push(Step::Fill(paint, first..last));
                }
            } else {
                let first = drawing.stroke_indices.len() as u32;
                for line in paths {
                    drawing.stroke(line, paint);
                }
                let last = drawing.stroke_indices.len() as u32;
                match drawing.steps.last_mut() {
                    // After other lines: with them
                    Some(Step::Stroke(range)) => range.end = last,
                    _ if last > first => drawing.steps.push(Step::Stroke(first..last)),
                    _ => {}
                }
            }
        }
        Some(drawing)
    }

    /// A ring as a fan of triangles around its first point
    fn fan(&mut self, ring: &[[f32; 2]]) {
        if ring.len() < 3 {
            return;
        }
        let first = self.fills.len() as u32;
        self.fills
            .extend(ring.iter().map(|&position| FillVertex { position }));
        for k in 1..ring.len() as u32 - 1 {
            self.fill_indices.extend([first, first + k, first + k + 1]);
        }
    }

    /// A line as a quad per segment
    fn stroke(&mut self, line: &[[f32; 2]], paint: Paint) {
        let mut along = 0.0;
        for pair in line.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let length = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
            if length == 0.0 {
                continue;
            }
            let first = self.strokes.len() as u32;
            for (end, side) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                self.strokes.push(StrokeVertex {
                    a,
                    b,
                    along,
                    corner: [end, side, paint as u8, 0],
                });
            }
            self.stroke_indices.extend([
                first,
                first + 1,
                first + 2,
                first + 2,
                first + 1,
                first + 3,
            ]);
            along += length;
        }
    }
}

/// The names of a layer of names, in the tile only: a name in the margin around it is its
/// neighbor's
fn names<S: TileSchema>(layer: &Layer, keys: &S::Keys, scale: f32) -> Vec<Label> {
    let mut labels = Vec::new();
    for feature in &layer.features {
        if feature.kind != Kind::Point {
            continue;
        }
        let Some(text) = S::name(layer, keys, feature).filter(|text| !text.is_empty()) else {
            continue;
        };
        let Some((kind, rank)) = S::place(layer, keys, feature) else {
            continue;
        };
        let Some(at) = feature
            .paths()
            .first()
            .and_then(|path| path.first().copied())
        else {
            continue;
        };
        let at = [at[0] * scale, at[1] * scale];
        if !(0.0..1.0).contains(&at[0]) || !(0.0..1.0).contains(&at[1]) {
            continue;
        }
        labels.push(Label {
            at,
            text: text.to_owned(),
            kind,
            rank,
            path: Vec::new(),
        });
    }
    labels
}

/// A line, in the tile
type Path = Vec<[f32; 2]>;

/// The names of the roads of a layer, each with the line it is written along: the pieces of a
/// road that follow one another are joined, as a name needs room and a road is often cut at
/// each crossing
fn roads<S: TileSchema>(layer: &Layer, keys: &S::Keys, scale: f32) -> Vec<Label> {
    // The pieces of each road, by its name and how much it matters
    let mut named: Vec<(&str, u32, Vec<Path>)> = Vec::new();
    for feature in &layer.features {
        if feature.kind != Kind::Line {
            continue;
        }
        let Some(text) = S::name(layer, keys, feature).filter(|text| !text.is_empty()) else {
            continue;
        };
        let Some(rank) = S::road(layer, keys, feature) else {
            continue;
        };
        let pieces = feature.paths().into_iter().map(|path| {
            path.into_iter()
                .map(|p| [p[0] * scale, p[1] * scale])
                .collect::<Vec<_>>()
        });
        match named.iter_mut().find(|(other, ..)| *other == text) {
            Some((_, best, paths)) => {
                *best = (*best).min(rank);
                paths.extend(pieces);
            }
            None => named.push((text, rank, pieces.collect())),
        }
    }
    let mut labels = Vec::new();
    for (text, rank, pieces) in named {
        for path in joined(pieces) {
            let Some(at) = middle(&path) else {
                continue;
            };
            labels.push(Label {
                at,
                text: text.to_owned(),
                kind: LabelKind::Road,
                rank,
                path,
            });
        }
    }
    labels
}

/// Lines joined end to end where one starts or ends at the end of another
fn joined(mut pieces: Vec<Path>) -> Vec<Path> {
    pieces.retain(|piece| piece.len() >= 2);
    let mut lines: Vec<Path> = Vec::new();
    while let Some(mut line) = pieces.pop() {
        // Grown from its end, then turned around and grown from its start
        for _ in 0..2 {
            while let Some(next) = pieces.iter().position(|piece| {
                piece[0] == line[line.len() - 1] || piece[piece.len() - 1] == line[line.len() - 1]
            }) {
                let mut piece = pieces.swap_remove(next);
                if piece[0] != line[line.len() - 1] {
                    piece.reverse();
                }
                line.extend_from_slice(&piece[1..]);
            }
            line.reverse();
        }
        lines.push(line);
    }
    lines
}

/// The point halfway along a line
fn middle(path: &[[f32; 2]]) -> Option<[f32; 2]> {
    let length = |a: [f32; 2], b: [f32; 2]| (b[0] - a[0]).hypot(b[1] - a[1]);
    let half = path.windows(2).map(|s| length(s[0], s[1])).sum::<f32>() / 2.0;
    let mut along = 0.0;
    for segment in path.windows(2) {
        let step = length(segment[0], segment[1]);
        if along + step >= half && step > 0.0 {
            let t = (half - along) / step;
            return Some([
                segment[0][0] + (segment[1][0] - segment[0][0]) * t,
                segment[0][1] + (segment[1][1] - segment[0][1]) * t,
            ]);
        }
        along += step;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vector::mvt::testing::{tile, Tag, Written};
    use crate::vector::schema::{MapboxStreets, OpenMapTiles};

    fn square(x: i64, y: i64, side: i64) -> Vec<[i64; 2]> {
        vec![[x, y], [x + side, y], [x + side, y + side], [x, y + side]]
    }

    /// Several layers in one tile: tiles of one layer, one after the other
    fn layers(parts: &[Vec<u8>]) -> Vec<u8> {
        parts.concat()
    }

    #[test]
    fn a_tile_is_drawn_in_the_order_of_its_paints() {
        let bytes = layers(&[
            tile(
                "transportation",
                4096,
                &[
                    Written {
                        kind: 2,
                        paths: vec![vec![[0, 0], [2048, 0], [2048, 2048]]],
                        tags: vec![("class", Tag::Text("minor"))],
                    },
                    Written {
                        kind: 2,
                        paths: vec![vec![[0, 100], [4096, 100]]],
                        tags: vec![("class", Tag::Text("ferry"))],
                    },
                ],
            ),
            tile(
                "water",
                4096,
                &[Written {
                    kind: 3,
                    paths: vec![square(0, 0, 4096), square(1000, 1000, 100)],
                    tags: vec![("class", Tag::Text("lake"))],
                }],
            ),
            tile(
                "building",
                4096,
                &[Written {
                    kind: 3,
                    paths: vec![square(10, 10, 10)],
                    tags: vec![],
                }],
            ),
        ]);
        let drawing = Drawing::new::<OpenMapTiles>(&bytes).unwrap();
        // The water, the buildings over it, then the road: its casing and itself, in one step
        assert_eq!(
            drawing.steps,
            vec![
                Step::Fill(Paint::Water, 0..12),
                Step::Fill(Paint::Building, 12..18),
                Step::Stroke(0..24),
            ]
        );
        assert_eq!(drawing.fills.len(), 12);
        assert_eq!(drawing.fills[2].position, [1.0, 1.0]);
        // Two segments, cased: the casing first, and the second segment further along its line
        assert_eq!(drawing.strokes.len(), 16);
        assert_eq!(drawing.strokes[0].corner[2], Paint::MinorCasing as u8);
        assert_eq!(drawing.strokes[8].corner[2], Paint::Minor as u8);
        assert_eq!(drawing.strokes[4].along, 0.5);
        assert!(Drawing::new::<OpenMapTiles>(b"junk").is_none());
    }

    #[test]
    fn the_names_of_a_tile_are_its_labels() {
        let bytes = layers(&[
            tile(
                "place",
                4096,
                &[
                    Written {
                        kind: 1,
                        paths: vec![vec![[2048, 1024]]],
                        tags: vec![
                            ("name", Tag::Text("Annecy")),
                            ("class", Tag::Text("town")),
                            ("rank", Tag::Double(7.0)),
                        ],
                    },
                    // A country, and a village in the tile's margin
                    Written {
                        kind: 1,
                        paths: vec![vec![[100, 100]]],
                        tags: vec![
                            ("name", Tag::Text("France")),
                            ("class", Tag::Text("country")),
                        ],
                    },
                    Written {
                        kind: 1,
                        paths: vec![vec![[-20, 100]]],
                        tags: vec![
                            ("name", Tag::Text("Sevrier")),
                            ("class", Tag::Text("village")),
                        ],
                    },
                ],
            ),
            tile(
                "mountain_peak",
                4096,
                &[Written {
                    kind: 1,
                    paths: vec![vec![[4000, 4000]]],
                    tags: vec![("name", Tag::Text("Semnoz"))],
                }],
            ),
        ]);
        let drawing = Drawing::new::<OpenMapTiles>(&bytes).unwrap();
        assert_eq!(drawing.labels.len(), 2);
        let town = &drawing.labels[0];
        assert_eq!(
            (town.text.as_str(), town.kind, town.rank),
            ("Annecy", LabelKind::Town, 7)
        );
        assert_eq!(town.at, [0.5, 0.25]);
        assert_eq!(drawing.labels[1].kind, LabelKind::Peak);
    }

    #[test]
    fn a_tile_of_mapbox_streets_is_drawn_and_named_as_one_of_openmaptiles() {
        let road =
            |path: Vec<[i64; 2]>, tags: Vec<(&'static str, Tag<'static>)>| -> Written<'static> {
                Written {
                    kind: 2,
                    paths: vec![path],
                    tags,
                }
            };
        let point = |at: [i64; 2], tags: Vec<(&'static str, Tag<'static>)>| -> Written<'static> {
            Written {
                kind: 1,
                paths: vec![vec![at]],
                tags,
            }
        };
        let bytes = layers(&[
            tile(
                "road",
                4096,
                &[
                    road(
                        vec![[0, 2048], [4096, 2048]],
                        vec![
                            ("class", Tag::Text("street")),
                            ("name", Tag::Text("Rue Haute")),
                            ("name_script", Tag::Text("Latin")),
                        ],
                    ),
                    // In a tunnel, a ramp, and a rail that isn't a road
                    road(
                        vec![[0, 100], [4096, 100]],
                        vec![
                            ("class", Tag::Text("motorway")),
                            ("structure", Tag::Text("tunnel")),
                        ],
                    ),
                    road(
                        vec![[0, 300], [4096, 300]],
                        vec![("class", Tag::Text("motorway_link"))],
                    ),
                    road(
                        vec![[0, 500], [4096, 500]],
                        vec![
                            ("class", Tag::Text("major_rail")),
                            ("name", Tag::Text("Ligne 3")),
                        ],
                    ),
                ],
            ),
            tile(
                "building",
                4096,
                &[
                    Written {
                        kind: 3,
                        paths: vec![square(10, 10, 10)],
                        tags: vec![("extrude", Tag::Text("true"))],
                    },
                    Written {
                        kind: 3,
                        paths: vec![square(100, 100, 10)],
                        tags: vec![("underground", Tag::Text("true"))],
                    },
                ],
            ),
            tile(
                "place_label",
                4096,
                &[
                    point(
                        [2048, 1024],
                        vec![
                            ("name", Tag::Text("Annecy")),
                            ("name_script", Tag::Text("Latin")),
                            ("class", Tag::Text("settlement")),
                            ("type", Tag::Text("town")),
                            ("symbolrank", Tag::Double(9.0)),
                        ],
                    ),
                    point(
                        [100, 100],
                        vec![
                            ("name", Tag::Text("France")),
                            ("class", Tag::Text("country")),
                        ],
                    ),
                    // The number of a block of Japan: not a place
                    point(
                        [200, 200],
                        vec![
                            ("name", Tag::Text("7")),
                            ("class", Tag::Text("settlement_subdivision")),
                            ("type", Tag::Text("block")),
                        ],
                    ),
                    // Written in another script: its English name
                    point(
                        [1000, 1000],
                        vec![
                            ("name", Tag::Text("Αθήνα")),
                            ("name_en", Tag::Text("Athens")),
                            ("name_script", Tag::Text("Greek")),
                            ("class", Tag::Text("settlement")),
                            ("type", Tag::Text("city")),
                        ],
                    ),
                ],
            ),
            tile(
                "natural_label",
                4096,
                &[
                    point(
                        [4000, 4000],
                        vec![
                            ("name", Tag::Text("Semnoz")),
                            ("class", Tag::Text("landform")),
                            ("maki", Tag::Text("mountain")),
                        ],
                    ),
                    point(
                        [3000, 3000],
                        vec![
                            ("name", Tag::Text("Lac d'Annecy")),
                            ("class", Tag::Text("water")),
                        ],
                    ),
                ],
            ),
        ]);
        let drawing = Drawing::new::<MapboxStreets>(&bytes).unwrap();
        // The building above the ground only, then the roads: the street and the ramp cased,
        // the motorway faint in its tunnel, the rail cased
        assert_eq!(drawing.steps[0], Step::Fill(Paint::Building, 0..6));
        let paints: std::collections::BTreeSet<u8> = drawing
            .strokes
            .iter()
            .map(|vertex| vertex.corner[2])
            .collect();
        let expected: std::collections::BTreeSet<u8> = [
            Paint::TunnelMajor,
            Paint::MinorCasing,
            Paint::Minor,
            Paint::RailCasing,
            Paint::Rail,
        ]
        .map(|paint| paint as u8)
        .into();
        assert_eq!(paints, expected);
        let named: Vec<(&str, LabelKind, u32)> = drawing
            .labels
            .iter()
            .map(|label| (label.text.as_str(), label.kind, label.rank))
            .collect();
        assert_eq!(
            named,
            vec![
                ("Rue Haute", LabelKind::Road, 4),
                ("Annecy", LabelKind::Town, 9),
                ("Athens", LabelKind::City, u32::MAX),
                ("Semnoz", LabelKind::Peak, u32::MAX),
                ("Lac d'Annecy", LabelKind::Water, u32::MAX),
            ]
        );
    }

    #[test]
    fn the_pieces_of_a_road_are_joined_under_its_name() {
        let piece = |path: Vec<[i64; 2]>, name: &'static str, class: &'static str| Written {
            kind: 2,
            paths: vec![path],
            tags: vec![("name", Tag::Text(name)), ("class", Tag::Text(class))],
        };
        let bytes = layers(&[tile(
            "transportation_name",
            4096,
            &[
                piece(vec![[0, 2048], [1024, 2048]], "Rue Haute", "minor"),
                // The next piece, drawn the other way round
                piece(vec![[3072, 2048], [1024, 2048]], "Rue Haute", "tertiary"),
                piece(vec![[0, 0], [0, 1024]], "Chemin Bas", "path"),
                piece(vec![[0, 0], [4096, 0]], "Ligne 3", "rail"),
            ],
        )]);
        let drawing = Drawing::new::<OpenMapTiles>(&bytes).unwrap();
        assert_eq!(drawing.labels.len(), 2);
        let road = &drawing.labels[0];
        assert_eq!(
            (road.text.as_str(), road.kind, road.rank),
            ("Rue Haute", LabelKind::Road, 3)
        );
        assert_eq!(road.path.len(), 3);
        assert_eq!(road.at, [0.375, 0.5]);
        assert_eq!(drawing.labels[1].text, "Chemin Bas");
    }
}
