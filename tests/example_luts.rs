//! Checks every .cube file found in the project folder (skipped if there are none).

use lutcore::cube::Lut;
use lutcore::grade::Params;
use lutcore::{bake, interp::Interp};

#[test]
fn luts_in_project_folder_survive_open_and_export() {
    for entry in std::fs::read_dir(env!("CARGO_MANIFEST_DIR")).unwrap().flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("cube")) {
            continue;
        }
        let lut = Lut::load(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let out = bake::finished(Some(&lut), &Params::default(), lut.size, Interp::Tetrahedral);
        let back = Lut::parse(&out.to_text()).unwrap();
        for (a, b) in lut.data.iter().flatten().zip(back.data.iter().flatten()) {
            assert!((a - b).abs() < 1e-6, "{}: {a} became {b}", path.display());
        }
        println!("{}: size {}, range {:?}", path.display(), lut.size, lut.output_range());
    }
}
