//! Grading parameters and the maths of stages A-H (see SPEC.md, section 4.3).

use crate::curves::{self, hue_blend, smoothstep, Curve, Points};

pub const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];
const PIVOT: f32 = 0.435;

/// Slider values exactly as the user sees them.
#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    /// Stops.
    pub exposure: f32,
    // The following run from -100 to 100.
    pub temperature: f32,
    pub tint: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub whites: f32,
    pub blacks: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub vibrance: f32,
    /// Master, R, G, B.
    pub lift: [f32; 4],
    pub gamma: [f32; 4],
    pub gain: [f32; 4],
    /// Master, R, G, B.
    pub curves: [Points; 4],
    /// Hue vs Hue in degrees (-30 to 30): R, Y, G, C, B, M.
    pub hue_shift: [f32; 6],
    /// Hue vs Sat, -100 to 100.
    pub hue_sat: [f32; 6],
}

impl Default for Params {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            temperature: 0.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            whites: 0.0,
            blacks: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            vibrance: 0.0,
            lift: [0.0; 4],
            gamma: [1.0; 4],
            gain: [1.0; 4],
            curves: std::array::from_fn(|_| curves::neutral_points()),
            hue_shift: [0.0; 6],
            hue_sat: [0.0; 6],
        }
    }
}

impl Params {
    /// Forces every value into its slider range (used on session files).
    pub fn clamped(mut self) -> Self {
        fn fix(v: &mut f32, lo: f32, hi: f32, default: f32) {
            *v = if v.is_finite() { v.clamp(lo, hi) } else { default };
        }
        fix(&mut self.exposure, -5.0, 5.0, 0.0);
        for v in [
            &mut self.temperature,
            &mut self.tint,
            &mut self.highlights,
            &mut self.shadows,
            &mut self.whites,
            &mut self.blacks,
            &mut self.contrast,
            &mut self.saturation,
            &mut self.vibrance,
        ] {
            fix(v, -100.0, 100.0, 0.0);
        }
        self.lift.iter_mut().for_each(|v| fix(v, -0.25, 0.25, 0.0));
        self.gamma.iter_mut().for_each(|v| fix(v, 0.5, 2.0, 1.0));
        self.gain.iter_mut().for_each(|v| fix(v, 0.5, 2.0, 1.0));
        self.hue_shift.iter_mut().for_each(|v| fix(v, -30.0, 30.0, 0.0));
        self.hue_sat.iter_mut().for_each(|v| fix(v, -100.0, 100.0, 0.0));
        self.curves = self.curves.map(curves::sanitise);
        self
    }
}

/// Parameters converted to the constants the per-colour maths needs. A stage at
/// its default is `None` and is skipped, so neutral settings are bit-exact.
pub struct Grade {
    linear_gain: Option<[f32; 3]>,
    tone: Option<(f32, f32)>,
    levels: Option<(f32, f32)>,
    contrast: f32,
    lgg: Option<[[f32; 3]; 3]>,
    master_curve: Option<Curve>,
    rgb_curves: Option<[Curve; 3]>,
    sat: Option<(f32, f32)>,
    hue: Option<([f32; 6], [f32; 6])>,
}

impl Grade {
    pub fn new(p: &Params) -> Self {
        let pct = |v: f32| v / 100.0;
        let linear_gain = (p.exposure != 0.0 || p.temperature != 0.0 || p.tint != 0.0).then(|| {
            let (t, n) = (pct(p.temperature), pct(p.tint));
            let g = [(0.5 * t).exp2(), (-0.35 * n).exp2(), (-0.5 * t).exp2()];
            let k = p.exposure.exp2() / luma(g);
            g.map(|v| v * k)
        });
        let combine = |v: &[f32; 4], add: bool| -> [f32; 3] {
            std::array::from_fn(|c| if add { v[0] + v[c + 1] } else { v[0] * v[c + 1] })
        };
        let lgg_used = p.lift != [0.0; 4] || p.gamma != [1.0; 4] || p.gain != [1.0; 4];
        Self {
            linear_gain,
            tone: (p.highlights != 0.0 || p.shadows != 0.0).then(|| (pct(p.highlights), pct(p.shadows))),
            levels: (p.whites != 0.0 || p.blacks != 0.0)
                .then(|| (-0.1 * pct(p.blacks), 1.0 - 0.2 * pct(p.whites))),
            contrast: pct(p.contrast),
            lgg: lgg_used.then(|| [combine(&p.lift, true), combine(&p.gamma, false), combine(&p.gain, false)]),
            master_curve: (!curves::is_neutral(&p.curves[0])).then(|| Curve::new(&p.curves[0])),
            rgb_curves: (!p.curves[1..].iter().all(|c| curves::is_neutral(c)))
                .then(|| std::array::from_fn(|c| Curve::new(&p.curves[c + 1]))),
            sat: (p.saturation != 0.0 || p.vibrance != 0.0).then(|| (pct(p.saturation), pct(p.vibrance))),
            hue: (p.hue_shift != [0.0; 6] || p.hue_sat != [0.0; 6]).then(|| (p.hue_shift, p.hue_sat.map(pct))),
        }
    }

    /// Transforms one display-encoded colour. The result is not clamped.
    pub fn apply(&self, mut v: [f32; 3]) -> [f32; 3] {
        // A. Exposure and white balance, in linear light.
        if let Some(g) = self.linear_gain {
            for c in 0..3 {
                v[c] = srgb_encode(srgb_decode(v[c]) * g[c]);
            }
        }
        // B. Highlights and shadows.
        if let Some((h, s)) = self.tone {
            let y = luma(v);
            let k = (0.5 * h * smoothstep(0.4, 1.0, y) + 0.6 * s * (1.0 - smoothstep(0.0, 0.6, y))).exp2();
            v = v.map(|x| x * k);
        }
        // C. Whites and blacks.
        if let Some((lo, hi)) = self.levels {
            v = v.map(|x| (x - lo) / (hi - lo));
        }
        // D. Contrast.
        if self.contrast != 0.0 {
            v = v.map(|x| contrast(x, self.contrast));
        }
        // E. Lift, gamma, gain.
        if let Some([lift, gamma, gain]) = self.lgg {
            for c in 0..3 {
                v[c] = signed_pow(gain[c] * (v[c] + lift[c] * (1.0 - v[c])), 1.0 / gamma[c]);
            }
        }
        // F. Curves.
        if let Some(c) = &self.master_curve {
            v = v.map(|x| c.eval(x));
        }
        if let Some(cs) = &self.rgb_curves {
            for c in 0..3 {
                v[c] = cs[c].eval(v[c]);
            }
        }
        // G. Saturation and vibrance.
        if let Some((sat, vib)) = self.sat {
            let y = luma(v);
            let muted = 1.0 - (max3(v) - min3(v)).clamp(0.0, 1.0);
            let k = ((1.0 + sat) * (1.0 + vib * muted * muted)).max(0.0);
            v = v.map(|x| y + (x - y) * k);
        }
        // H. Hue vs hue / sat.
        if let Some((shift, sat)) = &self.hue {
            let chroma = max3(v) - min3(v);
            if chroma > 1e-6 {
                let y = luma(v);
                let hue = hue_degrees(v, chroma);
                let new_hue = hue + hue_blend(hue, shift);
                let new_chroma = chroma * (1.0 + hue_blend(hue, sat));
                let pure = pure_hue(new_hue).map(|x| x * new_chroma);
                let offset = y - luma(pure);
                v = pure.map(|x| x + offset);
            }
        }
        v
    }
}

#[inline]
pub fn luma(v: [f32; 3]) -> f32 {
    v[0] * LUMA[0] + v[1] * LUMA[1] + v[2] * LUMA[2]
}

fn max3(v: [f32; 3]) -> f32 {
    v[0].max(v[1]).max(v[2])
}

fn min3(v: [f32; 3]) -> f32 {
    v[0].min(v[1]).min(v[2])
}

fn signed_pow(v: f32, e: f32) -> f32 {
    v.abs().powf(e).copysign(v)
}

pub fn srgb_decode(v: f32) -> f32 {
    let a = v.abs();
    let l = if a <= 0.04045 { a / 12.92 } else { ((a + 0.055) / 1.055).powf(2.4) };
    l.copysign(v)
}

pub fn srgb_encode(v: f32) -> f32 {
    let a = v.abs();
    let e = if a <= 0.003_130_8 { a * 12.92 } else { 1.055 * a.powf(1.0 / 2.4) - 0.055 };
    e.copysign(v)
}

fn contrast(v: f32, c: f32) -> f32 {
    if c < 0.0 {
        return PIVOT + (v - PIVOT) * (1.0 + 0.5 * c);
    }
    let k = c.exp2();
    if v < PIVOT {
        PIVOT * signed_pow(v / PIVOT, k)
    } else {
        1.0 - (1.0 - PIVOT) * signed_pow((1.0 - v) / (1.0 - PIVOT), k)
    }
}

fn hue_degrees(v: [f32; 3], chroma: f32) -> f32 {
    let m = max3(v);
    let h = if m == v[0] {
        (v[1] - v[2]) / chroma
    } else if m == v[1] {
        (v[2] - v[0]) / chroma + 2.0
    } else {
        (v[0] - v[1]) / chroma + 4.0
    };
    (h * 60.0).rem_euclid(360.0)
}

/// Fully saturated RGB (0-1) for a hue in degrees.
pub fn pure_hue(degrees: f32) -> [f32; 3] {
    let h = (degrees / 60.0).rem_euclid(6.0);
    [
        ((h - 3.0).abs() - 1.0).clamp(0.0, 1.0),
        (2.0 - (h - 2.0).abs()).clamp(0.0, 1.0),
        (2.0 - (h - 4.0).abs()).clamp(0.0, 1.0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(f: impl FnOnce(&mut Params)) -> Grade {
        let mut p = Params::default();
        f(&mut p);
        Grade::new(&p)
    }

    fn close(a: [f32; 3], b: [f32; 3], tol: f32) -> bool {
        (0..3).all(|c| (a[c] - b[c]).abs() <= tol)
    }

    #[test]
    fn zero_adjustments_are_bit_exact() {
        let g = Grade::new(&Params::default());
        for i in 0..5000u32 {
            let v = [i as f32 * 0.000_37 - 0.4, (i * 7 % 5000) as f32 / 4999.0, (i * 31 % 997) as f32 / 996.0];
            assert_eq!(g.apply(v).map(f32::to_bits), v.map(f32::to_bits));
        }
    }

    #[test]
    fn one_stop_doubles_linear_light() {
        let g = with(|p| p.exposure = 1.0);
        let v = [0.2, 0.4, 0.6];
        let out = g.apply(v).map(srgb_decode);
        assert!(close(out, v.map(|x| srgb_decode(x) * 2.0), 1e-5));
    }

    #[test]
    fn sliders_move_the_right_way() {
        let mid = [0.5; 3];
        let t = with(|p| p.temperature = 50.0).apply(mid);
        assert!(t[0] > 0.5 && t[2] < 0.5);
        let t = with(|p| p.tint = 50.0).apply(mid);
        assert!(t[1] < 0.5 && t[0] > 0.5);
        assert!(with(|p| p.highlights = -50.0).apply([0.9; 3])[0] < 0.9);
        assert_eq!(with(|p| p.highlights = -50.0).apply([0.3; 3])[0], 0.3);
        assert!(with(|p| p.shadows = 50.0).apply([0.1; 3])[0] > 0.1);
        assert_eq!(with(|p| p.shadows = 50.0).apply([0.7; 3])[0], 0.7);
        assert!(with(|p| p.whites = 50.0).apply([0.9; 3])[0] > 0.9);
        assert!(with(|p| p.blacks = 50.0).apply([0.0; 3])[0] > 0.0);
        let g = with(|p| p.contrast = 50.0);
        assert!(g.apply([0.8; 3])[0] > 0.8 && g.apply([0.2; 3])[0] < 0.2);
        assert!((g.apply([PIVOT; 3])[0] - PIVOT).abs() < 1e-6);
        let c = with(|p| p.saturation = -100.0).apply([0.9, 0.2, 0.1]);
        assert!((c[0] - c[2]).abs() < 1e-6);
        assert!(with(|p| p.gamma[0] = 1.5).apply(mid)[0] > 0.5);
        assert!(with(|p| p.lift[1] = 0.1).apply([0.0; 3])[0] > with(|p| p.lift[1] = 0.1).apply([0.0; 3])[1]);
    }

    #[test]
    fn highlights_recover_pushed_whites() {
        let g = with(|p| {
            p.exposure = 1.0;
            p.highlights = -100.0;
        });
        assert!(g.apply([1.0; 3])[0] < 1.0);
    }

    #[test]
    fn hue_shift_rotates_only_its_band_and_leaves_grey() {
        let g = with(|p| p.hue_shift[0] = 30.0);
        let red = g.apply([1.0, 0.0, 0.0]);
        assert!(red[1] > red[2] + 0.2, "red should move towards yellow: {red:?}");
        assert!(close(g.apply([0.0, 1.0, 0.0]), [0.0, 1.0, 0.0], 1e-5));
        assert_eq!(g.apply([0.4; 3]), [0.4; 3]);
        let v = [0.7, 0.3, 0.2];
        assert!((luma(g.apply(v)) - luma(v)).abs() < 1e-5);
    }

    #[test]
    fn extremes_stay_finite_and_greys_stay_ordered() {
        let e = [-1.0f32, 0.0, 1.0];
        for n in 0..3usize.pow(6) {
            let d = |i: u32| e[n / 3usize.pow(i) % 3];
            let mut p = Params::default();
            p.exposure = d(0) * 5.0;
            p.highlights = d(1) * 100.0;
            p.shadows = d(2) * 100.0;
            p.whites = d(3) * 100.0;
            p.blacks = d(4) * 100.0;
            p.contrast = d(5) * 100.0;
            let g = Grade::new(&p);
            let mut prev = f32::NEG_INFINITY;
            for i in 0..=200 {
                let y = g.apply([i as f32 / 200.0; 3])[1];
                assert!(y.is_finite() && y >= prev - 1e-4 * prev.abs().max(1.0), "{p:?} at {i}: {prev} -> {y}");
                prev = y;
            }
            p.temperature = d(0) * 100.0;
            p.saturation = d(1) * 100.0;
            p.vibrance = d(2) * 100.0;
            p.lift = [d(3) * 0.25; 4];
            p.gamma = [1.0 + d(4) * 0.5; 4];
            p.hue_shift = [d(5) * 30.0; 6];
            p.hue_sat = [d(0) * 100.0; 6];
            let g = Grade::new(&p);
            for v in [[0.0; 3], [1.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 1.0], [0.02, 0.5, 0.98], [-0.04, 0.1, 1.05]] {
                assert!(g.apply(v).iter().all(|x| x.is_finite()));
            }
        }
    }

    #[test]
    fn clamped_repairs_bad_values() {
        let mut p = Params::default();
        p.exposure = f32::NAN;
        p.gamma[2] = 0.0;
        p.contrast = 1e9;
        let p = p.clamped();
        assert_eq!((p.exposure, p.gamma[2], p.contrast), (0.0, 0.5, 100.0));
    }
}
