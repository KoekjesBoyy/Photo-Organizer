//! Geometry used by the DB post-processing: convex hull, minimum-area rectangle
//! (`cv2.minAreaRect`), rapidocr's point ordering rules, polygon mean score and
//! the reading-order sort of boxes.

/// A quadrilateral, 4 points `[x, y]`, ordered top-left, top-right, bottom-right, bottom-left.
pub type Quad = [[f32; 2]; 4];

/// Andrew's monotone chain convex hull; returns the hull counter-clockwise
/// (in image coordinates where y grows downwards this appears clockwise).
pub fn convex_hull(points: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut pts: Vec<(f64, f64)> = points.to_vec();
    pts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let mut hull: Vec<(f64, f64)> = Vec::with_capacity(pts.len() * 2);
    for &p in &pts {
        while hull.len() >= 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0 {
            hull.pop();
        }
        hull.push(p);
    }
    let lower_len = hull.len() + 1;
    for &p in pts.iter().rev().skip(1) {
        while hull.len() >= lower_len && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0 {
            hull.pop();
        }
        hull.push(p);
    }
    hull.pop();
    hull
}

/// A rotated rectangle: four corners plus its side lengths.
#[derive(Debug, Clone, Copy)]
pub struct RotatedRect {
    pub corners: [[f64; 2]; 4],
    pub width: f64,
    pub height: f64,
}

/// Minimum-area bounding rectangle of a point set (rotating calipers over the
/// convex hull), equivalent to `cv2.boxPoints(cv2.minAreaRect(pts))`.
pub fn min_area_rect(points: &[(f64, f64)]) -> RotatedRect {
    let hull = convex_hull(points);
    let degenerate = |pts: &[(f64, f64)]| {
        let p = pts.first().copied().unwrap_or((0.0, 0.0));
        let q = pts.last().copied().unwrap_or(p);
        RotatedRect { corners: [[p.0, p.1], [q.0, q.1], [q.0, q.1], [p.0, p.1]], width: 0.0, height: 0.0 }
    };
    if hull.len() < 3 {
        return degenerate(&hull);
    }
    let n = hull.len();
    let mut best: Option<(f64, RotatedRect)> = None;
    for i in 0..n {
        let a = hull[i];
        let b = hull[(i + 1) % n];
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-12 {
            continue;
        }
        let u = (dx / len, dy / len);
        let v = (-u.1, u.0);
        let (mut min_u, mut max_u, mut min_v, mut max_v) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for &p in &hull {
            let pu = p.0 * u.0 + p.1 * u.1;
            let pv = p.0 * v.0 + p.1 * v.1;
            min_u = min_u.min(pu);
            max_u = max_u.max(pu);
            min_v = min_v.min(pv);
            max_v = max_v.max(pv);
        }
        let w = max_u - min_u;
        let h = max_v - min_v;
        let area = w * h;
        if best.as_ref().is_none_or(|(a, _)| area < *a - 1e-9) {
            let corner = |cu: f64, cv: f64| [cu * u.0 + cv * v.0, cu * u.1 + cv * v.1];
            best = Some((
                area,
                RotatedRect {
                    corners: [corner(min_u, min_v), corner(max_u, min_v), corner(max_u, max_v), corner(min_u, max_v)],
                    width: w,
                    height: h,
                },
            ));
        }
    }
    best.map(|(_, r)| r).unwrap_or_else(|| degenerate(&hull))
}

/// Clipper's `Round(double)`: round half away from zero to an integer.
#[inline]
fn clipper_round(v: f64) -> f64 {
    if v < 0.0 {
        (v - 0.5).trunc()
    } else {
        (v + 0.5).trunc()
    }
}

/// Emulates rapidocr's `unclip`: `pyclipper.PyclipperOffset().AddPath(box, JT_ROUND,
/// ET_CLOSEDPOLYGON).Execute(delta)` for a convex polygon, including Clipper's
/// integer arithmetic (input coordinates truncated to integers, output vertices
/// rounded) and its arc discretisation (arc tolerance 0.25). Returns the offset
/// polygon's vertices; rapidocr then takes their minimum-area rectangle.
pub fn clipper_round_offset(poly: &[[f64; 2]], delta: f64) -> Vec<(f64, f64)> {
    // pyclipper converts the float path to integer points by truncation.
    let mut pts: Vec<(f64, f64)> = poly.iter().map(|p| (p[0].trunc(), p[1].trunc())).collect();
    pts.dedup();
    while pts.len() > 1 && pts.first() == pts.last() {
        pts.pop();
    }
    let n = pts.len();
    if n == 0 || delta.abs() < 1e-9 {
        return pts;
    }
    if n < 3 {
        // Clipper treats a 1-2 point closed path as a point/line; DB never produces these
        // (min side >= 3 px), so just return the points.
        return pts;
    }
    // ClipperOffset::FixOrientations — make the polygon positively oriented (Clipper's Area >= 0).
    let mut area = 0.0;
    let mut j = n - 1;
    for i in 0..n {
        area += (pts[j].0 + pts[i].0) * (pts[j].1 - pts[i].1);
        j = i;
    }
    if -area * 0.5 < 0.0 {
        pts.reverse();
    }
    // Edge unit normals: GetUnitNormal(pt1, pt2) = (dy, -dx) / len.
    let normals: Vec<(f64, f64)> = (0..n)
        .map(|i| {
            let a = pts[i];
            let b = pts[(i + 1) % n];
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = (dx * dx + dy * dy).sqrt();
            if len < 1e-12 {
                (0.0, 0.0)
            } else {
                (dy / len, -dx / len)
            }
        })
        .collect();
    // Arc discretisation (ClipperOffset::DoOffset, jtRound).
    let ad = delta.abs();
    let tol = 0.25f64.min(ad * 0.25);
    let mut steps = std::f64::consts::PI / (1.0 - tol / ad).acos();
    if steps > ad * std::f64::consts::PI {
        steps = ad * std::f64::consts::PI;
    }
    let (mut m_sin, m_cos) = ((2.0 * std::f64::consts::PI / steps).sin(), (2.0 * std::f64::consts::PI / steps).cos());
    let steps_per_rad = steps / (2.0 * std::f64::consts::PI);
    if delta < 0.0 {
        m_sin = -m_sin;
    }

    let mut out: Vec<(f64, f64)> = Vec::with_capacity(n * 8);
    let mut k = n - 1;
    for jj in 0..n {
        let (nk, nj) = (normals[k], normals[jj]);
        let src = pts[jj];
        let mut sin_a = nk.0 * nj.1 - nj.0 * nk.1;
        let cos_a = nk.0 * nj.0 + nk.1 * nj.1;
        if (sin_a * delta).abs() < 1.0 && cos_a > 0.0 {
            // (nearly) collinear edges: a single offset point
            out.push((clipper_round(src.0 + nk.0 * delta), clipper_round(src.1 + nk.1 * delta)));
        } else {
            sin_a = sin_a.clamp(-1.0, 1.0);
            if sin_a * delta < 0.0 {
                // concave corner
                out.push((clipper_round(src.0 + nk.0 * delta), clipper_round(src.1 + nk.1 * delta)));
                out.push(src);
                out.push((clipper_round(src.0 + nj.0 * delta), clipper_round(src.1 + nj.1 * delta)));
            } else {
                // convex corner: DoRound
                let a = sin_a.atan2(cos_a);
                let st = (clipper_round(steps_per_rad * a.abs()) as i64).max(1);
                let (mut x, mut y) = nk;
                for _ in 0..st {
                    out.push((clipper_round(src.0 + x * delta), clipper_round(src.1 + y * delta)));
                    let x2 = x;
                    x = x * m_cos - m_sin * y;
                    y = x2 * m_sin + y * m_cos;
                }
                out.push((clipper_round(src.0 + nj.0 * delta), clipper_round(src.1 + nj.1 * delta)));
            }
        }
        k = jj;
    }
    out
}

/// rapidocr `get_mini_boxes` point ordering: sort the 4 corners by x, then pick
/// top/bottom within the left pair and the right pair. Returns the ordered box
/// and the short side length.
pub fn mini_box_order(rect: &RotatedRect) -> ([[f64; 2]; 4], f64) {
    let mut pts = rect.corners;
    pts.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap_or(std::cmp::Ordering::Equal));
    let (i1, i4) = if pts[1][1] > pts[0][1] { (0, 1) } else { (1, 0) };
    let (i2, i3) = if pts[3][1] > pts[2][1] { (2, 3) } else { (3, 2) };
    ([pts[i1], pts[i2], pts[i3], pts[i4]], rect.width.min(rect.height))
}

/// rapidocr `order_points_clockwise` (imutils): top-left, top-right, bottom-right, bottom-left.
pub fn order_points_clockwise(pts: &[[f32; 2]; 4]) -> Quad {
    let mut p = *pts;
    p.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap_or(std::cmp::Ordering::Equal));
    let (mut left, mut right) = ([p[0], p[1]], [p[2], p[3]]);
    left.sort_by(|a, b| a[1].partial_cmp(&b[1]).unwrap_or(std::cmp::Ordering::Equal));
    right.sort_by(|a, b| a[1].partial_cmp(&b[1]).unwrap_or(std::cmp::Ordering::Equal));
    [left[0], right[0], right[1], left[1]]
}

/// Polygon area (shoelace) and perimeter of a closed polygon.
pub fn area_and_perimeter(poly: &[[f64; 2]]) -> (f64, f64) {
    let n = poly.len();
    let mut area = 0.0;
    let mut per = 0.0;
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        area += a[0] * b[1] - b[0] * a[1];
        per += ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
    }
    (area.abs() / 2.0, per)
}

/// rapidocr `box_score_fast`: mean of the probability map inside the polygon
/// (`cv2.fillPoly` on the integer-truncated corners, then `cv2.mean` with mask).
///
/// `cv2.fillPoly` (LINE_8) marks the pixels whose integer x lies strictly inside
/// each scanline span (`ceil(left)..=floor(right)`) **plus** the 8-connected
/// Bresenham outline of every edge; this reproduces that pixel set.
pub fn polygon_mean(map: &[f32], map_w: usize, map_h: usize, poly: &[[f64; 2]; 4]) -> f64 {
    // OpenCV receives the corners as int32 (truncation toward zero, like numpy astype).
    let ipoly: Vec<(i64, i64)> = poly.iter().map(|p| (p[0].trunc() as i64, p[1].trunc() as i64)).collect();
    let clampx = |v: f64| v.max(0.0).min(map_w as f64 - 1.0) as i64;
    let clampy = |v: f64| v.max(0.0).min(map_h as f64 - 1.0) as i64;
    let xmin = clampx(poly.iter().map(|p| p[0]).fold(f64::MAX, f64::min).floor());
    let xmax = clampx(poly.iter().map(|p| p[0]).fold(f64::MIN, f64::max).ceil());
    let ymin = clampy(poly.iter().map(|p| p[1]).fold(f64::MAX, f64::min).floor());
    let ymax = clampy(poly.iter().map(|p| p[1]).fold(f64::MIN, f64::max).ceil());
    let (rw, rh) = ((xmax - xmin + 1) as usize, (ymax - ymin + 1) as usize);
    let mut mask = vec![false; rw * rh];
    let mut set = |x: i64, y: i64| {
        if x >= xmin && x <= xmax && y >= ymin && y <= ymax {
            mask[(y - ymin) as usize * rw + (x - xmin) as usize] = true;
        }
    };

    // Interior: for each scanline, fill between the extreme edge crossings (convex polygon).
    for y in ymin..=ymax {
        let mut lo = f64::MAX;
        let mut hi = f64::MIN;
        for i in 0..4 {
            let (x0, y0) = ipoly[i];
            let (x1, y1) = ipoly[(i + 1) % 4];
            if y < y0.min(y1) || y > y0.max(y1) {
                continue;
            }
            if y0 == y1 {
                lo = lo.min(x0.min(x1) as f64);
                hi = hi.max(x0.max(x1) as f64);
            } else {
                let x = x0 as f64 + (y - y0) as f64 * (x1 - x0) as f64 / (y1 - y0) as f64;
                lo = lo.min(x);
                hi = hi.max(x);
            }
        }
        if lo <= hi {
            let (a, b) = (lo.ceil() as i64, hi.floor() as i64);
            for x in a..=b {
                set(x, y);
            }
        }
    }
    // Outline: 8-connected Bresenham lines along the edges.
    for i in 0..4 {
        let (x0, y0) = ipoly[i];
        let (x1, y1) = ipoly[(i + 1) % 4];
        bresenham(x0, y0, x1, y1, &mut set);
    }

    let mut sum = 0.0f64;
    let mut count = 0usize;
    for y in 0..rh {
        let row = &map[(ymin as usize + y) * map_w..(ymin as usize + y + 1) * map_w];
        for x in 0..rw {
            if mask[y * rw + x] {
                sum += row[xmin as usize + x] as f64;
                count += 1;
            }
        }
    }
    if count == 0 {
        0.0
    } else {
        sum / count as f64
    }
}

/// 8-connected line rasterisation (OpenCV `LINE_8`).
fn bresenham(x0: i64, y0: i64, x1: i64, y1: i64, set: &mut impl FnMut(i64, i64)) {
    let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
    let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
    let (mut x, mut y) = (x0, y0);
    let mut err = dx + dy;
    loop {
        set(x, y);
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

/// rapidocr `sorted_boxes`: top-to-bottom by the top-left corner's y, and
/// left-to-right within runs whose y differ by less than 10 px.
pub fn sort_reading_order<T>(items: &mut [T], quad_of: impl Fn(&T) -> Quad) {
    items.sort_by(|a, b| {
        let (qa, qb) = (quad_of(a), quad_of(b));
        (qa[0][1], qa[0][0]).partial_cmp(&(qb[0][1], qb[0][0])).unwrap_or(std::cmp::Ordering::Equal)
    });
    let n = items.len();
    if n < 2 {
        return;
    }
    for i in 0..n - 1 {
        let mut j = i as isize;
        while j >= 0 {
            let (a, b) = (quad_of(&items[j as usize]), quad_of(&items[j as usize + 1]));
            if (b[0][1] - a[0][1]).abs() < 10.0 && b[0][0] < a[0][0] {
                items.swap(j as usize, j as usize + 1);
                j -= 1;
            } else {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn min_area_rect_of_rotated_rectangle() {
        // A 100x20 rectangle rotated by 30 degrees, sampled densely along its edges.
        let (cx, cy, w, h, th) = (200.0f64, 150.0f64, 100.0f64, 20.0f64, 30f64.to_radians());
        let mut pts = Vec::new();
        for i in 0..=50 {
            for j in 0..=10 {
                let x = -w / 2.0 + w * i as f64 / 50.0;
                let y = -h / 2.0 + h * j as f64 / 10.0;
                pts.push((cx + x * th.cos() - y * th.sin(), cy + x * th.sin() + y * th.cos()));
            }
        }
        let r = min_area_rect(&pts);
        let (a, b) = (r.width.min(r.height), r.width.max(r.height));
        assert!((a - 20.0).abs() < 1e-6, "short side {a}");
        assert!((b - 100.0).abs() < 1e-6, "long side {b}");
        let (area, per) = area_and_perimeter(&r.corners);
        assert!((area - 2000.0).abs() < 1e-6);
        assert!((per - 240.0).abs() < 1e-6);

        // Unclip like rapidocr: rounded offset polygon, then its minimum-area rectangle
        // (integer arithmetic inside Clipper -> allow 1 px).
        let (ordered_in, _) = mini_box_order(&r);
        let grown = clipper_round_offset(&ordered_in, 5.0);
        assert!(grown.len() > 8, "arc points expected, got {}", grown.len());
        let e = min_area_rect(&grown);
        let (a, b) = (e.width.min(e.height), e.width.max(e.height));
        assert!((a - 30.0).abs() <= 1.5, "short side {a}");
        assert!((b - 110.0).abs() <= 1.5, "long side {b}");
        let (ordered, sside) = mini_box_order(&e);
        assert!((sside - 30.0).abs() <= 1.5);
        // top-left has the smallest x among the two left points and is above bottom-left
        assert!(ordered[0][1] < ordered[3][1]);
    }

    #[test]
    fn clipper_offset_of_axis_aligned_square() {
        let sq = [[10.0, 10.0], [30.0, 10.0], [30.0, 30.0], [10.0, 30.0]];
        let grown = clipper_round_offset(&sq, 4.0);
        let xs: Vec<f64> = grown.iter().map(|p| p.0).collect();
        let ys: Vec<f64> = grown.iter().map(|p| p.1).collect();
        assert_eq!(xs.iter().cloned().fold(f64::MAX, f64::min), 6.0);
        assert_eq!(xs.iter().cloned().fold(f64::MIN, f64::max), 34.0);
        assert_eq!(ys.iter().cloned().fold(f64::MAX, f64::min), 6.0);
        assert_eq!(ys.iter().cloned().fold(f64::MIN, f64::max), 34.0);
        // every vertex is an integer (Clipper works on integer coordinates)
        assert!(grown.iter().all(|p| p.0.fract() == 0.0 && p.1.fract() == 0.0));
    }

    #[test]
    fn polygon_mean_of_axis_aligned_box() {
        let (w, h) = (10, 10);
        let mut map = vec![0.0f32; w * h];
        for y in 2..6 {
            for x in 3..8 {
                map[y * w + x] = 1.0;
            }
        }
        let poly = [[3.0, 2.0], [7.0, 2.0], [7.0, 5.0], [3.0, 5.0]];
        assert!((polygon_mean(&map, w, h, &poly) - 1.0).abs() < 1e-6);
        let bigger = [[1.0, 0.0], [9.0, 0.0], [9.0, 9.0], [1.0, 9.0]];
        let m = polygon_mean(&map, w, h, &bigger);
        assert!(m > 0.2 && m < 0.3, "{m}");
    }

    #[test]
    fn reading_order_sort() {
        let q = |x: f32, y: f32| -> Quad { [[x, y], [x + 10.0, y], [x + 10.0, y + 5.0], [x, y + 5.0]] };
        let mut boxes = vec![q(50.0, 100.0), q(10.0, 104.0), q(30.0, 20.0)];
        sort_reading_order(&mut boxes, |b| *b);
        assert_eq!(boxes[0][0], [30.0, 20.0]);
        assert_eq!(boxes[1][0], [10.0, 104.0]);
        assert_eq!(boxes[2][0], [50.0, 100.0]);
    }
}
