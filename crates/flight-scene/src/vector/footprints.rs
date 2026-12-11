//! The buildings of a vector tile, as footprints to raise from the ground.

use super::mvt::Tile;
use super::schema::TileSchema;
use crate::buildings::Footprint;
use crate::geo::{mercator_inverse, TileId};

/// Meters high of a building whose tile doesn't tell
const HEIGHT: f32 = 8.0;

/// The buildings of a vector tile in a schema at least `lowest` meters high, with their
/// courtyards: each part cut at the tile's edge, where the next tile takes it on
pub fn footprints<S: TileSchema>(id: TileId, bytes: &[u8], lowest: f32) -> Vec<Footprint> {
    let Some(tile) = Tile::parse(bytes) else {
        return Vec::new();
    };
    let Some(layer) = tile.layer(S::BUILDINGS) else {
        return Vec::new();
    };
    let extent = f64::from(layer.extent);
    let tiles = f64::from(1u32 << id.z);
    let keys = S::keys(layer);
    let mut footprints = Vec::new();
    for feature in &layer.features {
        let Some(storeys) = S::building(layer, &keys, feature) else {
            continue;
        };
        let height = storeys.height.unwrap_or(HEIGHT);
        if height < lowest {
            continue;
        }
        let min_height = storeys.min_height;
        // A ring of the tile cut at its edge, in latitudes and longitudes
        let place = |ring: &[super::mvt::Point]| -> Vec<(f64, f64)> {
            let ring: Vec<[f64; 2]> = ring
                .iter()
                .map(|p| [f64::from(p[0]), f64::from(p[1])])
                .collect();
            clip_to_square(&ring, extent)
                .iter()
                .map(|&[x, y]| {
                    mercator_inverse(
                        (f64::from(id.x) + x / extent) / tiles,
                        (f64::from(id.y) + y / extent) / tiles,
                    )
                })
                .collect()
        };
        for polygon in feature.polygons() {
            let Some((outer, holes)) = polygon.rings.split_first() else {
                continue;
            };
            let outline = place(outer);
            if outline.len() >= 3 {
                footprints.push(Footprint {
                    outline,
                    holes: holes
                        .iter()
                        .map(|hole| place(hole))
                        .filter(|hole| hole.len() >= 3)
                        .collect(),
                    height,
                    min_height,
                });
            }
        }
    }
    footprints
}

/// A polygon cut to the square from 0 to `side`, by each of its edges in turn
fn clip_to_square(polygon: &[[f64; 2]], side: f64) -> Vec<[f64; 2]> {
    let mut points = polygon.to_vec();
    if points.first() == points.last() {
        points.pop();
    }
    // Inside of an edge: an axis, a limit, and whether the inside is below it
    for (axis, limit, below) in [
        (0, 0.0, false),
        (0, side, true),
        (1, 0.0, false),
        (1, side, true),
    ] {
        let inside = |p: [f64; 2]| {
            if below {
                p[axis] <= limit
            } else {
                p[axis] >= limit
            }
        };
        let cut = |a: [f64; 2], b: [f64; 2]| {
            let t = (limit - a[axis]) / (b[axis] - a[axis]);
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
        };
        let mut kept = Vec::with_capacity(points.len() + 4);
        for i in 0..points.len() {
            let (a, b) = (points[i], points[(i + 1) % points.len()]);
            match (inside(a), inside(b)) {
                (true, true) => kept.push(b),
                (true, false) => kept.push(cut(a, b)),
                (false, true) => {
                    kept.push(cut(a, b));
                    kept.push(b);
                }
                (false, false) => {}
            }
        }
        points = kept;
        if points.is_empty() {
            break;
        }
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vector::mvt::testing::{tile, Tag, Written};
    use crate::vector::schema::{MapboxStreets, OpenMapTiles};

    #[test]
    fn the_buildings_of_a_tile_are_footprints_in_the_area() {
        let id = TileId {
            z: 14,
            x: 8456,
            y: 5887,
        };
        let area = crate::geo::tile_area(id);
        let square = |x: i64, y: i64| vec![[x, y], [x + 100, y], [x + 100, y + 100], [x, y + 100]];
        let bytes = tile(
            "building",
            4096,
            &[
                Written {
                    kind: 3,
                    paths: vec![square(1000, 1000)],
                    tags: vec![("render_height", Tag::Double(20.0))],
                },
                // Without a height, and astride the east edge
                Written {
                    kind: 3,
                    paths: vec![square(4050, 2000)],
                    tags: vec![],
                },
                Written {
                    kind: 3,
                    paths: vec![square(3000, 3000)],
                    tags: vec![("hide_3d", Tag::Bool(true))],
                },
            ],
        );
        let all = footprints::<OpenMapTiles>(id, &bytes, 0.0);
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].height, all[1].height), (20.0, HEIGHT));
        assert!(all[1]
            .outline
            .iter()
            .all(|&(_, lon)| lon <= area.east + 1e-9));
        assert!(all[0]
            .outline
            .iter()
            .all(|&(lat, lon)| (area.south..area.north).contains(&lat)
                && (area.west..area.east).contains(&lon)));
        // The tall ones only
        assert_eq!(footprints::<OpenMapTiles>(id, &bytes, 15.0).len(), 1);
        assert!(footprints::<OpenMapTiles>(id, b"junk", 0.0).is_empty());
    }

    #[test]
    fn the_buildings_of_mapbox_streets_stand_on_their_parts() {
        let id = TileId {
            z: 16,
            x: 33824,
            y: 23548,
        };
        let square = |x: i64, y: i64| vec![[x, y], [x + 100, y], [x + 100, y + 100], [x, y + 100]];
        let building = |x: i64, tags: Vec<(&'static str, Tag<'static>)>| -> Written<'static> {
            Written {
                kind: 3,
                paths: vec![square(x, 1000)],
                tags,
            }
        };
        let bytes = tile(
            "building",
            4096,
            &[
                // The outline of a building of parts, and its part
                building(
                    100,
                    vec![
                        ("extrude", Tag::Text("false")),
                        ("height", Tag::Double(30.0)),
                    ],
                ),
                building(
                    100,
                    vec![
                        ("extrude", Tag::Text("true")),
                        ("height", Tag::Double(30.0)),
                        ("min_height", Tag::Double(10.0)),
                    ],
                ),
                building(
                    1000,
                    vec![("extrude", Tag::Text("true")), ("height", Tag::Double(6.0))],
                ),
                building(
                    2000,
                    vec![
                        ("extrude", Tag::Text("true")),
                        ("underground", Tag::Text("true")),
                    ],
                ),
            ],
        );
        let all = footprints::<MapboxStreets>(id, &bytes, 0.0);
        let heights: Vec<(f32, f32)> = all.iter().map(|f| (f.height, f.min_height)).collect();
        assert_eq!(heights, vec![(30.0, 10.0), (6.0, 0.0)]);
        assert_eq!(footprints::<MapboxStreets>(id, &bytes, 12.0).len(), 1);
    }

    #[test]
    fn a_building_is_cut_at_the_edge_of_its_tile() {
        // A square astride the right edge of a tile of 4096
        let square = [
            [4000.0, 100.0],
            [4200.0, 100.0],
            [4200.0, 300.0],
            [4000.0, 300.0],
        ];
        let cut = clip_to_square(&square, 4096.0);
        assert_eq!(cut.len(), 4);
        assert!(cut.iter().all(|p| p[0] <= 4096.0));
        assert!(cut.iter().any(|p| p[0] == 4096.0));
        // Out of the tile: nothing
        let out = [[5000.0, 0.0], [5100.0, 0.0], [5100.0, 100.0]];
        assert!(clip_to_square(&out, 4096.0).is_empty());
    }
}
