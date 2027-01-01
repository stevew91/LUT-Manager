//! Converts photos with an embedded matrix/curve ICC profile (Display P3, Adobe
//! RGB and similar) to sRGB. Table-based profiles are rare in photos and are
//! reported as unsupported; the caller then treats the photo as sRGB.

use crate::grade::srgb_encode;
use crate::par;

const TABLE: usize = 4096;

pub struct ToSrgb {
    /// Encoded value -> linear light, per channel.
    curves: [Vec<f32>; 3],
    matrix: [[f32; 3]; 3],
}

impl ToSrgb {
    pub fn parse(p: &[u8]) -> Option<Self> {
        if p.get(16..20)? != b"RGB " || p.get(20..24)? != b"XYZ " {
            return None;
        }
        let xyz = |sig: &[u8; 4]| -> Option<[f32; 3]> {
            let t = tag(p, sig)?;
            (t.get(..4)? == b"XYZ ").then_some(())?;
            Some([s15(t, 8)?, s15(t, 12)?, s15(t, 16)?])
        };
        let cols = [xyz(b"rXYZ")?, xyz(b"gXYZ")?, xyz(b"bXYZ")?];
        // D50 XYZ -> linear sRGB (Bradford-adapted).
        const M: [[f32; 3]; 3] = [
            [3.134_136, -1.617_386, -0.490_662],
            [-0.978_795, 1.916_254, 0.033_442_9],
            [0.071_955_4, -0.228_977, 1.405_386],
        ];
        let matrix = std::array::from_fn(|r| {
            std::array::from_fn(|c| (0..3).map(|k| M[r][k] * cols[c][k]).sum())
        });
        let curves = [curve(tag(p, b"rTRC")?)?, curve(tag(p, b"gTRC")?)?, curve(tag(p, b"bTRC")?)?];
        Some(Self { curves, matrix })
    }

    pub fn convert(&self, v: [f32; 3]) -> [f32; 3] {
        let lin: [f32; 3] = std::array::from_fn(|c| {
            let p = v[c].clamp(0.0, 1.0) * (TABLE - 1) as f32;
            let i = (p as usize).min(TABLE - 2);
            let t = &self.curves[c];
            t[i] + (t[i + 1] - t[i]) * (p - i as f32)
        });
        std::array::from_fn(|r| {
            srgb_encode((0..3).map(|c| self.matrix[r][c] * lin[c]).sum::<f32>()).clamp(0.0, 1.0)
        })
    }

    /// True when the profile is sRGB in all but name, so conversion can be skipped.
    pub fn is_srgb(&self) -> bool {
        let probes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.5; 3], [0.8, 0.4, 0.2], [0.1, 0.2, 0.3]];
        probes.iter().all(|p| {
            let o = self.convert(*p);
            (0..3).all(|c| (o[c] - p[c]).abs() < 0.012)
        })
    }

    pub fn convert_rgb16(&self, px: &mut [u16]) {
        par::chunks_mut(px, 3, |_, block| {
            for p in block.chunks_exact_mut(3) {
                let o = self.convert([p[0], p[1], p[2]].map(|x| x as f32 / 65535.0));
                for c in 0..3 {
                    p[c] = (o[c] * 65535.0 + 0.5) as u16;
                }
            }
        });
    }
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(i..i.checked_add(4)?)?.try_into().ok()?))
}

fn s15(b: &[u8], i: usize) -> Option<f32> {
    Some(u32_at(b, i)? as i32 as f32 / 65536.0)
}

fn tag<'a>(p: &'a [u8], sig: &[u8; 4]) -> Option<&'a [u8]> {
    let count = u32_at(p, 128)?.min(200) as usize;
    (0..count).find_map(|i| {
        let e = 132 + i * 12;
        if p.get(e..e + 4)? != sig {
            return None;
        }
        let (off, len) = (u32_at(p, e + 4)? as usize, u32_at(p, e + 8)? as usize);
        p.get(off..off.checked_add(len)?)
    })
}

fn curve(t: &[u8]) -> Option<Vec<f32>> {
    let table = |f: &dyn Fn(f32) -> f32| -> Vec<f32> {
        (0..TABLE).map(|i| f(i as f32 / (TABLE - 1) as f32)).collect()
    };
    match t.get(..4)? {
        b"curv" => {
            let n = u32_at(t, 8)? as usize;
            let at = |i: usize| -> Option<u16> {
                Some(u16::from_be_bytes(t.get(12 + i * 2..14 + i * 2)?.try_into().ok()?))
            };
            match n {
                0 => Some(table(&|x| x)),
                1 => {
                    let g = at(0)? as f32 / 256.0;
                    Some(table(&|x| x.powf(g)))
                }
                _ => {
                    let n = n.min(65536);
                    let v: Vec<f32> = (0..n).map(|i| at(i).map(|x| x as f32 / 65535.0)).collect::<Option<_>>()?;
                    Some(table(&|x| {
                        let p = x * (n - 1) as f32;
                        let i = (p as usize).min(n - 2);
                        v[i] + (v[i + 1] - v[i]) * (p - i as f32)
                    }))
                }
            }
        }
        b"para" => {
            let kind = u16::from_be_bytes(t.get(8..10)?.try_into().ok()?);
            let k = |i: usize| s15(t, 12 + i * 4);
            let g = k(0)?;
            let pow = |x: f32| x.max(0.0).powf(g);
            match kind {
                0 => Some(table(&|x| pow(x))),
                1 | 2 => {
                    let (a, b, c) = (k(1)?, k(2)?, if kind == 2 { k(3)? } else { 0.0 });
                    Some(table(&|x| if a * x + b >= 0.0 { pow(a * x + b) + c } else { c }))
                }
                3 | 4 => {
                    let (a, b, c, d) = (k(1)?, k(2)?, k(3)?, k(4)?);
                    let (e, f) = if kind == 4 { (k(5)?, k(6)?) } else { (0.0, 0.0) };
                    Some(table(&|x| if x >= d { pow(a * x + b) + e } else { c * x + f }))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(v: f32) -> [u8; 4] {
        ((v * 65536.0).round() as i32).to_be_bytes()
    }

    /// Builds a minimal matrix profile with the sRGB parametric curve or a gamma.
    fn profile(cols: [[f32; 3]; 3], gamma: Option<f32>) -> Vec<u8> {
        let mut trc = Vec::new();
        match gamma {
            None => {
                trc.extend(b"para\0\0\0\0\0\x03\0\0");
                for v in [2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045] {
                    trc.extend(fixed(v));
                }
            }
            Some(g) => {
                trc.extend(b"curv\0\0\0\0\0\0\0\x01");
                trc.extend(((g * 256.0).round() as u16).to_be_bytes());
                trc.extend([0, 0]);
            }
        }
        let mut p = vec![0u8; 128];
        p[16..20].copy_from_slice(b"RGB ");
        p[20..24].copy_from_slice(b"XYZ ");
        p.extend(6u32.to_be_bytes());
        let mut body = Vec::new();
        let start = 132 + 6 * 12;
        for (sig, data) in [b"rXYZ", b"gXYZ", b"bXYZ"].iter().zip(cols).map(|(s, c)| {
            let mut d = b"XYZ \0\0\0\0".to_vec();
            c.iter().for_each(|v| d.extend(fixed(*v)));
            (*s, d)
        }).chain([b"rTRC", b"gTRC", b"bTRC"].iter().map(|s| (*s, trc.clone()))) {
            p.extend(sig);
            p.extend(((start + body.len()) as u32).to_be_bytes());
            p.extend((data.len() as u32).to_be_bytes());
            body.extend(data);
        }
        p.extend(body);
        p
    }

    const SRGB: [[f32; 3]; 3] = [[0.43607, 0.22249, 0.01392], [0.38515, 0.71687, 0.09708], [0.14307, 0.06061, 0.71410]];
    const P3: [[f32; 3]; 3] = [[0.51512, 0.24120, -0.00105], [0.29198, 0.69225, 0.04189], [0.15710, 0.06657, 0.78407]];
    const ADOBE: [[f32; 3]; 3] = [[0.60974, 0.31111, 0.01947], [0.20528, 0.62567, 0.06087], [0.14919, 0.06322, 0.74457]];

    #[test]
    fn srgb_profile_is_recognised() {
        assert!(ToSrgb::parse(&profile(SRGB, None)).unwrap().is_srgb());
    }

    #[test]
    fn display_p3_reference_colour() {
        let t = ToSrgb::parse(&profile(P3, None)).unwrap();
        assert!(!t.is_srgb());
        // sRGB red expressed in Display P3 is about (0.9175, 0.2003, 0.1386).
        let o = t.convert([0.9175, 0.2003, 0.1386]);
        assert!((o[0] - 1.0).abs() < 0.01 && o[1] < 0.03 && o[2] < 0.03, "{o:?}");
        let g = t.convert([0.5; 3]);
        assert!(g.iter().all(|v| (v - 0.5).abs() < 0.003), "{g:?}");
    }

    #[test]
    fn adobe_rgb_reference_colour() {
        let t = ToSrgb::parse(&profile(ADOBE, Some(2.19921875))).unwrap();
        // sRGB red expressed in Adobe RGB is about (0.8586, 0, 0).
        let o = t.convert([0.8586, 0.0, 0.0]);
        assert!((o[0] - 1.0).abs() < 0.01 && o[1] < 0.03 && o[2] < 0.03, "{o:?}");
    }

    #[test]
    fn damaged_profiles_never_panic() {
        let p = profile(P3, None);
        for n in 0..p.len() {
            let _ = ToSrgb::parse(&p[..n]);
        }
        let mut bad = p.clone();
        bad[136..140].fill(0xff);
        assert!(ToSrgb::parse(&bad).is_none());
    }
}
