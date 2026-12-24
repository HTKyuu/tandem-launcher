//! Where things stand that wrap into lines, and where one of them goes.

use gpui::{Pixels, Point, point, px};

/// So far the pointer has to go before a press becomes a drag.
pub const START: Pixels = px(5.);
/// So close to its upper or lower edge the list scrolls: the further out the
/// pointer is, the faster, up to `FASTEST` after `RAMP`.
const EDGE: Pixels = px(12.);
const RAMP: Pixels = px(40.);
/// In pixels per millisecond.
const FASTEST: f32 = 0.25;

/// The upper left corners of elements that stand in lines. `room` is the width of
/// a line, `step` the way from one line to the next.
pub fn lines(widths: &[Pixels], room: Pixels, gap: Pixels, step: Pixels) -> Vec<Point<Pixels>> {
    let mut next = point(px(0.), px(0.));
    let corner = |width: &Pixels| {
        // Sizes that aren't whole can be off by a tiny bit.
        if next.x > px(0.) && next.x + *width > room + px(0.01) {
            next = point(px(0.), next.y + step);
        }
        let corner = next;
        next.x += *width + gap;
        corner
    };
    widths.iter().map(corner).collect()
}

/// Which of the places is nearest: first the line counts, then the way to the side.
pub fn nearest(places: &[Point<Pixels>], to: Point<Pixels>) -> usize {
    let off = |place: &Point<Pixels>| ((place.y - to.y).abs(), (place.x - to.x).abs());
    let ways = places.iter().map(off).enumerate();
    let least = ways.min_by(|(_, a), (_, b)| a.partial_cmp(b).expect("sizes are numbers"));
    least.map_or(0, |(place, _)| place)
}

/// The same with one moved from its place to another.
pub fn moved<T: Clone>(all: &[T], from: usize, to: usize) -> Vec<T> {
    let mut all = all.to_vec();
    let one = all.remove(from);
    all.insert(to, one);
    all
}

/// How fast the list scrolls, negative upwards. `start` is where the drag began:
/// whoever takes something near the edge doesn't mean to scroll yet.
pub fn speed(start: Pixels, pointer: Pixels, top: Pixels, bottom: Pixels) -> f32 {
    let (above, below) = (top + EDGE - pointer, pointer - (bottom - EDGE));
    let ramp = |way: Pixels| (way / RAMP).min(1.) * FASTEST;
    if below > px(0.) && pointer > start {
        ramp(below)
    } else if above > px(0.) && pointer < start {
        -ramp(above)
    } else {
        0.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    #[test]
    fn what_doesnt_fit_goes_to_the_next_line() {
        let widths = [60., 60., 100., 30.].map(px);
        let corners = lines(&widths, px(130.), px(6.), px(38.));
        assert_eq!(corners, [at(0., 0.), at(66., 0.), at(0., 38.), at(0., 76.)]);
        // One that is too wide still has a line of its own.
        assert_eq!(lines(&[px(300.)], px(100.), px(6.), px(38.)), [at(0., 0.)]);
    }

    #[test]
    fn the_line_counts_before_the_way_to_the_side() {
        let places = [at(0., 0.), at(100., 0.), at(0., 38.)];
        assert_eq!(nearest(&places, at(90., 10.)), 1);
        assert_eq!(nearest(&places, at(90., 30.)), 2);
    }

    #[test]
    fn one_moves_and_the_others_keep_their_order() {
        assert_eq!(moved(&[1, 2, 3, 4], 0, 2), [2, 3, 1, 4]);
        assert_eq!(moved(&[1, 2, 3, 4], 3, 0), [4, 1, 2, 3]);
    }

    #[test]
    fn it_scrolls_near_the_edges_but_not_at_the_start() {
        let speed = |start: f32, pointer: f32| speed(px(start), px(pointer), px(0.), px(100.));
        assert_eq!(speed(50., 60.), 0.);
        assert_eq!(speed(50., 108.), FASTEST / 2.);
        assert_eq!(speed(50., 500.), FASTEST);
        assert_eq!(speed(50., -8.), -FASTEST / 2.);
        assert_eq!(speed(95., 93.), 0.);
    }
}
