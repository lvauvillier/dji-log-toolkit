//! Polygons cut into triangles, holes and all, as roofs are: each hole joined to the outline by
//! a bridge to the nearest corner it sees, which makes one ring of them, whose ears are then
//! cut off one by one, as earcut does.

/// Twice the area of a ring, positive counterclockwise
pub(crate) fn signed_area(points: &[[f32; 2]]) -> f32 {
    (0..points.len())
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % points.len()]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum()
}

/// Twice the area of a triangle, positive counterclockwise
pub(crate) fn cross(o: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

/// The triangles of a polygon, counterclockwise: `points` holds its outline, counterclockwise,
/// then its holes, clockwise, each `holes` giving where one starts. A hole no bridge reaches is
/// left out, covered.
pub(crate) fn triangulate(points: &[[f32; 2]], holes: &[usize]) -> Vec<[usize; 3]> {
    let ends: Vec<usize> = holes.iter().copied().chain([points.len()]).collect();
    let outline_end = ends[0];
    if outline_end < 3 {
        return Vec::new();
    }
    let rings: Vec<std::ops::Range<usize>> = std::iter::once(0..outline_end)
        .chain(ends.windows(2).map(|w| w[0]..w[1]))
        .filter(|ring| ring.len() >= 3)
        .collect();
    let mut ring: Vec<usize> = (0..outline_end).collect();
    let mut bridges: Vec<(usize, usize)> = Vec::new();
    // The holes from the one farthest east: its bridge is the least in the way of the others
    let mut order: Vec<&std::ops::Range<usize>> = rings[1..].iter().collect();
    order.sort_by(|a, b| {
        let east =
            |r: &std::ops::Range<usize>| r.clone().map(|i| points[i][0]).fold(f32::MIN, f32::max);
        east(b).total_cmp(&east(a))
    });
    for hole in order {
        if let Some((from, to)) = bridge(points, &rings, &ring, hole.clone(), &bridges) {
            // Over the bridge, round the hole, and back
            let at = corner(points, &ring, to, points[from]);
            let start = from - hole.start;
            let round = (0..=hole.len()).map(|k| hole.start + (start + k) % hole.len());
            let back: Vec<usize> = round.chain([to]).collect();
            ring.splice(at + 1..at + 1, back);
            bridges.push((from, to));
        }
    }
    cut_ears(points, ring)
}

/// The corner of the ring a hole is joined to, and the hole's corner it starts from: the
/// nearest pair whose segment crosses no edge nor bridge, through the polygon
fn bridge(
    points: &[[f32; 2]],
    rings: &[std::ops::Range<usize>],
    ring: &[usize],
    hole: std::ops::Range<usize>,
    bridges: &[(usize, usize)],
) -> Option<(usize, usize)> {
    let mut pairs: Vec<(f32, usize, usize)> = Vec::new();
    for from in hole.clone() {
        for &to in ring {
            let (p, q) = (points[from], points[to]);
            pairs.push(((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2), from, to));
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let edges = rings.iter().flat_map(|r| {
        r.clone()
            .map(move |i| (i, if i + 1 == r.end { r.start } else { i + 1 }))
    });
    let edges: Vec<(usize, usize)> = edges.chain(bridges.iter().copied()).collect();
    pairs.into_iter().find_map(|(_, from, to)| {
        let (p, q) = (points[from], points[to]);
        if p == q {
            return None;
        }
        let crosses = edges.iter().any(|&(a, b)| {
            ![a, b].contains(&from)
                && ![a, b].contains(&to)
                && points[a] != p
                && points[a] != q
                && points[b] != p
                && points[b] != q
                && crossing(p, q, points[a], points[b])
        });
        let middle = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
        let inside = rings
            .iter()
            .filter(|r| {
                let r = (*r).clone();
                let n = r.len();
                (0..n)
                    .filter(|&k| {
                        let (a, b) = (points[r.start + k], points[r.start + (k + 1) % n]);
                        (a[1] > middle[1]) != (b[1] > middle[1])
                            && middle[0] < (b[0] - a[0]) * (middle[1] - a[1]) / (b[1] - a[1]) + a[0]
                    })
                    .count()
                    % 2
                    == 1
            })
            .count()
            % 2
            == 1;
        (!crosses && inside).then_some((from, to))
    })
}

/// Where in the ring a bridge to `toward` leaves a corner: the ring may pass the corner more
/// than once, over other bridges, and the bridge leaves it where it goes into the polygon, in
/// the angle between the edges in and out
fn corner(points: &[[f32; 2]], ring: &[usize], to: usize, toward: [f32; 2]) -> usize {
    let n = ring.len();
    let passes: Vec<usize> = (0..n).filter(|&k| ring[k] == to).collect();
    passes
        .iter()
        .copied()
        .find(|&k| {
            let (prev, at, next) = (
                points[ring[(k + n - 1) % n]],
                points[ring[k]],
                points[ring[(k + 1) % n]],
            );
            let (after_in, before_out) =
                (cross(prev, at, toward) > 0.0, cross(at, next, toward) > 0.0);
            if cross(prev, at, next) >= 0.0 {
                after_in && before_out
            } else {
                after_in || before_out
            }
        })
        .or(passes.first().copied())
        .unwrap_or(0)
}

/// Whether two segments cross, each through the other
fn crossing(p: [f32; 2], q: [f32; 2], a: [f32; 2], b: [f32; 2]) -> bool {
    let (d1, d2) = (cross(p, q, a), cross(p, q, b));
    let (d3, d4) = (cross(a, b, p), cross(a, b, q));
    (d1 > 0.0) != (d2 > 0.0)
        && (d3 > 0.0) != (d4 > 0.0)
        && d1 != 0.0
        && d2 != 0.0
        && d3 != 0.0
        && d4 != 0.0
}

/// The triangles of a ring, counterclockwise, its ears cut off one by one: a corner that turns
/// left with no other corner in its triangle. Corners in a straight line go without a
/// triangle; a ring that has no ear left, not simple, has its corners that turn left cut off
/// as they are, never a triangle out of it on the right.
fn cut_ears(points: &[[f32; 2]], mut left: Vec<usize>) -> Vec<[usize; 3]> {
    let mut triangles = Vec::with_capacity(left.len().saturating_sub(2));
    let mut misses = 0;
    let mut i = 0;
    let mut forced = false;
    while left.len() > 3 {
        let n = left.len();
        let (a, b, c) = (left[(i + n - 1) % n], left[i % n], left[(i + 1) % n]);
        let (pa, pb, pc) = (points[a], points[b], points[c]);
        let turn = cross(pa, pb, pc);
        let scale = (pa[0] - pc[0]).abs().max((pa[1] - pc[1]).abs()).max(1e-6);
        if turn.abs() <= 1e-6 * scale * scale {
            // In a straight line, or back on itself: nothing to cover
            left.remove(i % n);
            misses = 0;
            continue;
        }
        let ear = turn > 0.0
            && (forced
                || left.iter().all(|&k| {
                    let p = points[k];
                    k == a
                        || k == b
                        || k == c
                        || p == pa
                        || p == pb
                        || p == pc
                        || !(cross(pa, pb, p) >= 0.0
                            && cross(pb, pc, p) >= 0.0
                            && cross(pc, pa, p) >= 0.0)
                }));
        if ear {
            triangles.push([a, b, c]);
            left.remove(i % n);
            misses = 0;
            forced = false;
        } else {
            i += 1;
            misses += 1;
            if misses > n {
                if forced {
                    // Nothing turns left: nothing to cover
                    return triangles;
                }
                forced = true;
                misses = 0;
            }
        }
    }
    if left.len() == 3 && cross(points[left[0]], points[left[1]], points[left[2]]) > 0.0 {
        triangles.push([left[0], left[1], left[2]]);
    }
    triangles
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(points: &[[f32; 2]], triangles: &[[usize; 3]]) -> f32 {
        triangles
            .iter()
            .map(|&[a, b, c]| cross(points[a], points[b], points[c]) / 2.0)
            .sum()
    }

    fn covers(points: &[[f32; 2]], triangles: &[[usize; 3]], p: [f32; 2]) -> bool {
        triangles.iter().any(|&[a, b, c]| {
            let (pa, pb, pc) = (points[a], points[b], points[c]);
            cross(pa, pb, p) > 0.0 && cross(pb, pc, p) > 0.0 && cross(pc, pa, p) > 0.0
        })
    }

    #[test]
    fn an_l_shaped_roof_is_cut_into_four_triangles() {
        // An L, counterclockwise: its notch must not be covered
        let l = [
            [0.0, 0.0],
            [2.0, 0.0],
            [2.0, 1.0],
            [1.0, 1.0],
            [1.0, 2.0],
            [0.0, 2.0],
        ];
        let triangles = triangulate(&l, &[]);
        assert_eq!(triangles.len(), 4);
        assert!((area(&l, &triangles) - 3.0).abs() < 1e-5);
        assert!(triangles
            .iter()
            .all(|&[a, b, c]| cross(l[a], l[b], l[c]) > 0.0));
        assert!(!covers(&l, &triangles, [1.5, 1.5]));
    }

    #[test]
    fn a_roof_around_a_courtyard_leaves_it_open() {
        // A square of 10 around a courtyard of 4, clockwise
        let points = [
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [0.0, 10.0],
            [3.0, 3.0],
            [3.0, 7.0],
            [7.0, 7.0],
            [7.0, 3.0],
        ];
        let triangles = triangulate(&points, &[4]);
        assert!((area(&points, &triangles) - 84.0).abs() < 1e-3);
        assert!(!covers(&points, &triangles, [5.0, 5.0]));
        assert!(covers(&points, &triangles, [1.0, 5.0]));
        assert!(covers(&points, &triangles, [9.0, 5.0]));
    }

    #[test]
    fn a_roof_with_two_courtyards_leaves_both_open() {
        let points = [
            [0.0, 0.0],
            [20.0, 0.0],
            [20.0, 10.0],
            [0.0, 10.0],
            [2.0, 2.0],
            [2.0, 8.0],
            [8.0, 8.0],
            [8.0, 2.0],
            [12.0, 2.0],
            [12.0, 8.0],
            [18.0, 8.0],
            [18.0, 2.0],
        ];
        let triangles = triangulate(&points, &[4, 8]);
        assert!((area(&points, &triangles) - 128.0).abs() < 1e-3);
        assert!(!covers(&points, &triangles, [5.0, 5.0]));
        assert!(!covers(&points, &triangles, [15.0, 5.0]));
        assert!(covers(&points, &triangles, [10.0, 4.3]));
    }

    #[test]
    fn courtyards_bridged_to_the_same_corner_are_both_left_open() {
        // A roof from a tile of Paris: a sliver of a courtyard cut at the tile's edge, and a
        // courtyard inside, both nearest to the same corner of the outline
        let points = [
            [1002.65137, 1609.762],
            [1016.07306, 1594.0438],
            [1021.1829, 1594.0438],
            [1027.865, 1601.117],
            [1019.9897, 1609.762],
            [1016.0294, 1609.762],
            [1017.4488, 1609.762],
            [1016.4661, 1608.976],
            [1018.0384, 1607.4042],
            [1020.0037, 1605.4395],
            [1020.0037, 1604.2606],
            [1018.43146, 1603.0818],
            [1016.07306, 1605.4395],
        ];
        let triangles = triangulate(&points, &[5, 8]);
        let open =
            (signed_area(&points[..5]) + signed_area(&points[5..8]) + signed_area(&points[8..]))
                / 2.0;
        assert!((area(&points, &triangles) - open).abs() < 0.1);
        assert!(!covers(&points, &triangles, [1018.5, 1605.0]));
    }

    #[test]
    fn a_ring_cut_back_on_itself_covers_nothing_out_of_it() {
        // A U cut at the edge of its tile: a zero-wide edge joins its arms along the cut
        let u = [
            [0.0, 0.0],
            [6.0, 0.0],
            [6.0, 4.0],
            [4.0, 4.0],
            [4.0, 2.0],
            [2.0, 2.0],
            [2.0, 4.0],
            [0.0, 4.0],
        ];
        let triangles = triangulate(&u, &[]);
        assert!((area(&u, &triangles) - 20.0).abs() < 1e-3);
        assert!(!covers(&u, &triangles, [3.0, 3.0]));
        // Its arms cut and joined back along y = 3
        let cut = [
            [0.0, 0.0],
            [6.0, 0.0],
            [6.0, 3.0],
            [4.0, 3.0],
            [4.0, 2.0],
            [2.0, 2.0],
            [2.0, 3.0],
            [4.0, 3.0],
            [2.0, 3.0],
            [0.0, 3.0],
        ];
        let triangles = triangulate(&cut, &[]);
        // Its body and the stubs of its arms, not the notch between them
        assert!((area(&cut, &triangles) - 16.0).abs() < 1e-3);
        assert!(!covers(&cut, &triangles, [3.0, 2.5]));
    }
}
