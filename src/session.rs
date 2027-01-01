//! Saving and restoring the whole working state as one readable text file.
//!
//! The photo is stored as a path. The opened (or generated) LUT is stored in
//! full, so a session still works if the original `.cube` is moved.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::cube::{write_atomic, Lut};
use crate::curves::Points;
use crate::grade::Params;
use crate::interp::Interp;
use crate::swatch;

const HEADER: &str = "LUT-MANAGER-SESSION 1";
pub const EXTENSION: &str = "lutsession";

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub photo: Option<PathBuf>,
    pub lut: Option<(String, Lut)>,
    pub params: Params,
    pub swatches: [[u8; 3]; swatch::COUNT],
    pub size: usize,
    pub interp: Interp,
    pub split: f32,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            photo: None,
            lut: None,
            params: Params::default(),
            swatches: swatch::defaults(),
            size: 33,
            interp: Interp::default(),
            split: 0.5,
        }
    }
}

impl Session {
    pub fn save(&self, path: &Path) -> Result<(), String> {
        write_atomic(path, self.to_text().as_bytes())
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("Could not read the file: {e}"))?;
        Self::parse(&String::from_utf8_lossy(&bytes))
    }

    pub fn to_text(&self) -> String {
        let p = &self.params;
        let mut s = format!("{HEADER}\n");
        if let Some(photo) = &self.photo {
            let _ = writeln!(s, "photo = {}", photo.display());
        }
        for (key, value) in scalars(p) {
            let _ = writeln!(s, "{key} = {value}");
        }
        let list = |v: &[f32]| v.iter().map(f32::to_string).collect::<Vec<_>>().join(" ");
        let _ = writeln!(s, "lift = {}", list(&p.lift));
        let _ = writeln!(s, "gamma = {}", list(&p.gamma));
        let _ = writeln!(s, "gain = {}", list(&p.gain));
        let _ = writeln!(s, "hue_shift = {}", list(&p.hue_shift));
        let _ = writeln!(s, "hue_sat = {}", list(&p.hue_sat));
        for (name, c) in CURVE_KEYS.iter().zip(&p.curves) {
            let pts: Vec<String> = c.iter().map(|(x, y)| format!("{x}:{y}")).collect();
            let _ = writeln!(s, "{name} = {}", pts.join(" "));
        }
        let _ = writeln!(s, "swatches = {}", self.swatches.map(swatch::to_hex).join(" "));
        let _ = writeln!(s, "size = {}", self.size);
        let _ = writeln!(
            s,
            "interpolation = {}",
            if self.interp == Interp::Trilinear { "trilinear" } else { "tetrahedral" }
        );
        let _ = writeln!(s, "split = {}", self.split);
        if let Some((name, lut)) = &self.lut {
            let _ = writeln!(s, "lut_name = {}", name.replace(['\r', '\n'], " "));
            let _ = write!(s, "[lut]\n{}", lut.to_text());
        }
        s
    }

    /// Unknown keys are ignored and out-of-range values are pulled back into range.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        if text.lines().next().map(str::trim) != Some(HEADER) {
            return Err("This is not a LUT Manager session file.".into());
        }
        let mut out = Self::default();
        let mut lut_name = String::new();
        let mut offset = 0;
        for raw in text.split_inclusive('\n') {
            offset += raw.len();
            let line = raw.trim();
            if line == "[lut]" {
                let lut = Lut::parse(&text[offset..]).map_err(|e| format!("The LUT stored in the session is damaged. {e}"))?;
                out.lut = Some((lut_name, lut));
                break;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let (key, value) = (key.trim(), value.trim());
            let bad = || format!("The session file has an unreadable value for \"{key}\".");
            let p = &mut out.params;
            match key {
                "photo" if !value.is_empty() => out.photo = Some(PathBuf::from(value)),
                "lut_name" => lut_name = value.to_string(),
                "lift" => p.lift = numbers(value).ok_or_else(bad)?,
                "gamma" => p.gamma = numbers(value).ok_or_else(bad)?,
                "gain" => p.gain = numbers(value).ok_or_else(bad)?,
                "hue_shift" => p.hue_shift = numbers(value).ok_or_else(bad)?,
                "hue_sat" => p.hue_sat = numbers(value).ok_or_else(bad)?,
                "swatches" => {
                    let c: Vec<_> = value.split_whitespace().map(swatch::from_hex).collect::<Option<_>>().ok_or_else(bad)?;
                    out.swatches = c.try_into().map_err(|_| bad())?;
                }
                "size" => {
                    let n = value.parse().map_err(|_| bad())?;
                    out.size = if [17, 33, 65].contains(&n) { n } else { 33 };
                }
                "interpolation" => {
                    out.interp = if value == "trilinear" { Interp::Trilinear } else { Interp::Tetrahedral };
                }
                "split" => {
                    let v: f32 = value.parse().map_err(|_| bad())?;
                    out.split = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.5 };
                }
                _ => {
                    if let Some(i) = CURVE_KEYS.iter().position(|k| *k == key) {
                        p.curves[i] = points(value).ok_or_else(bad)?;
                    } else if let Some(target) = scalar_mut(p, key) {
                        *target = value.parse().map_err(|_| bad())?;
                    }
                }
            }
        }
        out.params = out.params.clamped();
        Ok(out)
    }
}

const CURVE_KEYS: [&str; 4] = ["curve_master", "curve_red", "curve_green", "curve_blue"];

fn scalars(p: &Params) -> [(&'static str, f32); 10] {
    [
        ("exposure", p.exposure),
        ("contrast", p.contrast),
        ("highlights", p.highlights),
        ("shadows", p.shadows),
        ("whites", p.whites),
        ("blacks", p.blacks),
        ("temperature", p.temperature),
        ("tint", p.tint),
        ("saturation", p.saturation),
        ("vibrance", p.vibrance),
    ]
}

fn scalar_mut<'a>(p: &'a mut Params, key: &str) -> Option<&'a mut f32> {
    Some(match key {
        "exposure" => &mut p.exposure,
        "contrast" => &mut p.contrast,
        "highlights" => &mut p.highlights,
        "shadows" => &mut p.shadows,
        "whites" => &mut p.whites,
        "blacks" => &mut p.blacks,
        "temperature" => &mut p.temperature,
        "tint" => &mut p.tint,
        "saturation" => &mut p.saturation,
        "vibrance" => &mut p.vibrance,
        _ => return None,
    })
}

fn numbers<const N: usize>(s: &str) -> Option<[f32; N]> {
    let v: Vec<f32> = s.split_whitespace().map(|t| t.parse().ok()).collect::<Option<_>>()?;
    v.try_into().ok()
}

fn points(s: &str) -> Option<Points> {
    s.split_whitespace()
        .map(|t| {
            let (x, y) = t.split_once(':')?;
            Some((x.parse().ok()?, y.parse().ok()?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Session {
        let mut p = Params { exposure: 0.35, contrast: -12.5, tint: 7.0, vibrance: 33.0, ..Params::default() };
        p.lift[2] = 0.041;
        p.gamma[0] = 1.23;
        p.gain[3] = 0.9;
        p.hue_shift[1] = -11.0;
        p.hue_sat[5] = 44.0;
        p.curves[0] = vec![(0.0, 0.02), (0.41, 0.5), (1.0, 0.98)];
        let mut swatches = swatch::defaults();
        swatches[3] = [12, 200, 77];
        let mut lut = Lut::from_fn(17, |v| v.map(|x| ((x * 1.07 - 0.035) * 1e6).round() / 1e6));
        lut.title = "Look".into();
        Session {
            photo: Some(PathBuf::from("D:\\Photos\\Test = 1\\shot.cr3")),
            lut: Some(("Look = v1.cube".into(), lut)),
            params: p,
            swatches,
            size: 65,
            interp: Interp::Trilinear,
            split: 0.25,
        }
    }

    #[test]
    fn round_trip() {
        let s = sample();
        let back = Session::parse(&s.to_text().replace('\n', "\r\n")).unwrap();
        assert_eq!((back.photo, back.params, back.swatches, back.size, back.interp, back.split),
                   (s.photo, s.params, s.swatches, s.size, s.interp, s.split));
        let ((n1, l1), (n2, l2)) = (back.lut.unwrap(), s.lut.unwrap());
        assert_eq!((n1, l1.title), (n2, l2.title));
        assert!(l1.data.iter().flatten().zip(l2.data.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-6));
        assert_eq!(Session::parse(&Session::default().to_text()).unwrap(), Session::default());
    }

    #[test]
    fn bad_input() {
        assert!(Session::parse("hello").is_err());
        assert!(Session::parse(&format!("{HEADER}\nexposure = lots\n")).unwrap_err().contains("exposure"));
        assert!(Session::parse(&format!("{HEADER}\n[lut]\nLUT_3D_SIZE 2\n0 0 0\n")).unwrap_err().contains("damaged"));
        let s = Session::parse(&format!("{HEADER}\nfuture_key = 1\nexposure = 99\nsize = 12\n")).unwrap();
        assert_eq!((s.params.exposure, s.size), (5.0, 33));
    }
}
