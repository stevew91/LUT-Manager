//! LUT lookup: trilinear and tetrahedral interpolation.

use crate::cube::Lut;
use crate::par;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Interp {
    #[default]
    Tetrahedral,
    Trilinear,
}

/// Looks up one colour. Input outside the LUT's domain is clamped to its edge.
#[inline]
pub fn sample(lut: &Lut, method: Interp, v: [f32; 3]) -> [f32; 3] {
    let n = lut.size;
    let top = (n - 1) as f32;
    let mut i = [0usize; 3];
    let mut f = [0.0f32; 3];
    for c in 0..3 {
        let t = (v[c] - lut.domain_min[c]) / (lut.domain_max[c] - lut.domain_min[c]);
        // `max` also turns NaN into 0, so a bad pixel cannot spread.
        let p = t.max(0.0).min(1.0) * top;
        i[c] = (p as usize).min(n - 2);
        f[c] = p - i[c] as f32;
    }
    let base = i[0] + n * (i[1] + n * i[2]);
    let step = [1, n, n * n];
    match method {
        Interp::Tetrahedral => tetra(&lut.data, base, step, f),
        Interp::Trilinear => tri(&lut.data, base, step, f),
    }
}

#[inline]
fn tetra(d: &[[f32; 3]], base: usize, s: [usize; 3], f: [f32; 3]) -> [f32; 3] {
    let (o, _) = tetra_weights(base, s, f);
    let mut out = [0.0; 3];
    for (idx, w) in o {
        let p = d[idx];
        out[0] += w * p[0];
        out[1] += w * p[1];
        out[2] += w * p[2];
    }
    out
}

/// The four grid points and weights of the tetrahedron holding the fraction `f`.
#[inline]
pub(crate) fn tetra_weights(base: usize, s: [usize; 3], f: [f32; 3]) -> ([(usize, f32); 4], [usize; 3]) {
    let order = if f[0] >= f[1] {
        if f[1] >= f[2] {
            [0, 1, 2]
        } else if f[0] >= f[2] {
            [0, 2, 1]
        } else {
            [2, 0, 1]
        }
    } else if f[0] >= f[2] {
        [1, 0, 2]
    } else if f[1] >= f[2] {
        [1, 2, 0]
    } else {
        [2, 1, 0]
    };
    let [a, b, c] = order;
    let p1 = base + s[a];
    let p2 = p1 + s[b];
    let p3 = p2 + s[c];
    ([(base, 1.0 - f[a]), (p1, f[a] - f[b]), (p2, f[b] - f[c]), (p3, f[c])], order)
}

#[inline]
fn tri(d: &[[f32; 3]], base: usize, s: [usize; 3], f: [f32; 3]) -> [f32; 3] {
    let mut out = [0.0; 3];
    for corner in 0..8usize {
        let mut idx = base;
        let mut w = 1.0;
        for c in 0..3 {
            if corner >> c & 1 == 1 {
                idx += s[c];
                w *= f[c];
            } else {
                w *= 1.0 - f[c];
            }
        }
        for c in 0..3 {
            out[c] += w * d[idx][c];
        }
    }
    out
}

#[inline]
pub fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Applies a LUT to a whole image and returns packed 8-bit RGB.
pub fn apply_to_rgb8(lut: &Lut, method: Interp, px: &[[f32; 3]]) -> Vec<u8> {
    let mut out = vec![0u8; px.len() * 3];
    par::chunks_mut(&mut out, 3, |start, chunk| {
        for (o, v) in chunk.chunks_exact_mut(3).zip(&px[start..]) {
            let c = sample(lut, method, *v);
            o[0] = to_u8(c[0]);
            o[1] = to_u8(c[1]);
            o[2] = to_u8(c[2]);
        }
    });
    out
}

/// Applies a LUT to packed 16-bit RGB in place (used for full-resolution export).
pub fn apply_to_rgb16(lut: &Lut, method: Interp, px: &mut [u16]) {
    par::chunks_mut(px, 3, |_, chunk| {
        for p in chunk.chunks_exact_mut(3) {
            let v = [p[0] as f32 / 65535.0, p[1] as f32 / 65535.0, p[2] as f32 / 65535.0];
            let c = sample(lut, method, v);
            for k in 0..3 {
                p[k] = (c[k].clamp(0.0, 1.0) * 65535.0 + 0.5) as u16;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: [Interp; 2] = [Interp::Tetrahedral, Interp::Trilinear];

    #[test]
    fn identity_keeps_every_8bit_value() {
        for n in [17, 33, 65] {
            let lut = Lut::identity(n);
            for m in BOTH {
                for i in 0..=255u8 {
                    let v = [i as f32 / 255.0, (255 - i) as f32 / 255.0, (i / 2) as f32 / 255.0];
                    let o = sample(&lut, m, v).map(to_u8);
                    assert_eq!(o, [i, 255 - i, i / 2]);
                }
            }
        }
    }

    #[test]
    fn linear_luts_are_exact() {
        let f = |[r, g, b]: [f32; 3]| [0.2 * r + 0.5 * g + 0.1, 0.9 * b, 0.3 * r - 0.1 * g + 0.4 * b];
        let lut = Lut::from_fn(17, f);
        let mut x = 0.137f32;
        for _ in 0..2000 {
            let mut v = [0.0; 3];
            for c in &mut v {
                x = (x * 97.31 + 0.217).fract();
                *c = x;
            }
            for m in BOTH {
                let (a, b) = (sample(&lut, m, v), f(v));
                assert!((0..3).all(|c| (a[c] - b[c]).abs() < 2e-6));
            }
        }
    }

    #[test]
    fn domain_and_out_of_range_input() {
        let mut lut = Lut::identity(17);
        lut.domain_max = [2.0; 3];
        for m in BOTH {
            assert!((sample(&lut, m, [1.0; 3])[0] - 0.5).abs() < 1e-6);
            assert_eq!(sample(&lut, m, [-3.0, 9.0, f32::NAN]), [0.0, 1.0, 0.0]);
        }
    }

    #[test]
    fn tetrahedral_keeps_neutral_axis_on_grid_diagonal() {
        // Off-diagonal nodes are poisoned: greys must never touch them.
        let lut = Lut::from_fn(9, |[r, g, b]| if r == g && g == b { [r; 3] } else { [99.0; 3] });
        for i in 0..=100 {
            let v = i as f32 / 100.0;
            assert!((sample(&lut, Interp::Tetrahedral, [v; 3])[1] - v).abs() < 1e-5);
        }
    }

    #[test]
    fn sixteen_bit_identity() {
        let mut px: Vec<u16> = (0..65535u32).step_by(7).flat_map(|v| [v as u16; 3]).collect();
        let before = px.clone();
        apply_to_rgb16(&Lut::identity(33), Interp::Tetrahedral, &mut px);
        assert!(px.iter().zip(&before).all(|(a, b)| a.abs_diff(*b) <= 1));
    }
}
