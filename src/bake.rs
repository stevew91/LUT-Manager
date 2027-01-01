//! Combines an opened LUT and the current adjustments into one new LUT.

use crate::cube::Lut;
use crate::grade::{Grade, Params};
use crate::interp::{sample, Interp};
use crate::par;

/// The LUT exactly as it is exported. The preview uses this too, so what is on
/// screen matches the file.
pub fn finished(source: Option<&Lut>, params: &Params, size: usize, method: Interp) -> Lut {
    let mut lut = bake(source, params, size, method);
    clip_for_export(&mut lut, source);
    lut
}

/// Evaluates opened LUT -> adjustments at every grid point. Values outside 0-1
/// are kept; see [`clip_for_export`].
pub fn bake(source: Option<&Lut>, params: &Params, size: usize, method: Interp) -> Lut {
    let grade = Grade::new(params);
    let mut out = Lut::identity(size);
    if let Some(src) = source {
        out.title = src.title.clone();
    }
    // With matching grids the source nodes are used directly, so an unedited
    // LUT is reproduced exactly.
    let same_grid = source.filter(|s| s.size == size && s.has_default_domain());
    par::chunks_mut(&mut out.data, 1, |start, block| {
        for (i, v) in block.iter_mut().enumerate() {
            let input = match (same_grid, source) {
                (Some(s), _) => s.data[start + i],
                (None, Some(s)) => sample(s, method, *v),
                (None, None) => *v,
            };
            *v = grade.apply(input);
        }
    });
    out
}

/// Limits output to 0-1. If the opened LUT itself goes further (many camera
/// LUTs keep "super-whites"), that wider range is preserved.
pub fn clip_for_export(lut: &mut Lut, source: Option<&Lut>) {
    let (lo, hi) = source.map_or((0.0, 1.0), |s| {
        let (a, b) = s.output_range();
        (a.min(0.0), b.max(1.0))
    });
    for v in lut.data.iter_mut().flatten() {
        *v = v.clamp(lo, hi);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera_like() -> Lut {
        Lut::from_fn(17, |v| v.map(|x| x * 1.075 - 0.035))
    }

    #[test]
    fn unedited_lut_is_reproduced_exactly() {
        let src = camera_like();
        let mut out = bake(Some(&src), &Params::default(), 17, Interp::Tetrahedral);
        clip_for_export(&mut out, Some(&src));
        assert_eq!(out.data, src.data);
    }

    #[test]
    fn no_lut_no_edits_is_identity() {
        let out = bake(None, &Params::default(), 33, Interp::Tetrahedral);
        assert_eq!(out, Lut::identity(33));
    }

    #[test]
    fn bake_equals_lut_then_edits() {
        let src = camera_like();
        let p = Params { contrast: 30.0, temperature: 20.0, saturation: 15.0, ..Params::default() };
        let g = Grade::new(&p);
        let out = bake(Some(&src), &p, 33, Interp::Trilinear);
        for (o, x) in out.data.iter().zip(&Lut::identity(33).data) {
            assert_eq!(*o, g.apply(sample(&src, Interp::Trilinear, *x)));
        }
    }

    #[test]
    fn export_range() {
        let p = Params { exposure: 2.0, ..Params::default() };
        let mut out = bake(None, &p, 17, Interp::Tetrahedral);
        assert!(out.output_range().1 > 1.0);
        clip_for_export(&mut out, None);
        assert_eq!(out.output_range(), (0.0, 1.0));
        let src = camera_like();
        let mut out = bake(Some(&src), &p, 17, Interp::Tetrahedral);
        clip_for_export(&mut out, Some(&src));
        assert_eq!(out.output_range().1, src.output_range().1);
    }
}
