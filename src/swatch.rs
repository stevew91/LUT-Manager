//! Spectrum swatches and hex colours.

use crate::cube::Lut;
use crate::grade::pure_hue;
use crate::interp::{sample, to_u8, Interp};

pub const COUNT: usize = 10;

/// Ten hues, 36 degrees apart, at full saturation and 50% lightness.
pub fn defaults() -> [[u8; 3]; COUNT] {
    std::array::from_fn(|i| pure_hue(i as f32 * 36.0).map(to_u8))
}

pub fn evaluate(lut: &Lut, method: Interp, c: [u8; 3]) -> [u8; 3] {
    sample(lut, method, c.map(|v| v as f32 / 255.0)).map(to_u8)
}

pub fn to_hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// Accepts `#RRGGBB`, `RRGGBB` and the short `#RGB` form.
pub fn from_hex(s: &str) -> Option<[u8; 3]> {
    let s = s.trim().trim_start_matches('#');
    if !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    match s.len() {
        6 => Some([(v >> 16) as u8, (v >> 8) as u8, v as u8]),
        3 => Some([(v >> 8 & 15) as u8 * 17, (v >> 4 & 15) as u8 * 17, (v & 15) as u8 * 17]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_spectrum() {
        let hex: Vec<String> = defaults().iter().map(|c| to_hex(*c)).collect();
        let want = "#FF0000 #FF9900 #CCFF00 #33FF00 #00FF66 #00FFFF #0066FF #3300FF #CC00FF #FF0099";
        assert_eq!(hex.join(" "), want);
    }

    #[test]
    fn identity_leaves_swatches_alone() {
        let lut = Lut::identity(33);
        for c in defaults() {
            assert_eq!(evaluate(&lut, Interp::Tetrahedral, c), c);
        }
    }

    #[test]
    fn hex_parsing() {
        assert_eq!(from_hex(" #c86432 "), Some([200, 100, 50]));
        assert_eq!(from_hex("f80"), Some([255, 136, 0]));
        for bad in ["", "#12", "#GGGGGG", "+12345", "#1234567"] {
            assert_eq!(from_hex(bad), None);
        }
    }
}
