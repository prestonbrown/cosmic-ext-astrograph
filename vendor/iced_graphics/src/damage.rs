//! Compute the damage between frames.
use crate::core::{Point, Rectangle};

/// Diffs the damage regions given some previous and current primitives.
pub fn diff<T>(
    previous: &[T],
    current: &[T],
    bounds: impl Fn(&T) -> Vec<Rectangle>,
    diff: impl Fn(&T, &T) -> Vec<Rectangle>,
) -> Vec<Rectangle> {
    let damage = previous.iter().zip(current).flat_map(|(a, b)| diff(a, b));

    if previous.len() == current.len() {
        damage.collect()
    } else {
        let (smaller, bigger) = if previous.len() < current.len() {
            (previous, current)
        } else {
            (current, previous)
        };

        // Extend damage by the added/removed primitives
        damage
            .chain(bigger[smaller.len()..].iter().flat_map(bounds))
            .collect()
    }
}

/// Computes the damage regions given some previous and current primitives.
pub fn list<T>(
    previous: &[T],
    current: &[T],
    bounds: impl Fn(&T) -> Vec<Rectangle>,
    are_equal: impl Fn(&T, &T) -> bool,
) -> Vec<Rectangle> {
    diff(previous, current, &bounds, |a, b| {
        if are_equal(a, b) {
            vec![]
        } else {
            bounds(a).into_iter().chain(bounds(b)).collect()
        }
    })
}

/// Groups the given damage regions that are close together inside the given
/// bounds.
pub fn group(mut damage: Vec<Rectangle>, bounds: Rectangle) -> Vec<Rectangle> {
    const AREA_THRESHOLD: f32 = 20_000.0;

    damage.sort_by(|a, b| {
        a.center()
            .distance_slow(Point::ORIGIN)
            .total_cmp(&b.center().distance_slow(Point::ORIGIN))
    });

    let mut output = Vec::new();
    let mut scaled = damage
        .into_iter()
        .filter_map(|region| region.intersection(&bounds))
        .filter(|region| region.width >= 1.0 && region.height >= 1.0);

    if let Some(mut current) = scaled.next() {
        for region in scaled {
            let union = current.union(&region);

            if union.area() - current.area() - region.area() <= AREA_THRESHOLD {
                current = union;
            } else {
                output.push(current);
                current = region;
            }
        }

        output.push(current);
    }

    merge_close(&mut output, AREA_THRESHOLD);

    output
}

/// Merges any two regions whose union adds no more than `threshold` of uncovered area, until no such pair is left.
/// The pass above only looks at neighbors in distance order, so rows of a long list stay separate regions.
fn merge_close(regions: &mut Vec<Rectangle>, threshold: f32) {
    'again: loop {
        for i in 0..regions.len() {
            for j in i + 1..regions.len() {
                let union = regions[i].union(&regions[j]);

                if union.area() - regions[i].area() - regions[j].area() <= threshold {
                    regions[i] = union;
                    let _ = regions.swap_remove(j);
                    continue 'again;
                }
            }
        }

        break;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Rectangle {
        Rectangle {
            x,
            y,
            width,
            height,
        }
    }

    const SCREEN: Rectangle = Rectangle {
        x: 0.0,
        y: 0.0,
        width: 4000.0,
        height: 4000.0,
    };

    /// The distance-order pass sees these as P, Q, R and leaves them apart, though P and R nearly touch.
    #[test]
    fn regions_that_nearly_touch_are_merged_even_when_another_sits_between_them_in_distance_order() {
        let p = rect(0.0, 0.0, 400.0, 50.0);
        let q = rect(0.0, 205.0, 10.0, 10.0);
        let r = rect(0.0, 60.0, 400.0, 50.0);
        let mut got = group(vec![p, q, r], SCREEN);
        got.sort_by(|a, b| a.y.total_cmp(&b.y));
        assert_eq!(got, vec![rect(0.0, 0.0, 400.0, 110.0), q]);
    }

    #[test]
    fn far_apart_regions_stay_separate() {
        let a = rect(0.0, 0.0, 100.0, 100.0);
        let b = rect(3000.0, 3000.0, 100.0, 100.0);
        assert_eq!(group(vec![a, b], SCREEN).len(), 2);
    }

    #[test]
    fn regions_outside_the_bounds_or_empty_are_dropped() {
        let inside = rect(10.0, 10.0, 20.0, 20.0);
        let out = rect(5000.0, 5000.0, 20.0, 20.0);
        let empty = rect(50.0, 50.0, 0.5, 30.0);
        assert_eq!(group(vec![inside, out, empty], SCREEN), vec![inside]);
    }

    /// Whatever the merging does, no damaged point may be left uncovered.
    #[test]
    fn every_damaged_point_stays_covered() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move |n: u32| {
            seed ^= seed >> 12;
            seed ^= seed << 25;
            seed ^= seed >> 27;
            (seed.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as u32 % n
        };
        for _ in 0..2000 {
            let input: Vec<Rectangle> = (0..1 + next(12))
                .map(|_| {
                    rect(
                        next(1000) as f32,
                        next(1000) as f32,
                        1.0 + next(300) as f32,
                        1.0 + next(120) as f32,
                    )
                })
                .collect();
            let out = group(input.clone(), SCREEN);
            for r in &input {
                for (x, y) in [(r.x, r.y), (r.x + r.width - 0.5, r.y + r.height - 0.5)] {
                    assert!(
                        out.iter().any(|o| o.contains(Point::new(x, y))),
                        "{input:?} -> {out:?}"
                    );
                }
            }
        }
    }
}
