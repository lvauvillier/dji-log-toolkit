//! The pan going on by itself once let go, as on web maps: from the speed of the drag over its
//! last moments, slowing down to a stop, as MapLibre's pan inertia.

/// How long a move of the drag is kept, in seconds, and the time its speed is measured over
const KEPT: f64 = 0.16;
const MEASURED: f64 = 0.06;
/// The share of the drag's speed the pan goes on at, the fastest it goes on at, in points a
/// second, and how fast it slows down, in points a second each second
const LINEARITY: f32 = 0.3;
const FASTEST: f32 = 1400.0;
const DECELERATION: f32 = 2500.0;
/// The share of the way to the horizon the pan goes on for at most, tilted: past it, the land
/// is so far up the view that a point is kilometers
const TO_HORIZON: f32 = 0.75;

/// The moves of a drag, each with when it was, in seconds: the last few only
#[derive(Debug, Default, Clone)]
pub struct Moves(Vec<(f64, [f32; 2])>);

impl Moves {
    /// Keeps a move of the drag, in points, made by `now`
    pub fn record(&mut self, now: f64, delta: [f32; 2]) {
        self.drain(now);
        self.0.push((now, delta));
    }

    fn drain(&mut self, now: f64) {
        self.0.retain(|(time, _)| now - time <= KEPT);
    }

    /// The pan once the drag is let go at `now`, on a view whose horizon is `horizon` points
    /// above its middle: none where it went too slowly, or stood still before it was let go.
    /// The speed is measured up to `now`, not to the last move, so that a drag held still
    /// before it is let go goes on slower, down to not at all. A move happened before it was
    /// kept, so the first only marks when the time measured starts.
    pub fn release(&mut self, now: f64, horizon: f32) -> Option<Coast> {
        self.drain(now);
        let moves = std::mem::take(&mut self.0);
        // Those of the last moments, at least the last two
        let start = moves
            .iter()
            .position(|(time, _)| now - time <= MEASURED)
            .unwrap_or(moves.len())
            .min(moves.len().saturating_sub(2));
        let moves = &moves[start..];
        if moves.len() < 2 {
            return None;
        }
        let moved = moves[1..].iter().fold([0.0f32; 2], |sum, (_, delta)| {
            [sum[0] + delta[0], sum[1] + delta[1]]
        });
        let length = moved[0].hypot(moved[1]);
        let seconds = (now - moves[0].0) as f32;
        if length <= 0.0 || seconds <= 0.0 {
            return None;
        }
        let speed = (length * LINEARITY / seconds).min(FASTEST);
        let duration = speed / (DECELERATION * LINEARITY);
        // Never as far as the horizon up the view, nor past it
        let way = (speed * duration / 2.0).min(horizon.max(0.0) * TO_HORIZON);
        if way <= 0.0 {
            return None;
        }
        Some(Coast {
            started: None,
            seconds: f64::from(duration),
            offset: [moved[0] / length * way, moved[1] / length * way],
            done: 0.0,
        })
    }
}

/// A pan going on by itself
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coast {
    /// When it started, in seconds, from its first frame
    started: Option<f64>,
    seconds: f64,
    /// All the way it goes, in points across and down the view
    pub offset: [f32; 2],
    /// The share of it gone so far
    done: f32,
}

impl Coast {
    /// The way it goes since the last frame, at `now`, in points across and down the view, and
    /// whether it is over
    pub fn step(&mut self, now: f64) -> ([f32; 2], bool) {
        let started = *self.started.get_or_insert(now);
        let progress = ((now - started) / self.seconds.max(1e-6)).clamp(0.0, 1.0);
        let share = ease_out(progress as f32);
        let step = share - self.done;
        self.done = share;
        (self.offset.map(|v| v * step), progress >= 1.0)
    }
}

/// MapLibre's inertia easing, a cubic Bézier through (0, 0), (0.3, 1): fast first, gently to a
/// stop
fn ease_out(t: f32) -> f32 {
    let bezier = |s: f32, p1: f32, p2: f32| {
        let r = 1.0 - s;
        3.0 * r * r * s * p1 + 3.0 * r * s * s * p2 + s * s * s
    };
    // The point of the curve at that time, by halves
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..30 {
        let mid = (lo + hi) / 2.0;
        if bezier(mid, 0.0, 0.3) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bezier((lo + hi) / 2.0, 0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drag of `per_frame` points every 60th of a second for a third of a second, let go
    /// `held` seconds after its last move
    fn drag(per_frame: [f32; 2], held: f64) -> Option<Coast> {
        let mut moves = Moves::default();
        let mut now = 0.0;
        for _ in 0..20 {
            now += 1.0 / 60.0;
            moves.record(now, per_frame);
        }
        moves.release(now + held, f32::INFINITY)
    }

    #[test]
    fn a_pan_let_go_goes_on_the_same_way_slowing_down() {
        // 600 points a second to the right: on at 180, for 0.24 s, 21.6 points
        let coast = drag([10.0, 0.0], 0.0).unwrap();
        assert!((coast.seconds - 0.24).abs() < 1e-3, "{}", coast.seconds);
        assert!((coast.offset[0] - 21.6).abs() < 0.1, "{:?}", coast.offset);
        assert!(coast.offset[1].abs() < 1e-4);
        // All of it once over, faster first
        let mut coast = coast;
        let (first, _) = coast.step(0.0);
        assert!(first[0].abs() < 1e-4, "{first:?}");
        let (early, over) = coast.step(0.06);
        assert!(!over);
        let (late, over) = coast.step(0.18);
        assert!(!over && late[0] > 0.0);
        assert!(early[0] > late[0] / 2.0, "{early:?} {late:?}");
        let (_, over) = coast.step(0.3);
        assert!(over);
        assert!((coast.done - 1.0).abs() < 1e-5);
    }

    #[test]
    fn a_pan_held_still_before_it_is_let_go_goes_on_slower_or_not_at_all() {
        let quick = drag([10.0, 0.0], 0.0).unwrap();
        let slower = drag([10.0, 0.0], 0.03).unwrap();
        assert!(slower.offset[0] < quick.offset[0]);
        assert!(drag([10.0, 0.0], 0.2).is_none());
    }

    #[test]
    fn a_fling_goes_on_no_faster_than_the_fastest_nor_up_to_the_horizon() {
        let fling = drag([0.0, -200.0], 0.0).unwrap();
        let fastest = FASTEST / (DECELERATION * LINEARITY);
        assert!((fling.seconds - f64::from(fastest)).abs() < 1e-3);
        let mut moves = Moves::default();
        for k in 1..=20 {
            moves.record(f64::from(k) / 60.0, [0.0, -200.0]);
        }
        let tilted = moves.release(20.0 / 60.0, 100.0).unwrap();
        assert!(
            (tilted.offset[1] + 75.0).abs() < 1e-3,
            "{:?}",
            tilted.offset
        );
    }

    #[test]
    fn the_easing_goes_from_still_to_all_the_way() {
        assert!(ease_out(0.0).abs() < 1e-4);
        assert!((ease_out(1.0) - 1.0).abs() < 1e-4);
        assert!(ease_out(0.25) > 0.5);
    }
}
