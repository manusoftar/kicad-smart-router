//! Integer geometry primitives. All lengths are nanometres (`Nm`), matching KiCad's internal
//! unit, so conversions from KiCad are exact and no floating point enters collision decisions.
//!
//! Every predicate here works on *closed* sets: touching counts as intersecting. That is the
//! conservative choice for legality checks (two courtyards that touch are reported as a conflict).
//! Cross products are accumulated in `i128`: nm coordinates of a metre-scale board overflow `i64`
//! when multiplied.

use serde::{Deserialize, Serialize};
use std::ops::{Add, Sub};

/// Length in nanometres.
pub type Nm = i64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Point {
    pub x: Nm,
    pub y: Nm,
}

impl Point {
    pub const fn new(x: Nm, y: Nm) -> Self {
        Self { x, y }
    }
}

impl Add for Point {
    type Output = Point;
    fn add(self, o: Point) -> Point {
        Point::new(self.x + o.x, self.y + o.y)
    }
}

impl Sub for Point {
    type Output = Point;
    fn sub(self, o: Point) -> Point {
        Point::new(self.x - o.x, self.y - o.y)
    }
}

/// Axis-aligned rectangle, inclusive of its edges. Invariant: `min <= max` on both axes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub min: Point,
    pub max: Point,
}

impl Rect {
    /// Bounding box of a set of points; `None` when the slice is empty.
    pub fn bounding(points: &[Point]) -> Option<Self> {
        let first = points.first()?;
        let mut r = Rect {
            min: *first,
            max: *first,
        };
        for p in &points[1..] {
            r.min.x = r.min.x.min(p.x);
            r.min.y = r.min.y.min(p.y);
            r.max.x = r.max.x.max(p.x);
            r.max.y = r.max.y.max(p.y);
        }
        Some(r)
    }

    pub fn width(&self) -> Nm {
        self.max.x - self.min.x
    }

    pub fn height(&self) -> Nm {
        self.max.y - self.min.y
    }

    pub fn center(&self) -> Point {
        Point::new(
            self.min.x + self.width() / 2,
            self.min.y + self.height() / 2,
        )
    }

    /// True when the rectangles share any point (touching edges count).
    pub fn intersects(&self, other: &Rect) -> bool {
        self.min.x <= other.max.x
            && other.min.x <= self.max.x
            && self.min.y <= other.max.y
            && other.min.y <= self.max.y
    }

    /// Grow by `d` on every side (negative `d` shrinks; the result is not re-normalised).
    pub fn inflate(&self, d: Nm) -> Rect {
        Rect {
            min: Point::new(self.min.x - d, self.min.y - d),
            max: Point::new(self.max.x + d, self.max.y + d),
        }
    }

    pub fn translate(&self, by: Point) -> Rect {
        Rect {
            min: self.min + by,
            max: self.max + by,
        }
    }

    pub fn contains_rect(&self, other: &Rect) -> bool {
        self.min.x <= other.min.x
            && self.min.y <= other.min.y
            && self.max.x >= other.max.x
            && self.max.y >= other.max.y
    }

    pub fn contains_point(&self, p: Point) -> bool {
        self.min.x <= p.x && p.x <= self.max.x && self.min.y <= p.y && p.y <= self.max.y
    }

    /// Corners counter-clockwise in a Y-up frame (order does not matter to the predicates here).
    pub fn to_polygon(&self) -> Vec<Point> {
        vec![
            self.min,
            Point::new(self.max.x, self.min.y),
            self.max,
            Point::new(self.min.x, self.max.y),
        ]
    }
}

/// Twice the signed area of a simple polygon (positive when counter-clockwise in a Y-up frame).
pub fn signed_area2(poly: &[Point]) -> i128 {
    if poly.len() < 3 {
        return 0;
    }
    let mut acc: i128 = 0;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        acc += i128::from(a.x) * i128::from(b.y) - i128::from(b.x) * i128::from(a.y);
    }
    acc
}

/// Rotation in thousandths of a degree, normalised to `0..360_000`.
pub fn normalize_mdeg(angle: i32) -> i32 {
    angle.rem_euclid(360_000)
}

/// Rotate `p` about the origin by a multiple of 90 degrees, using KiCad's convention (Y points
/// down, positive = counter-clockwise on screen, i.e. `RotatePoint`): 90 degrees maps `(x, y)` to
/// `(y, -x)`. Returns `None` for other angles.
pub fn rotate_quarter(p: Point, angle_mdeg: i32) -> Option<Point> {
    match normalize_mdeg(angle_mdeg) {
        0 => Some(p),
        90_000 => Some(Point::new(p.y, -p.x)),
        180_000 => Some(Point::new(-p.x, -p.y)),
        270_000 => Some(Point::new(-p.y, p.x)),
        _ => None,
    }
}

/// Rotate with KiCad's convention. Quarter turns are exact; other angles are rounded to the
/// nearest nanometre (the same rounding the Python adapter uses).
pub fn rotate(p: Point, angle_mdeg: i32) -> Point {
    if let Some(q) = rotate_quarter(p, angle_mdeg) {
        return q;
    }
    let a = f64::from(angle_mdeg).to_radians() / 1000.0;
    let (s, c) = a.sin_cos();
    let (x, y) = (p.x as f64, p.y as f64);
    Point::new(
        (x * c + y * s).round() as Nm,
        (-x * s + y * c).round() as Nm,
    )
}

/// Sign of the cross product `(b - a) x (c - a)`: >0, 0 or <0.
pub fn orient(a: Point, b: Point, c: Point) -> i32 {
    let v = i128::from(b.x - a.x) * i128::from(c.y - a.y)
        - i128::from(b.y - a.y) * i128::from(c.x - a.x);
    v.signum() as i32
}

/// `p` lies on the closed segment `a-b` (assumes `p` is collinear with it).
fn within_box(a: Point, b: Point, p: Point) -> bool {
    a.x.min(b.x) <= p.x && p.x <= a.x.max(b.x) && a.y.min(b.y) <= p.y && p.y <= a.y.max(b.y)
}

pub fn point_on_segment(p: Point, a: Point, b: Point) -> bool {
    orient(a, b, p) == 0 && within_box(a, b, p)
}

/// Closed segments `a-b` and `c-d` share at least one point.
pub fn segments_intersect(a: Point, b: Point, c: Point, d: Point) -> bool {
    let (o1, o2, o3, o4) = (
        orient(a, b, c),
        orient(a, b, d),
        orient(c, d, a),
        orient(c, d, b),
    );
    if o1 * o2 < 0 && o3 * o4 < 0 {
        return true;
    }
    (o1 == 0 && within_box(a, b, c))
        || (o2 == 0 && within_box(a, b, d))
        || (o3 == 0 && within_box(c, d, a))
        || (o4 == 0 && within_box(c, d, b))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Containment {
    Inside,
    Boundary,
    Outside,
}

/// Where `p` lies relative to the simple polygon `poly` (implicit closing edge).
pub fn point_in_polygon(p: Point, poly: &[Point]) -> Containment {
    let n = poly.len();
    if n < 3 {
        return Containment::Outside;
    }
    let mut inside = false;
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        if point_on_segment(p, a, b) {
            return Containment::Boundary;
        }
        // Half-open rule on y avoids double counting vertices.
        if (a.y > p.y) != (b.y > p.y) {
            // x of the edge at p.y, compared exactly: p.x < a.x + (p.y-a.y)*(b.x-a.x)/(b.y-a.y)
            let lhs = i128::from(p.x - a.x) * i128::from(b.y - a.y);
            let rhs = i128::from(p.y - a.y) * i128::from(b.x - a.x);
            let crosses = if b.y > a.y { lhs < rhs } else { lhs > rhs };
            if crosses {
                inside = !inside;
            }
        }
    }
    if inside {
        Containment::Inside
    } else {
        Containment::Outside
    }
}

fn edges(poly: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    (0..poly.len()).map(move |i| (poly[i], poly[(i + 1) % poly.len()]))
}

fn any_edges_intersect(a: &[Point], b: &[Point]) -> bool {
    edges(a).any(|(p, q)| edges(b).any(|(r, s)| segments_intersect(p, q, r, s)))
}

/// The closed polygons `a` and `b` share at least one point (touching counts).
pub fn polygons_intersect(a: &[Point], b: &[Point]) -> bool {
    let (Some(ra), Some(rb)) = (Rect::bounding(a), Rect::bounding(b)) else {
        return false;
    };
    if !ra.intersects(&rb) {
        return false;
    }
    any_edges_intersect(a, b)
        || point_in_polygon(a[0], b) != Containment::Outside
        || point_in_polygon(b[0], a) != Containment::Outside
}

/// Distance from `p` to the closed segment `a-b`, in nm.
pub fn point_segment_distance(p: Point, a: Point, b: Point) -> f64 {
    let (px, py) = ((p.x - a.x) as f64, (p.y - a.y) as f64);
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        ((px * dx + py * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (px - t * dx).hypot(py - t * dy)
}

/// Distance between the closed segments `a-b` and `c-d` (0 when they touch).
pub fn segment_distance(a: Point, b: Point, c: Point, d: Point) -> f64 {
    if segments_intersect(a, b, c, d) {
        return 0.0;
    }
    point_segment_distance(a, c, d)
        .min(point_segment_distance(b, c, d))
        .min(point_segment_distance(c, a, b))
        .min(point_segment_distance(d, a, b))
}

/// Distance from the segment `a-b` to the closed polygon (0 when touching or inside).
pub fn segment_polygon_distance(a: Point, b: Point, poly: &[Point]) -> f64 {
    if point_in_polygon(a, poly) != Containment::Outside {
        return 0.0;
    }
    edges(poly)
        .map(|(c, d)| segment_distance(a, b, c, d))
        .fold(f64::INFINITY, f64::min)
}

/// The closed polygons touch, or come closer than `d` to each other.
pub fn polygons_closer_than(a: &[Point], b: &[Point], d: Nm) -> bool {
    if polygons_intersect(a, b) {
        return true;
    }
    let near = |from: &[Point], to: &[Point]| {
        from.iter()
            .any(|&p| edges(to).any(|(q, r)| point_segment_distance(p, q, r) < d as f64))
    };
    near(a, b) || near(b, a)
}

/// `inner` lies strictly inside `outer`: no shared boundary point at all.
pub fn polygon_strictly_inside(inner: &[Point], outer: &[Point]) -> bool {
    let (Some(ri), Some(ro)) = (Rect::bounding(inner), Rect::bounding(outer)) else {
        return false;
    };
    ro.contains_rect(&ri)
        && !any_edges_intersect(inner, outer)
        && point_in_polygon(inner[0], outer) == Containment::Inside
}

/// The closed segment `a-b` touches the closed rectangle `r`.
pub fn segment_intersects_rect(a: Point, b: Point, r: &Rect) -> bool {
    if r.contains_point(a) || r.contains_point(b) {
        return true;
    }
    let seg_box = Rect::bounding(&[a, b]).expect("two points");
    if !seg_box.intersects(r) {
        return false;
    }
    edges(&r.to_polygon()).any(|(p, q)| segments_intersect(a, b, p, q))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: Nm, y: Nm) -> Point {
        Point::new(x, y)
    }

    fn square(x0: Nm, y0: Nm, s: Nm) -> Vec<Point> {
        vec![p(x0, y0), p(x0 + s, y0), p(x0 + s, y0 + s), p(x0, y0 + s)]
    }

    #[test]
    fn bounding_of_empty_is_none() {
        assert_eq!(Rect::bounding(&[]), None);
    }

    #[test]
    fn bounding_and_size() {
        let r = Rect::bounding(&[p(5, -2), p(-3, 7), p(0, 0)]).unwrap();
        assert_eq!(r.min, p(-3, -2));
        assert_eq!(r.max, p(5, 7));
        assert_eq!((r.width(), r.height()), (8, 9));
    }

    #[test]
    fn touching_rects_intersect_separated_do_not() {
        let a = Rect::bounding(&[p(0, 0), p(10, 10)]).unwrap();
        let touch = Rect::bounding(&[p(10, 0), p(20, 10)]).unwrap();
        let apart = Rect::bounding(&[p(11, 0), p(20, 10)]).unwrap();
        assert!(a.intersects(&touch));
        assert!(!a.intersects(&apart));
        assert!(a.inflate(1).intersects(&apart));
    }

    #[test]
    fn area_sign_follows_winding() {
        let ccw = square(0, 0, 4);
        assert_eq!(signed_area2(&ccw), 32);
        let cw: Vec<_> = ccw.iter().rev().copied().collect();
        assert_eq!(signed_area2(&cw), -32);
        assert_eq!(signed_area2(&ccw[..2]), 0);
    }

    #[test]
    fn area_does_not_overflow_at_board_scale() {
        let s = 2_000_000_000i64;
        assert_eq!(
            signed_area2(&square(0, 0, s)),
            2 * i128::from(s) * i128::from(s)
        );
    }

    /// Same vectors as `python/kicad_adapter/transform.py::rotate`, which is verified against a
    /// real KiCad 10.0.8 in `tests_kicad/test_transform_vs_kicad.py`.
    #[test]
    fn rotation_matches_kicad_convention() {
        let v = p(3, 1);
        assert_eq!(rotate_quarter(v, 90_000), Some(p(1, -3)));
        assert_eq!(rotate_quarter(v, 180_000), Some(p(-3, -1)));
        assert_eq!(rotate_quarter(v, 270_000), Some(p(-1, 3)));
        assert_eq!(rotate_quarter(v, -90_000), Some(p(-1, 3)));
        assert_eq!(rotate_quarter(v, 360_000), Some(v));
        assert_eq!(rotate_quarter(v, 45_000), None);
        // 30 degrees of (1 mm, 0): (cos30, -sin30) mm, rounded to nm.
        assert_eq!(rotate(p(1_000_000, 0), 30_000), p(866_025, -500_000));
        assert_eq!(rotate(v, 90_000), p(1, -3));
    }

    #[test]
    fn segment_intersection_cases() {
        assert!(segments_intersect(p(0, 0), p(10, 10), p(0, 10), p(10, 0)));
        assert!(segments_intersect(p(0, 0), p(10, 0), p(10, 0), p(20, 5))); // shared end
        assert!(segments_intersect(p(0, 0), p(10, 0), p(5, 0), p(15, 0))); // collinear overlap
        assert!(!segments_intersect(p(0, 0), p(10, 0), p(11, 0), p(15, 0)));
        assert!(!segments_intersect(p(0, 0), p(10, 0), p(0, 1), p(10, 1)));
        assert!(!segments_intersect(p(0, 0), p(10, 10), p(6, 5), p(20, 5)));
    }

    #[test]
    fn point_in_polygon_cases() {
        // Non-convex "U": the notch (4..6 x 4..10) is outside.
        let u = vec![
            p(0, 0),
            p(10, 0),
            p(10, 10),
            p(6, 10),
            p(6, 4),
            p(4, 4),
            p(4, 10),
            p(0, 10),
        ];
        assert_eq!(point_in_polygon(p(2, 5), &u), Containment::Inside);
        assert_eq!(point_in_polygon(p(5, 6), &u), Containment::Outside);
        assert_eq!(point_in_polygon(p(5, 4), &u), Containment::Boundary);
        assert_eq!(point_in_polygon(p(0, 0), &u), Containment::Boundary);
        assert_eq!(point_in_polygon(p(11, 5), &u), Containment::Outside);
        // A ray through a vertex must not double count.
        assert_eq!(point_in_polygon(p(-5, 4), &u), Containment::Outside);
        assert_eq!(point_in_polygon(p(2, 4), &u), Containment::Inside);
    }

    #[test]
    fn polygon_overlap_and_containment() {
        let a = square(0, 0, 10);
        assert!(polygons_intersect(&a, &square(5, 5, 10)));
        assert!(polygons_intersect(&a, &square(10, 0, 5))); // touching
        assert!(!polygons_intersect(&a, &square(11, 0, 5)));
        assert!(polygons_intersect(&a, &square(2, 2, 3))); // fully inside
        assert!(polygons_intersect(&square(2, 2, 3), &a));
        assert!(polygon_strictly_inside(&square(2, 2, 3), &a));
        assert!(!polygon_strictly_inside(&square(0, 2, 3), &a)); // touches the edge
        assert!(!polygon_strictly_inside(&square(8, 8, 3), &a));
        assert!(!polygon_strictly_inside(&a, &square(2, 2, 3)));
    }

    #[test]
    fn non_convex_outline_rejects_bridging_polygon() {
        // A bar spanning the notch of a U has all vertices inside, but its edges cross out.
        let u = vec![
            p(0, 0),
            p(10, 0),
            p(10, 10),
            p(6, 10),
            p(6, 4),
            p(4, 4),
            p(4, 10),
            p(0, 10),
        ];
        let bar = vec![p(1, 6), p(9, 6), p(9, 8), p(1, 8)];
        assert!(!polygon_strictly_inside(&bar, &u));
        let ok = vec![p(1, 1), p(9, 1), p(9, 3), p(1, 3)];
        assert!(polygon_strictly_inside(&ok, &u));
    }

    #[test]
    fn polygon_proximity() {
        let a = square(0, 0, 10);
        assert!(polygons_closer_than(&a, &square(13, 0, 5), 4));
        assert!(!polygons_closer_than(&a, &square(13, 0, 5), 3)); // exactly 3 apart
        // Two diamonds whose bounding boxes overlap while the shapes stay apart.
        let d1 = vec![p(0, 10), p(10, 0), p(20, 10), p(10, 20)];
        let d2: Vec<Point> = d1.iter().map(|&q| q + p(14, 14)).collect();
        assert!(!polygons_closer_than(&d1, &d2, 2));
        assert!(polygons_closer_than(&d1, &d2, 9));
    }

    #[test]
    fn distances() {
        assert_eq!(segment_distance(p(0, 0), p(10, 0), p(0, 3), p(10, 3)), 3.0);
        assert_eq!(segment_distance(p(0, 0), p(10, 0), p(5, -5), p(5, 5)), 0.0);
        assert_eq!(segment_distance(p(0, 0), p(0, 0), p(3, 4), p(3, 4)), 5.0);
        let s = square(10, 0, 10);
        assert_eq!(segment_polygon_distance(p(0, 5), p(6, 5), &s), 4.0);
        assert_eq!(segment_polygon_distance(p(12, 5), p(14, 5), &s), 0.0);
    }

    #[test]
    fn segment_vs_rect() {
        let r = Rect::bounding(&[p(0, 0), p(10, 10)]).unwrap();
        assert!(segment_intersects_rect(p(-5, 5), p(15, 5), &r)); // passes through
        assert!(segment_intersects_rect(p(2, 2), p(3, 3), &r)); // inside
        assert!(segment_intersects_rect(p(10, -5), p(10, 15), &r)); // along an edge
        assert!(!segment_intersects_rect(p(11, -5), p(11, 15), &r));
        assert!(!segment_intersects_rect(p(-5, 12), p(12, 30), &r)); // diagonal, misses
    }
}
