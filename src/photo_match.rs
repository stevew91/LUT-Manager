//! Works out the LUT that turns one version of a photo into another.
//!
//! Both photos must show the same frame. Each pixel pair says "this input colour
//! became that output colour". The pairs are fitted with a regularised
//! least-squares 33^3 lattice: where the photo has data the LUT follows it, and
//! elsewhere it continues smoothly from the nearest known colours.

use crate::cube::Lut;
use crate::image_buf::{scaled, Image};
use crate::interp::{sample, tetra_weights, Interp};

const N: usize = 33;
const NODES: usize = N * N * N;
const MAX_EDGE: usize = 1024;
/// Regularisation strengths: slope (stay near the overall trend) and curvature.
const SLOPE: f64 = 2e-4;
const CURVATURE: f64 = 1e-1;

pub struct MatchResult {
    pub lut: Lut,
    /// Average difference left after applying the LUT, in 8-bit levels.
    pub mean_error: f32,
    /// Share of the pixel detail that moves the same way in both photos (0-1).
    pub alignment: f32,
    /// Share of the colour cube the photo contained (0-1).
    pub coverage: f32,
    pub warnings: Vec<String>,
}

/// Builds a LUT that maps `from` to `to`.
pub fn create_lut(from: &Image, to: &Image) -> Result<MatchResult, String> {
    let (ra, rb) = (from.width as f64 / from.height as f64, to.width as f64 / to.height as f64);
    if (ra / rb - 1.0).abs() > 0.02 {
        return Err(format!(
            "The photos have different shapes ({} x {} and {} x {}). Use two versions of the same photo with the same crop and rotation.",
            from.width, from.height, to.width, to.height
        ));
    }
    let small = if from.width * from.height <= to.width * to.height { from } else { to };
    let (w, h) = if small.width.max(small.height) > MAX_EDGE {
        scaled(small.width, small.height, MAX_EDGE)
    } else {
        (small.width, small.height)
    };
    if w < 16 || h < 16 {
        return Err("The photos are too small to compare.".into());
    }
    let (a, b) = (from.resized(w, h), to.resized(w, h));

    let (weights, alignment) = pixel_weights(&a, &b);
    let mut lut = fit(&a.px, &b.px, &weights);

    // Re-fit with outliers (local edits, dust, grain, watermarks) played down.
    for _ in 0..2 {
        let residual: Vec<f32> =
            a.px.iter().zip(&b.px).map(|(x, y)| distance(sample(&lut, Interp::Tetrahedral, *x), *y)).collect();
        let mut sorted = residual.clone();
        let mid = sorted.len() / 2;
        let median = *sorted.select_nth_unstable_by(mid, f32::total_cmp).1;
        let scale = (3.0 * median).max(0.012);
        let robust: Vec<f32> =
            weights.iter().zip(&residual).map(|(w, r)| w / (1.0 + (r / scale).powi(4))).collect();
        lut = fit(&a.px, &b.px, &robust);
    }

    let mut total = 0.0f64;
    let mut seen = vec![false; (N - 1).pow(3)];
    for (x, y) in a.px.iter().zip(&b.px) {
        let o = sample(&lut, Interp::Tetrahedral, *x);
        total += (0..3).map(|c| (o[c].clamp(0.0, 1.0) - y[c]).abs() as f64).sum::<f64>() / 3.0;
        seen[cell(*x).0] = true;
    }
    let mean_error = (total / a.px.len() as f64 * 255.0) as f32;
    let coverage = seen.iter().filter(|s| **s).count() as f32 / seen.len() as f32;

    let mut warnings = Vec::new();
    if alignment < 0.75 {
        warnings.push(
            "The photos do not seem to line up. Check that they are the same frame with the same crop, otherwise the LUT will be unreliable.".into(),
        );
    } else if mean_error > 6.0 {
        warnings.push(
            "A single LUT cannot fully explain the difference. The graded photo probably has local edits, such as masks, a vignette or film grain.".into(),
        );
    }
    if coverage < 0.006 {
        warnings.push(
            "The photo has few different colours, so much of the LUT is estimated. A more colourful photo gives a more dependable result.".into(),
        );
    }
    Ok(MatchResult { lut, mean_error, alignment, coverage, warnings })
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Down-weights edges, where small shifts, sharpening and compression matter
/// most, and measures whether brightness steps point the same way in both.
fn pixel_weights(a: &Image, b: &Image) -> (Vec<f32>, f32) {
    let (w, h) = (a.width, a.height);
    let sum = |p: [f32; 3]| p[0] + p[1] + p[2];
    let mut weights = vec![1.0f32; w * h];
    let (mut agree, mut total) = (0.0f64, 0.0f64);
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut edge = 0.0f32;
            for j in [(x + 1 < w).then_some(i + 1), (y + 1 < h).then_some(i + w)].into_iter().flatten() {
                edge = edge.max(distance(a.px[i], a.px[j])).max(distance(b.px[i], b.px[j]));
                let (da, db) = (sum(a.px[j]) - sum(a.px[i]), sum(b.px[j]) - sum(b.px[i]));
                if da.abs() > 0.06 && db.abs() > 0.03 {
                    let m = da.abs().min(0.6) as f64;
                    total += m;
                    if da * db > 0.0 {
                        agree += m;
                    }
                }
            }
            weights[i] = 1.0 / (1.0 + (edge / 0.05).powi(2));
        }
    }
    (weights, if total > 0.0 { (agree / total) as f32 } else { 1.0 })
}

/// Grid cell index, node index of its low corner, and position inside it.
#[inline]
fn cell(v: [f32; 3]) -> (usize, usize, [f32; 3]) {
    let mut i = [0usize; 3];
    let mut f = [0.0f32; 3];
    for c in 0..3 {
        let p = v[c].max(0.0).min(1.0) * (N - 1) as f32;
        i[c] = (p as usize).min(N - 2);
        f[c] = p - i[c] as f32;
    }
    let m = N - 1;
    (i[0] + m * (i[1] + m * i[2]), i[0] + N * (i[1] + N * i[2]), f)
}

const STEP: [usize; 3] = [1, N, N * N];

fn fit(src: &[[f32; 3]], dst: &[[f32; 3]], weights: &[f32]) -> Lut {
    // Cells seen thousands of times must not drown out rare colours: each
    // cell's total weight levels off at 1.
    let mut cell_weight = vec![0.0f64; (N - 1).pow(3)];
    for (v, w) in src.iter().zip(weights) {
        cell_weight[cell(*v).0] += *w as f64;
    }
    let scale: Vec<f64> = cell_weight.iter().map(|w| 1.0 / (w + 2.0)).collect();

    let trend = affine_trend(src, dst, weights, &scale);
    let at = |v: [f32; 3], c: usize| -> f64 {
        trend[c][0] * v[0] as f64 + trend[c][1] * v[1] as f64 + trend[c][2] * v[2] as f64 + trend[c][3]
    };

    // Normal equations for the residual from the trend. Each row only touches
    // its 27 surrounding nodes.
    let mut matrix = vec![[0.0f64; 27]; NODES];
    let mut rhs = vec![[0.0f64; 3]; NODES];
    let slot = |axes: [i32; 3]| (13 + axes[0] + 3 * axes[1] + 9 * axes[2]) as usize;
    for ((v, t), w) in src.iter().zip(dst).zip(weights) {
        let (ci, base, f) = cell(*v);
        let w = *w as f64 * scale[ci];
        let (nodes, order) = tetra_weights(base, STEP, f);
        let mut corner = [[0i32; 3]; 4];
        for k in 1..4 {
            corner[k] = corner[k - 1];
            corner[k][order[k - 1]] = 1;
        }
        let r: [f64; 3] = std::array::from_fn(|c| t[c] as f64 - at(*v, c));
        for i in 0..4 {
            let (ni, wi) = (nodes[i].0, nodes[i].1 as f64 * w);
            for c in 0..3 {
                rhs[ni][c] += wi * r[c];
            }
            for j in 0..4 {
                let d = std::array::from_fn(|k| corner[j][k] - corner[i][k]);
                matrix[ni][slot(d)] += wi * nodes[j].1 as f64;
            }
        }
    }

    let residual: Vec<Vec<f64>> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..3)
            .map(|c| {
                let (matrix, rhs) = (&matrix, &rhs);
                s.spawn(move || solve(matrix, &rhs.iter().map(|r| r[c]).collect::<Vec<_>>()))
            })
            .collect();
        handles.into_iter().map(|h| h.join().expect("solver thread")).collect()
    });

    let mut lut = Lut::identity(N);
    for (i, v) in lut.data.iter_mut().enumerate() {
        let x = *v;
        *v = std::array::from_fn(|c| (at(x, c) + residual[c][i]).clamp(0.0, 1.0) as f32);
    }
    lut
}

/// Weighted affine fit, pulled gently towards "no change" so that photos with
/// very few colours still give a sane trend.
fn affine_trend(src: &[[f32; 3]], dst: &[[f32; 3]], weights: &[f32], scale: &[f64]) -> [[f64; 4]; 3] {
    let mut m = [[0.0f64; 4]; 4];
    let mut r = [[0.0f64; 4]; 3];
    let mut total = 0.0;
    for ((v, t), w) in src.iter().zip(dst).zip(weights) {
        let w = *w as f64 * scale[cell(*v).0];
        let x = [v[0] as f64, v[1] as f64, v[2] as f64, 1.0];
        total += w;
        for i in 0..4 {
            for j in 0..4 {
                m[i][j] += w * x[i] * x[j];
            }
            for c in 0..3 {
                r[c][i] += w * x[i] * t[c] as f64;
            }
        }
    }
    let ridge = 2e-3 * total + 1e-9;
    std::array::from_fn(|c| {
        let mut a = m;
        let mut b = r[c];
        for i in 0..4 {
            a[i][i] += ridge;
        }
        b[c] += ridge;
        solve4(a, b)
    })
}

fn solve4(mut a: [[f64; 4]; 4], mut b: [f64; 4]) -> [f64; 4] {
    for i in 0..4 {
        let p = (i..4).max_by(|x, y| a[*x][i].abs().total_cmp(&a[*y][i].abs())).unwrap();
        a.swap(i, p);
        b.swap(i, p);
        for j in i + 1..4 {
            let k = a[j][i] / a[i][i];
            for c in i..4 {
                a[j][c] -= k * a[i][c];
            }
            b[j] -= k * b[i];
        }
    }
    for i in (0..4).rev() {
        for c in i + 1..4 {
            b[i] -= a[i][c] * b[c];
        }
        b[i] /= a[i][i];
    }
    b
}

/// out = (data + slope + curvature terms) * x
fn multiply(matrix: &[[f64; 27]], x: &[f64], out: &mut [f64]) {
    for b in 0..N {
        for g in 0..N {
            for r in 0..N {
                let i = r + N * (g + N * b);
                let row = &matrix[i];
                // Empty rows are common: most colours never occur in a photo.
                let mut s = 0.0;
                if row[13] != 0.0 {
                    for (k, m) in row.iter().enumerate() {
                        if *m != 0.0 {
                            let j = i as isize
                                + (k % 3) as isize - 1
                                + N as isize * ((k / 3 % 3) as isize - 1)
                                + (N * N) as isize * ((k / 9) as isize - 1);
                            s += m * x[j as usize];
                        }
                    }
                }
                out[i] = s;
            }
        }
    }
    for (axis, step) in STEP.into_iter().enumerate() {
        for i in 0..NODES {
            let pos = i / STEP[axis] % N;
            if pos + 1 < N {
                let d = SLOPE * (x[i + step] - x[i]);
                out[i] -= d;
                out[i + step] += d;
            }
            if pos + 2 < N {
                let d = CURVATURE * (x[i] - 2.0 * x[i + step] + x[i + 2 * step]);
                out[i] += d;
                out[i + step] -= 2.0 * d;
                out[i + 2 * step] += d;
            }
        }
    }
}

/// Conjugate gradients with diagonal scaling.
fn solve(matrix: &[[f64; 27]], rhs: &[f64]) -> Vec<f64> {
    let norm = rhs.iter().map(|v| v * v).sum::<f64>().sqrt();
    let mut x = vec![0.0; NODES];
    if norm < 1e-12 {
        return x;
    }
    let inv: Vec<f64> = (0..NODES).map(|i| 1.0 / (matrix[i][13] + 6.0 * SLOPE + 18.0 * CURVATURE)).collect();
    let mut r = rhs.to_vec();
    let mut z: Vec<f64> = r.iter().zip(&inv).map(|(a, b)| a * b).collect();
    let mut p = z.clone();
    let mut q = vec![0.0; NODES];
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    let mut rz = dot(&r, &z);
    for _ in 0..600 {
        multiply(matrix, &p, &mut q);
        let alpha = rz / dot(&p, &q);
        for i in 0..NODES {
            x[i] += alpha * p[i];
            r[i] -= alpha * q[i];
        }
        if dot(&r, &r).sqrt() < 1e-5 * norm {
            break;
        }
        for i in 0..NODES {
            z[i] = r[i] * inv[i];
        }
        let next = dot(&r, &z);
        let beta = next / rz;
        rz = next;
        for i in 0..NODES {
            p[i] = z[i] + beta * p[i];
        }
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grade::{pure_hue, Grade, Params};

    /// Smooth, colourful 8-bit test picture with broad shapes and fine texture.
    fn picture() -> Image {
        let (w, h) = (240, 160);
        let px = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
                let hue = pure_hue(360.0 * x + 40.0 * (9.0 * y).sin());
                let sat = 0.5 + 0.5 * (7.0 * y + 3.0 * x).cos();
                let val = 0.08 + 0.85 * (0.5 + 0.5 * (11.0 * x - 5.0 * y).sin()) + 0.02 * ((i * 7919 % 13) as f32 / 13.0);
                hue.map(|c| quantise(val * (1.0 - sat + sat * c)))
            })
            .collect();
        Image { width: w, height: h, px }
    }

    fn quantise(v: f32) -> f32 {
        (v.clamp(0.0, 1.0) * 255.0).round() / 255.0
    }

    fn graded(src: &Image) -> Image {
        let g = Grade::new(&Params { contrast: 30.0, temperature: 25.0, saturation: -20.0, shadows: 20.0, ..Params::default() });
        Image { px: src.px.iter().map(|v| g.apply(*v).map(quantise)).collect(), ..src.clone() }
    }

    #[test]
    fn recovers_a_grade_in_both_directions() {
        let a = picture();
        let b = graded(&a);
        for (from, to) in [(&a, &b), (&b, &a)] {
            let r = create_lut(from, to).unwrap();
            assert!(r.mean_error < 1.2, "mean error {}", r.mean_error);
            assert!(r.warnings.is_empty(), "{:?}", r.warnings);
            assert!(r.alignment > 0.95 && r.coverage > 0.05);
        }
    }

    #[test]
    fn different_resolutions_still_match() {
        let a = picture();
        let b = graded(&a).resized(180, 120);
        assert!(create_lut(&a, &b).unwrap().mean_error < 2.5);
    }

    #[test]
    fn same_photo_gives_almost_no_change() {
        let a = picture();
        let r = create_lut(&a, &a).unwrap();
        for (o, i) in r.lut.data.iter().zip(&Lut::identity(N).data) {
            assert!(distance(*o, *i) < 0.02, "{i:?} -> {o:?}");
        }
    }

    #[test]
    fn a_local_edit_does_not_spoil_the_rest() {
        let a = picture();
        let clean = graded(&a);
        let mut b = clean.clone();
        for y in 0..40 {
            for x in 0..40 {
                b.px[y * b.width + x] = [1.0, 0.0, 1.0];
            }
        }
        let r = create_lut(&a, &b).unwrap();
        let err: f32 = a.px.iter().zip(&clean.px).map(|(x, y)| distance(sample(&r.lut, Interp::Tetrahedral, *x), *y)).sum::<f32>()
            / a.px.len() as f32;
        assert!(err * 255.0 < 6.0, "{}", err * 255.0);
    }

    #[test]
    fn unrelated_or_misshapen_photos_are_reported() {
        let a = picture();
        let mut b = graded(&a);
        b.px.reverse();
        assert!(create_lut(&a, &b).unwrap().warnings[0].contains("line up"));
        assert!(create_lut(&a, &a.resized(160, 160)).err().unwrap().contains("different shapes"));
    }

    #[test]
    fn a_plain_grey_photo_is_survivable() {
        let flat = |v: f32| Image { width: 64, height: 64, px: vec![[v; 3]; 64 * 64] };
        let r = create_lut(&flat(0.4), &flat(0.5)).unwrap();
        assert!(r.lut.data.iter().flatten().all(|v| v.is_finite()));
        assert!((sample(&r.lut, Interp::Tetrahedral, [0.4; 3])[0] - 0.5).abs() < 0.01);
        assert!(r.warnings.iter().any(|w| w.contains("few different colours")));
    }
}
