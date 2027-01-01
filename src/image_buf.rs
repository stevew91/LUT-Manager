//! The preview-sized photo and the resampling used to make it.

use crate::par;

/// An RGB image with display-encoded sRGB values.
#[derive(Clone, Debug)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub px: Vec<[f32; 3]>,
}

impl Image {
    /// Converts packed 16-bit RGB, averaging it down to `max_edge` if larger.
    pub fn from_rgb16(width: usize, height: usize, rgb: &[u16], max_edge: usize) -> Self {
        assert_eq!(rgb.len(), width * height * 3);
        let at = |x: usize, y: usize| {
            let i = (y * width + x) * 3;
            [rgb[i], rgb[i + 1], rgb[i + 2]].map(|v| v as f32 / 65535.0)
        };
        let long = width.max(height);
        let (w, h) = if long <= max_edge { (width, height) } else { scaled(width, height, max_edge) };
        area_average(width, height, w, h, at)
    }

    pub fn resized(&self, w: usize, h: usize) -> Self {
        area_average(self.width, self.height, w, h, |x, y| self.px[y * self.width + x])
    }
}

pub fn scaled(w: usize, h: usize, max_edge: usize) -> (usize, usize) {
    let k = max_edge as f64 / w.max(h) as f64;
    let f = |v: usize| ((v as f64 * k).round() as usize).max(1);
    (f(w), f(h))
}

/// Each output pixel is the exact average of the source area it covers.
fn area_average(
    sw: usize,
    sh: usize,
    w: usize,
    h: usize,
    at: impl Fn(usize, usize) -> [f32; 3] + Sync,
) -> Image {
    let mut px = vec![[0.0f32; 3]; w * h];
    if (sw, sh) == (w, h) {
        par::chunks_mut(&mut px, 1, |start, block| {
            for (i, p) in block.iter_mut().enumerate() {
                *p = at((start + i) % w, (start + i) / w);
            }
        });
        return Image { width: w, height: h, px };
    }
    let spans = |s: usize, d: usize| -> Vec<Vec<(usize, f32)>> {
        let k = s as f64 / d as f64;
        (0..d)
            .map(|i| {
                let (a, b) = (i as f64 * k, ((i + 1) as f64 * k).min(s as f64));
                let last = (b.ceil() as usize).min(s);
                (a as usize..last)
                    .map(|j| (j, (b.min((j + 1) as f64) - a.max(j as f64)) as f32))
                    .filter(|(_, c)| *c > 0.0)
                    .collect()
            })
            .collect()
    };
    let (xs, ys) = (spans(sw, w), spans(sh, h));
    par::chunks_mut(&mut px, w, |first_row, block| {
        for (r, row) in block.chunks_mut(w).enumerate() {
            for (p, xr) in row.iter_mut().zip(&xs) {
                let mut sum = [0.0f32; 3];
                let mut total = 0.0;
                for (y, wy) in &ys[first_row + r] {
                    for (x, wx) in xr {
                        let (v, k) = (at(*x, *y), wx * wy);
                        for c in 0..3 {
                            sum[c] += v[c] * k;
                        }
                        total += k;
                    }
                }
                *p = sum.map(|v| v / total);
            }
        }
    });
    Image { width: w, height: h, px }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_images_are_kept_and_large_ones_reduced() {
        let rgb: Vec<u16> = (0..100 * 60 * 3).map(|i| (i % 65536) as u16).collect();
        let a = Image::from_rgb16(100, 60, &rgb, 100);
        assert_eq!((a.width, a.height), (100, 60));
        assert_eq!(a.px[1][0], 3.0 / 65535.0);
        let b = Image::from_rgb16(100, 60, &rgb, 33);
        assert_eq!((b.width, b.height, b.px.len()), (33, 20, 660));
    }

    #[test]
    fn averaging_preserves_mean_brightness() {
        let (w, h) = (301, 199);
        let img = Image {
            width: w,
            height: h,
            px: (0..w * h).map(|i| [((i * 7919) % 1000) as f32 / 999.0; 3]).collect(),
        };
        let mean = |i: &Image| i.px.iter().map(|p| p[0] as f64).sum::<f64>() / i.px.len() as f64;
        for (nw, nh) in [(97, 64), (3, 2), (1, 1), (450, 300)] {
            assert!((mean(&img) - mean(&img.resized(nw, nh))).abs() < 2e-3);
        }
    }
}
