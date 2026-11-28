//! Slider path approximation (bezier / catmull / perfect circle / linear), matching osu!'s
//! `PathApproximator` and `SliderPath` length handling closely enough for replay analysis.

use super::vec2::Vec2;

const BEZIER_TOLERANCE: f32 = 0.25;
const CATMULL_DETAIL: usize = 50;
const CIRCULAR_ARC_TOLERANCE: f32 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurveType {
    Bezier,
    Catmull,
    Perfect,
    Linear,
}

impl CurveType {
    pub fn from_token(token: &str) -> Option<Self> {
        match token.chars().next()? {
            'B' => Some(CurveType::Bezier),
            'C' => Some(CurveType::Catmull),
            'P' => Some(CurveType::Perfect),
            'L' => Some(CurveType::Linear),
            _ => None,
        }
    }
}

/// A control point relative to the slider head. `kind` marks the start of a new segment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControlPoint {
    pub pos: Vec2,
    pub kind: Option<CurveType>,
}

/// A computed slider path: polyline + cumulative lengths, truncated/extended to the expected distance.
#[derive(Clone, Debug, Default)]
pub struct SliderPath {
    pub points: Vec<Vec2>,
    pub cumulative: Vec<f64>,
    pub distance: f64,
}

impl SliderPath {
    pub fn new(control_points: &[ControlPoint], expected_distance: Option<f64>) -> Self {
        let mut points = calculate_path(control_points);
        if points.is_empty() {
            points.push(Vec2::ZERO);
        }
        let mut cumulative = Vec::with_capacity(points.len());
        let mut total = 0.0f64;
        cumulative.push(0.0);
        for w in points.windows(2) {
            total += w[1].distance(w[0]) as f64;
            cumulative.push(total);
        }

        if let Some(expected) = expected_distance {
            if (total - expected).abs() > f64::EPSILON && expected >= 0.0 {
                let n = points.len();
                // In osu!stable, if the last two path points are equal, extension is not performed.
                if n >= 2 && points[n - 1] == points[n - 2] && expected > total {
                    return Self { points, cumulative, distance: total };
                }
                cumulative.pop();
                let mut end = points.len() - 1;
                if total > expected {
                    while let Some(&last) = cumulative.last() {
                        if last < expected {
                            break;
                        }
                        cumulative.pop();
                        points.pop();
                        end = end.saturating_sub(1);
                    }
                }
                if end == 0 || cumulative.is_empty() {
                    let first = points.first().copied().unwrap_or(Vec2::ZERO);
                    return Self { points: vec![first], cumulative: vec![0.0], distance: 0.0 };
                }
                let dir = (points[end] - points[end - 1]).normalized();
                points[end] = points[end - 1] + dir * (expected - cumulative[cumulative.len() - 1]) as f32;
                points.truncate(end + 1);
                cumulative.push(expected);
                total = expected;
            }
        }
        Self { points, cumulative, distance: total }
    }

    /// Position along the path for progress `t` in [0, 1] (relative to slider head).
    pub fn position_at(&self, t: f64) -> Vec2 {
        let d = t.clamp(0.0, 1.0) * self.distance;
        self.position_at_distance(d)
    }

    pub fn position_at_distance(&self, d: f64) -> Vec2 {
        if self.points.len() < 2 {
            return self.points.first().copied().unwrap_or(Vec2::ZERO);
        }
        let idx = match self.cumulative.binary_search_by(|c| c.partial_cmp(&d).unwrap_or(std::cmp::Ordering::Less)) {
            Ok(i) => i,
            Err(i) => i,
        };
        if idx == 0 {
            return self.points[0];
        }
        if idx >= self.points.len() {
            return *self.points.last().unwrap();
        }
        let (d0, d1) = (self.cumulative[idx - 1], self.cumulative[idx]);
        let (p0, p1) = (self.points[idx - 1], self.points[idx]);
        if (d1 - d0).abs() < 1e-9 {
            return p0;
        }
        p0.lerp(p1, ((d - d0) / (d1 - d0)) as f32)
    }

    /// Polyline restricted to progress range [from, to] (used for snaking display).
    pub fn sub_path(&self, from: f64, to: f64) -> Vec<Vec2> {
        let d0 = from.clamp(0.0, 1.0) * self.distance;
        let d1 = to.clamp(0.0, 1.0) * self.distance;
        let mut out = vec![self.position_at_distance(d0)];
        for (i, &c) in self.cumulative.iter().enumerate() {
            if c > d0 && c < d1 {
                out.push(self.points[i]);
            }
        }
        out.push(self.position_at_distance(d1));
        out
    }
}

fn calculate_path(cps: &[ControlPoint]) -> Vec<Vec2> {
    let n = cps.len();
    match n {
        0 => return Vec::new(),
        1 => return vec![cps[0].pos],
        _ => {}
    }
    let mut out: Vec<Vec2> = Vec::new();
    let mut start = 0;
    // Segments are delimited by points carrying a curve type; the delimiting point is shared.
    for i in 1..n {
        if i == n - 1 || cps[i].kind.is_some() {
            let segment: Vec<Vec2> = cps[start..=i].iter().map(|c| c.pos).collect();
            let kind = cps[start].kind.unwrap_or(CurveType::Bezier);
            for p in sub_path(kind, &segment) {
                if out.last() != Some(&p) {
                    out.push(p);
                }
            }
            start = i;
        }
    }
    out
}

fn sub_path(kind: CurveType, points: &[Vec2]) -> Vec<Vec2> {
    match kind {
        CurveType::Linear => points.to_vec(),
        CurveType::Perfect => {
            if points.len() == 3 {
                // Collinear points can't form an arc: osu! treats them as a straight line.
                return circular_arc(points).unwrap_or_else(|| points.to_vec());
            }
            bezier(points)
        }
        CurveType::Catmull => catmull(points),
        CurveType::Bezier => bezier(points),
    }
}

fn bezier_is_flat_enough(cp: &[Vec2]) -> bool {
    for i in 1..cp.len().saturating_sub(1) {
        let v = cp[i - 1] - cp[i] * 2.0 + cp[i + 1];
        if v.length_sq() > BEZIER_TOLERANCE * BEZIER_TOLERANCE * 4.0 {
            return false;
        }
    }
    true
}

fn bezier_subdivide(cp: &[Vec2], left: &mut [Vec2], right: &mut [Vec2]) {
    let count = cp.len();
    let mut mid = cp.to_vec();
    for i in 0..count {
        left[i] = mid[0];
        right[count - i - 1] = mid[count - i - 1];
        for j in 0..count - i - 1 {
            mid[j] = (mid[j] + mid[j + 1]) / 2.0;
        }
    }
}

fn bezier_approximate(cp: &[Vec2], out: &mut Vec<Vec2>) {
    let count = cp.len();
    let mut left = vec![Vec2::ZERO; count * 2 - 1];
    let mut right = vec![Vec2::ZERO; count];
    bezier_subdivide(cp, &mut left[..count], &mut right);
    for i in 0..count - 1 {
        left[count + i] = right[i + 1];
    }
    out.push(cp[0]);
    for i in 1..count - 1 {
        let index = 2 * i;
        let p = (left[index - 1] + left[index] * 2.0 + left[index + 1]) * 0.25;
        out.push(p);
    }
}

pub fn bezier(cp: &[Vec2]) -> Vec<Vec2> {
    let mut out = Vec::new();
    let count = cp.len();
    if count == 0 {
        return out;
    }
    if count == 1 {
        return cp.to_vec();
    }
    let mut stack: Vec<Vec<Vec2>> = vec![cp.to_vec()];
    let mut guard = 0usize;
    while let Some(parent) = stack.pop() {
        guard += 1;
        if bezier_is_flat_enough(&parent) || guard > 200_000 {
            bezier_approximate(&parent, &mut out);
            continue;
        }
        let mut left = vec![Vec2::ZERO; count];
        let mut right = vec![Vec2::ZERO; count];
        bezier_subdivide(&parent, &mut left, &mut right);
        stack.push(right);
        stack.push(left);
    }
    out.push(cp[count - 1]);
    out
}

fn catmull_point(v1: Vec2, v2: Vec2, v3: Vec2, v4: Vec2, t: f32) -> Vec2 {
    let t2 = t * t;
    let t3 = t * t2;
    let f = |a: f32, b: f32, c: f32, d: f32| {
        0.5 * (2.0 * b + (-a + c) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2 + (-a + 3.0 * b - 3.0 * c + d) * t3)
    };
    Vec2::new(f(v1.x, v2.x, v3.x, v4.x), f(v1.y, v2.y, v3.y, v4.y))
}

pub fn catmull(cp: &[Vec2]) -> Vec<Vec2> {
    let mut out = Vec::new();
    let n = cp.len();
    if n < 2 {
        return cp.to_vec();
    }
    for i in 0..n - 1 {
        let v1 = if i > 0 { cp[i - 1] } else { cp[i] };
        let v2 = cp[i];
        let v3 = if i < n - 1 { cp[i + 1] } else { v2 + v2 - v1 };
        let v4 = if i < n - 2 { cp[i + 2] } else { v3 + v3 - v2 };
        for c in 0..CATMULL_DETAIL {
            out.push(catmull_point(v1, v2, v3, v4, c as f32 / CATMULL_DETAIL as f32));
            out.push(catmull_point(v1, v2, v3, v4, (c + 1) as f32 / CATMULL_DETAIL as f32));
        }
    }
    out
}

pub struct ArcProperties {
    pub centre: Vec2,
    pub radius: f32,
    pub theta_start: f64,
    pub theta_range: f64,
    pub direction: f64,
}

pub fn arc_properties(cp: &[Vec2]) -> Option<ArcProperties> {
    let (a, b, c) = (cp[0], cp[1], cp[2]);
    if ((b.y - a.y) * (c.x - a.x) - (b.x - a.x) * (c.y - a.y)).abs() < 1e-3 {
        return None;
    }
    let d = 2.0 * (a.x * (b - c).y + b.x * (c - a).y + c.x * (a - b).y);
    let (a_sq, b_sq, c_sq) = (a.length_sq(), b.length_sq(), c.length_sq());
    let centre = Vec2::new(
        a_sq * (b - c).y + b_sq * (c - a).y + c_sq * (a - b).y,
        a_sq * (c - b).x + b_sq * (a - c).x + c_sq * (b - a).x,
    ) / d;
    let da = a - centre;
    let dc = c - centre;
    let radius = da.length();
    let theta_start = (da.y as f64).atan2(da.x as f64);
    let mut theta_end = (dc.y as f64).atan2(dc.x as f64);
    while theta_end < theta_start {
        theta_end += std::f64::consts::TAU;
    }
    let mut direction = 1.0;
    let mut theta_range = theta_end - theta_start;
    let ac = c - a;
    let ortho = Vec2::new(ac.y, -ac.x);
    if ortho.dot(b - a) < 0.0 {
        direction = -direction;
        theta_range = std::f64::consts::TAU - theta_range;
    }
    Some(ArcProperties { centre, radius, theta_start, theta_range, direction })
}

fn circular_arc(cp: &[Vec2]) -> Option<Vec<Vec2>> {
    let pr = arc_properties(cp)?;
    if !pr.radius.is_finite() || pr.radius > 1e6 {
        return None;
    }
    let amount = if 2.0 * pr.radius <= CIRCULAR_ARC_TOLERANCE {
        2
    } else {
        let step = 2.0 * (1.0 - (CIRCULAR_ARC_TOLERANCE / pr.radius) as f64).acos();
        ((pr.theta_range / step).ceil() as usize).clamp(2, 100_000)
    };
    let mut out = Vec::with_capacity(amount);
    for i in 0..amount {
        let fract = i as f64 / (amount - 1) as f64;
        let theta = pr.theta_start + pr.direction * fract * pr.theta_range;
        out.push(pr.centre + Vec2::new(theta.cos() as f32, theta.sin() as f32) * pr.radius);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cp(points: &[(f32, f32)], kind: CurveType) -> Vec<ControlPoint> {
        points
            .iter()
            .enumerate()
            .map(|(i, &(x, y))| ControlPoint { pos: Vec2::new(x, y), kind: if i == 0 { Some(kind) } else { None } })
            .collect()
    }

    #[test]
    fn linear_truncates_and_extends() {
        let path = SliderPath::new(&cp(&[(0.0, 0.0), (100.0, 0.0)], CurveType::Linear), Some(50.0));
        assert!((path.distance - 50.0).abs() < 1e-6);
        assert!((path.position_at(1.0).x - 50.0).abs() < 1e-3);
        let path = SliderPath::new(&cp(&[(0.0, 0.0), (100.0, 0.0)], CurveType::Linear), Some(150.0));
        assert!((path.position_at(1.0).x - 150.0).abs() < 1e-3);
        assert!((path.position_at(0.5).x - 75.0).abs() < 1e-3);
    }

    #[test]
    fn perfect_circle_half() {
        // Semicircle of radius 100 from (0,0) through (100,100) to (200,0).
        let path = SliderPath::new(&cp(&[(0.0, 0.0), (100.0, 100.0), (200.0, 0.0)], CurveType::Perfect), None);
        assert!((path.distance - std::f64::consts::PI * 100.0).abs() < 1.0, "{}", path.distance);
        let mid = path.position_at(0.5);
        assert!((mid.x - 100.0).abs() < 1.0 && (mid.y - 100.0).abs() < 1.0, "{mid:?}");
    }

    #[test]
    fn bezier_endpoints() {
        let path = SliderPath::new(&cp(&[(0.0, 0.0), (50.0, 100.0), (100.0, 0.0)], CurveType::Bezier), None);
        assert_eq!(path.points[0], Vec2::ZERO);
        assert_eq!(*path.points.last().unwrap(), Vec2::new(100.0, 0.0));
        let mid = path.position_at(0.5);
        assert!((mid.x - 50.0).abs() < 1.0 && (mid.y - 50.0).abs() < 1.5, "{mid:?}");
    }

    #[test]
    fn multi_segment_bezier() {
        // Red anchor (typed shared point) splits into two straight bezier segments.
        let mut pts = cp(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)], CurveType::Bezier);
        pts[1].kind = Some(CurveType::Bezier);
        let path = SliderPath::new(&pts, None);
        assert!((path.distance - 200.0).abs() < 1e-3, "{}", path.distance);
    }
}
