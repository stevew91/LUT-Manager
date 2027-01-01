//! Monotone cubic curves (Fritsch-Carlson) and the periodic hue blend.

/// Control points of a curve, sorted by x. The first point stays at x = 0 and
/// the last at x = 1.
pub type Points = Vec<(f32, f32)>;

pub fn neutral_points() -> Points {
    vec![(0.0, 0.0), (1.0, 1.0)]
}

pub fn is_neutral(p: &[(f32, f32)]) -> bool {
    p.iter().all(|(x, y)| x == y)
}

/// Makes untrusted points usable: finite, in range, sorted, ends pinned.
pub fn sanitise(mut p: Points) -> Points {
    p.retain(|(x, y)| x.is_finite() && y.is_finite());
    for q in &mut p {
        *q = (q.0.clamp(0.0, 1.0), q.1.clamp(0.0, 1.0));
    }
    p.sort_by(|a, b| a.0.total_cmp(&b.0));
    p.dedup_by(|b, a| b.0 - a.0 < 1e-3);
    if p.len() < 2 {
        return neutral_points();
    }
    p[0].0 = 0.0;
    p.last_mut().unwrap().0 = 1.0;
    p
}

#[derive(Clone, Debug)]
pub struct Curve {
    pts: Points,
    tangents: Vec<f32>,
}

impl Curve {
    pub fn new(points: &[(f32, f32)]) -> Self {
        let pts = sanitise(points.to_vec());
        let n = pts.len();
        let slope: Vec<f32> = pts.windows(2).map(|w| (w[1].1 - w[0].1) / (w[1].0 - w[0].0)).collect();
        let mut m = vec![0.0; n];
        m[0] = slope[0];
        m[n - 1] = slope[n - 2];
        for i in 1..n - 1 {
            m[i] = if slope[i - 1] * slope[i] <= 0.0 { 0.0 } else { 0.5 * (slope[i - 1] + slope[i]) };
        }
        for i in 0..n - 1 {
            if slope[i] == 0.0 {
                m[i] = 0.0;
                m[i + 1] = 0.0;
                continue;
            }
            let (a, b) = (m[i] / slope[i], m[i + 1] / slope[i]);
            let r = a * a + b * b;
            if r > 9.0 {
                let t = 3.0 / r.sqrt();
                m[i] = t * a * slope[i];
                m[i + 1] = t * b * slope[i];
            }
        }
        Self { pts, tangents: m }
    }

    /// Outside 0-1 the curve continues in a straight line.
    pub fn eval(&self, x: f32) -> f32 {
        let last = self.pts.len() - 1;
        if x <= 0.0 {
            return self.pts[0].1 + self.tangents[0] * x;
        }
        if x >= 1.0 {
            return self.pts[last].1 + self.tangents[last] * (x - 1.0);
        }
        let i = self.pts.partition_point(|p| p.0 <= x).clamp(1, last) - 1;
        let ((x0, y0), (x1, y1)) = (self.pts[i], self.pts[i + 1]);
        let h = x1 - x0;
        let t = (x - x0) / h;
        let (t2, t3) = (t * t, t * t * t);
        (2.0 * t3 - 3.0 * t2 + 1.0) * y0
            + (t3 - 2.0 * t2 + t) * h * self.tangents[i]
            + (3.0 * t2 - 2.0 * t3) * y1
            + (t3 - t2) * h * self.tangents[i + 1]
    }
}

#[inline]
pub fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Blends six handles (R, Y, G, C, B, M) around the wheel. `hue` is in degrees.
#[inline]
pub fn hue_blend(hue: f32, bands: &[f32; 6]) -> f32 {
    let p = (hue / 60.0).rem_euclid(6.0);
    let i = (p as usize).min(5);
    let t = smoothstep(0.0, 1.0, p - i as f32);
    bands[i] * (1.0 - t) + bands[(i + 1) % 6] * t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_through_points_without_overshoot() {
        let pts = [(0.0, 0.05), (0.2, 0.1), (0.25, 0.7), (0.8, 0.72), (1.0, 0.95)];
        let c = Curve::new(&pts);
        for (x, y) in pts {
            assert!((c.eval(x) - y).abs() < 1e-5);
        }
        let mut prev = c.eval(-0.1);
        for i in 0..=1200 {
            let y = c.eval(-0.1 + i as f32 / 1000.0);
            assert!(y >= prev - 1e-6);
            prev = y;
        }
    }

    #[test]
    fn neutral_is_a_straight_line() {
        let c = Curve::new(&neutral_points());
        for i in -5..=15 {
            let x = i as f32 / 10.0;
            assert!((c.eval(x) - x).abs() < 1e-6);
        }
    }

    #[test]
    fn hostile_points_are_repaired() {
        let c = Curve::new(&[(f32::NAN, 0.0), (0.5, 9.0), (0.5, 0.2), (0.1, -4.0)]);
        assert!((0..=100).all(|i| (0.0..=1.0).contains(&c.eval(i as f32 / 100.0))));
        assert!(is_neutral(&sanitise(vec![])));
    }

    #[test]
    fn hue_blend_is_periodic_and_hits_handles() {
        let b = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6];
        for (i, v) in b.iter().enumerate() {
            assert!((hue_blend(i as f32 * 60.0, &b) - v).abs() < 1e-6);
        }
        assert!((hue_blend(360.0, &b) - 0.1).abs() < 1e-6);
        assert!((hue_blend(-60.0, &b) - 0.6).abs() < 1e-6);
    }
}
