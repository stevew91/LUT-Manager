//! `.cube` 3D LUT storage, parsing and writing.

use std::fmt::Write as _;
use std::path::Path;

/// Largest accepted `LUT_3D_SIZE` (129^3 is about 2.1 million rows).
pub const MAX_SIZE: usize = 129;

/// A 3D LUT. `data` is stored red-fastest: `r + n * (g + n * b)`.
#[derive(Clone, Debug, PartialEq)]
pub struct Lut {
    pub title: String,
    pub size: usize,
    pub domain_min: [f32; 3],
    pub domain_max: [f32; 3],
    pub data: Vec<[f32; 3]>,
}

impl Lut {
    /// A LUT that returns its input unchanged.
    pub fn identity(size: usize) -> Self {
        Self::from_fn(size, |v| v)
    }

    /// Builds a LUT over the standard 0-1 domain by evaluating `f` at every grid point.
    pub fn from_fn(size: usize, mut f: impl FnMut([f32; 3]) -> [f32; 3]) -> Self {
        assert!((2..=MAX_SIZE).contains(&size));
        let step = 1.0 / (size - 1) as f32;
        let mut data = Vec::with_capacity(size * size * size);
        for b in 0..size {
            for g in 0..size {
                for r in 0..size {
                    data.push(f([r as f32 * step, g as f32 * step, b as f32 * step]));
                }
            }
        }
        Self {
            title: String::new(),
            size,
            domain_min: [0.0; 3],
            domain_max: [1.0; 3],
            data,
        }
    }

    pub fn has_default_domain(&self) -> bool {
        self.domain_min == [0.0; 3] && self.domain_max == [1.0; 3]
    }

    /// Lowest and highest output value anywhere in the LUT.
    pub fn output_range(&self) -> (f32, f32) {
        let mut lo = f32::INFINITY;
        let mut hi = f32::NEG_INFINITY;
        for v in self.data.iter().flatten() {
            lo = lo.min(*v);
            hi = hi.max(*v);
        }
        (lo, hi)
    }

    /// Reads a `.cube` file. Titles in legacy encodings are tolerated.
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("Could not read the file: {e}"))?;
        Self::parse(&String::from_utf8_lossy(&bytes))
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut title = String::new();
        let mut size: Option<usize> = None;
        let mut domain_min = [0.0f32; 3];
        let mut domain_max = [1.0f32; 3];
        let mut data: Vec<[f32; 3]> = Vec::new();

        for (i, raw) in text.lines().enumerate() {
            let line_no = i + 1;
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut tokens = line.split_whitespace();
            let key = tokens.next().unwrap_or("");
            let numeric = key.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.'));

            if numeric {
                let n = size.ok_or_else(|| {
                    format!("Line {line_no}: colour values appear before LUT_3D_SIZE.")
                })?;
                if data.len() == n * n * n {
                    return Err(format!(
                        "Line {line_no}: too many rows. A size {n} LUT has exactly {}.",
                        n * n * n
                    ));
                }
                data.push(parse_numbers::<3>(line, line_no)?);
                continue;
            }

            let rest = line[key.len()..].trim();
            match key.to_ascii_uppercase().as_str() {
                "TITLE" => title = rest.trim_matches('"').to_string(),
                "LUT_3D_SIZE" => {
                    if size.is_some() {
                        return Err(format!("Line {line_no}: LUT_3D_SIZE appears twice."));
                    }
                    let n: usize = rest
                        .parse()
                        .map_err(|_| format!("Line {line_no}: LUT_3D_SIZE is not a whole number."))?;
                    if !(2..=MAX_SIZE).contains(&n) {
                        return Err(format!(
                            "Line {line_no}: LUT size {n} is not supported (2 to {MAX_SIZE})."
                        ));
                    }
                    data.reserve(n * n * n);
                    size = Some(n);
                }
                "DOMAIN_MIN" => domain_min = parse_numbers::<3>(rest, line_no)?,
                "DOMAIN_MAX" => domain_max = parse_numbers::<3>(rest, line_no)?,
                "LUT_3D_INPUT_RANGE" => {
                    let [lo, hi] = parse_numbers::<2>(rest, line_no)?;
                    domain_min = [lo; 3];
                    domain_max = [hi; 3];
                }
                "LUT_1D_SIZE" | "LUT_1D_INPUT_RANGE" => {
                    return Err(format!(
                        "Line {line_no}: this file holds a 1D or shaper LUT. Only 3D LUTs are supported."
                    ));
                }
                // Other vendor keywords carry no colour data.
                _ if key.starts_with(|c: char| c.is_ascii_alphabetic()) => {}
                _ => return Err(format!("Line {line_no}: not a valid .cube line.")),
            }
        }

        let size = size.ok_or("No LUT_3D_SIZE line found. This is not a 3D .cube LUT.")?;
        let expected = size * size * size;
        if data.len() != expected {
            return Err(format!(
                "The file is incomplete: {} rows found, {expected} expected.",
                data.len()
            ));
        }
        for c in 0..3 {
            if domain_min[c] >= domain_max[c] {
                return Err("The LUT's input range is invalid (minimum is not below maximum).".into());
            }
        }
        Ok(Self { title, size, domain_min, domain_max, data })
    }

    /// Serialises to `.cube` text with six decimals. Domain lines are written
    /// only when the domain is not the standard 0-1.
    pub fn to_text(&self) -> String {
        let mut s = String::with_capacity(self.data.len() * 27 + 128);
        let title: String = self
            .title
            .chars()
            .map(|c| if c == '"' || c.is_control() { ' ' } else { c })
            .take(200)
            .collect();
        let _ = writeln!(s, "TITLE \"{}\"", title.trim());
        let _ = writeln!(s, "LUT_3D_SIZE {}", self.size);
        if !self.has_default_domain() {
            let (a, b) = (self.domain_min, self.domain_max);
            let _ = writeln!(s, "DOMAIN_MIN {} {} {}", a[0], a[1], a[2]);
            let _ = writeln!(s, "DOMAIN_MAX {} {} {}", b[0], b[1], b[2]);
        }
        for v in &self.data {
            // Adding 0.0 turns -0.0 into 0.0.
            let _ = writeln!(s, "{:.6} {:.6} {:.6}", v[0] + 0.0, v[1] + 0.0, v[2] + 0.0);
        }
        s
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        write_atomic(path, self.to_text().as_bytes())
    }
}

fn parse_numbers<const N: usize>(text: &str, line_no: usize) -> Result<[f32; N], String> {
    let mut out = [0.0f32; N];
    let mut count = 0;
    for token in text.split_whitespace() {
        if count == N {
            return Err(format!("Line {line_no}: expected {N} numbers, found more."));
        }
        let v: f32 = token
            .parse()
            .map_err(|_| format!("Line {line_no}: \"{token}\" is not a number."))?;
        if !v.is_finite() {
            return Err(format!("Line {line_no}: \"{token}\" is not a usable number."));
        }
        out[count] = v;
        count += 1;
    }
    if count != N {
        return Err(format!("Line {line_no}: expected {N} numbers, found {count}."));
    }
    Ok(out)
}

/// Writes to a temporary file beside `path`, then renames it into place, so a
/// failed save never damages an existing file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    let result = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path));
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("Could not save the file: {e}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny(header: &str) -> String {
        let mut s = format!("{header}LUT_3D_SIZE 2\n");
        for i in 0..8 {
            s += &format!("{} {} {}\n", i & 1, i >> 1 & 1, i >> 2 & 1);
        }
        s
    }

    #[test]
    fn round_trip_all_sizes() {
        for n in [17, 33, 65] {
            let mut lut = Lut::from_fn(n, |[r, g, b]| [r * r - 0.035, 0.3 * r + 0.7 * g, 1.04 * b.sqrt()]);
            lut.title = "Round trip".into();
            let back = Lut::parse(&lut.to_text()).unwrap();
            assert_eq!((back.size, back.title.as_str()), (n, "Round trip"));
            for (a, b) in lut.data.iter().flatten().zip(back.data.iter().flatten()) {
                assert!((a - b).abs() <= 1e-6);
            }
        }
    }

    #[test]
    fn red_is_fastest() {
        let lut = Lut::parse(&tiny("")).unwrap();
        assert_eq!(lut.data[1], [1.0, 0.0, 0.0]);
        assert_eq!(lut.data[2], [0.0, 1.0, 0.0]);
        assert_eq!(lut.data[4], [0.0, 0.0, 1.0]);
        assert_eq!(lut, Lut::identity(2));
    }

    #[test]
    fn tolerates_real_world_formatting() {
        let text = format!("\u{feff}# note\nTITLE \"A b\"\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n\n{}", tiny(""))
            .replace('\n', "\r\n")
            .replace("1 0 0\r", "1\t0  0 \r");
        let lut = Lut::parse(&text).unwrap();
        assert_eq!(lut.title, "A b");
        assert_eq!(lut.data[1], [1.0, 0.0, 0.0]);
    }

    #[test]
    fn domains_survive() {
        let lut = Lut::parse(&tiny("LUT_3D_INPUT_RANGE -0.5 2\n")).unwrap();
        assert_eq!((lut.domain_min, lut.domain_max), ([-0.5; 3], [2.0; 3]));
        assert_eq!(Lut::parse(&lut.to_text()).unwrap().domain_max, [2.0; 3]);
    }

    #[test]
    fn rejects_bad_files() {
        let good = tiny("");
        let cases = [
            ("", "LUT_3D_SIZE"),
            ("LUT_1D_SIZE 4\n0 0 0\n", "1D"),
            (&good[..good.len() - 6], "incomplete"),
            (&format!("{good}0 0 0\n"), "too many"),
            (&good.replace("1 1 1", "1 1 x"), "not a number"),
            (&good.replace("1 1 1", "1 1 NaN"), "usable"),
            (&good.replace("1 1 1", "1 1"), "expected 3"),
            (&tiny("DOMAIN_MIN 1 1 1\n"), "input range"),
            ("LUT_3D_SIZE 999\n", "not supported"),
            ("0 0 0\n", "before"),
        ];
        for (text, needle) in cases {
            let err = Lut::parse(text).unwrap_err();
            assert!(err.contains(needle), "{err:?} should mention {needle:?}");
        }
    }

    #[test]
    fn save_replaces_and_leaves_no_temp_file() {
        let dir = std::env::temp_dir().join(format!("lutcore-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.cube");
        std::fs::write(&path, "old").unwrap();
        Lut::identity(17).save(&path).unwrap();
        assert_eq!(Lut::load(&path).unwrap().size, 17);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
