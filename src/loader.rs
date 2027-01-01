//! Photo loading (JPG, PNG, camera RAW) and graded photo export.

use std::fs::File;
use std::io::BufWriter;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::metadata::Orientation;
use image::{DynamicImage, ExtendedColorType, ImageBuffer, ImageDecoder, ImageFormat, ImageReader, Rgb};
use rawler::decoders::RawDecodeParams;
use rawler::imgop::develop::RawDevelop;
use rawler::rawsource::RawSource;

use crate::cube::Lut;
use crate::icc::ToSrgb;
use crate::image_buf::Image;
use crate::interp::{apply_to_rgb16, Interp};

/// Longest edge of the preview copy, in pixels.
pub const PREVIEW_EDGE: usize = 2048;

pub const RAW_EXTENSIONS: &[&str] = &[
    "cr3", "cr2", "crw", "nef", "nrw", "arw", "srf", "sr2", "dng", "raf", "rw2", "rwl", "orf", "pef", "srw", "3fr",
    "fff", "iiq", "mos", "mef", "mrw", "erf", "kdc", "dcr", "dcs",
];

/// A photo reduced to preview size, plus where it came from.
pub struct Photo {
    pub path: PathBuf,
    pub full_size: (usize, usize),
    pub image: Image,
}

/// Full-resolution 16-bit sRGB pixels.
struct Full {
    width: usize,
    height: usize,
    rgb: Vec<u16>,
}

pub fn extension(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// Short file name for display.
pub fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn load_photo(path: &Path) -> Result<Photo, String> {
    let full = load_full(path)?;
    let image = Image::from_rgb16(full.width, full.height, &full.rgb, PREVIEW_EDGE);
    Ok(Photo { path: path.to_path_buf(), full_size: (full.width, full.height), image })
}

/// Re-reads the photo at full resolution, applies the LUT and saves it. JPG is
/// written as 8-bit at 95% quality, PNG as 16-bit.
pub fn export_photo(photo: &Path, lut: &Lut, method: Interp, out: &Path) -> Result<(), String> {
    let mut full = load_full(photo)?;
    apply_to_rgb16(lut, method, &mut full.rgb);
    let (w, h) = (full.width as u32, full.height as u32);

    let mut tmp = out.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let written = write_image(&tmp, extension(out) == "png", w, h, full.rgb)
        .and_then(|()| std::fs::rename(&tmp, out).map_err(|e| e.to_string()));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Could not save the photo: {e}")
    })
}

fn write_image(path: &Path, png: bool, w: u32, h: u32, rgb: Vec<u16>) -> Result<(), String> {
    let mut file = BufWriter::new(File::create(path).map_err(|e| e.to_string())?);
    if png {
        let buf: ImageBuffer<Rgb<u16>, Vec<u16>> =
            ImageBuffer::from_raw(w, h, rgb).ok_or("unexpected image size")?;
        DynamicImage::ImageRgb16(buf).write_to(&mut file, ImageFormat::Png).map_err(|e| e.to_string())?;
    } else {
        let bytes: Vec<u8> = rgb.iter().map(|v| ((*v as u32 * 255 + 32767) / 65535) as u8).collect();
        JpegEncoder::new_with_quality(&mut file, 95)
            .encode(&bytes, w, h, ExtendedColorType::Rgb8)
            .map_err(|e| e.to_string())?;
    }
    file.into_inner().map_err(|e| e.to_string())?.sync_all().map_err(|e| e.to_string())
}

/// Decoders can panic on damaged or unusual files, so they run inside
/// `catch_unwind` and any failure becomes a message.
fn load_full(path: &Path) -> Result<Full, String> {
    let raw = RAW_EXTENSIONS.contains(&extension(path).as_str());
    let result = catch_unwind(AssertUnwindSafe(|| if raw { load_raw(path) } else { load_standard(path) }));
    match result {
        Ok(Ok(full)) if full.width > 0 && full.height > 0 => Ok(full),
        Ok(Ok(_)) => Err(format!("{} contains no image.", file_name(path))),
        Ok(Err(e)) => Err(format!("Could not open {}. {e}", file_name(path))),
        Err(_) if raw => Err(format!(
            "Could not open {}. This camera or RAW mode is not supported. Converting the file to DNG or JPG usually helps.",
            file_name(path)
        )),
        Err(_) => Err(format!("Could not open {}. The file seems to be damaged.", file_name(path))),
    }
}

fn load_standard(path: &Path) -> Result<Full, String> {
    let mut reader =
        ImageReader::open(path).and_then(|r| r.with_guessed_format()).map_err(|e| e.to_string())?;
    reader.no_limits();
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let icc = decoder.icc_profile().ok().flatten();
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let img = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    let mut full = to_full(img, orientation);
    if let Some(convert) = icc.as_deref().and_then(ToSrgb::parse) {
        if !convert.is_srgb() {
            convert.convert_rgb16(&mut full.rgb);
        }
    }
    Ok(full)
}

fn load_raw(path: &Path) -> Result<Full, String> {
    let source = RawSource::new(path).map_err(|e| e.to_string())?;
    let decoder = rawler::get_decoder(&source).map_err(|e| e.to_string())?;
    let params = RawDecodeParams::default();
    let raw = decoder.raw_image(&source, &params, false).map_err(|e| e.to_string())?;
    let orientation = decoder
        .raw_metadata(&source, &params)
        .ok()
        .and_then(|m| m.exif.orientation)
        .and_then(|o| Orientation::from_exif(o as u8))
        .unwrap_or(Orientation::NoTransforms);
    // The default steps end with sRGB gamma, giving a neutral display image.
    let developed = RawDevelop::default().develop_intermediate(&raw).map_err(|e| e.to_string())?;
    let img = developed.to_dynamic_image().ok_or("The RAW data could not be converted.")?;
    Ok(to_full(img, orientation))
}

fn to_full(mut img: DynamicImage, orientation: Orientation) -> Full {
    img.apply_orientation(orientation);
    let rgb = img.into_rgb16();
    Full { width: rgb.width() as usize, height: rgb.height() as usize, rgb: rgb.into_raw() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lutcore-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A smooth gradient, so JPG compression stays close to the original.
    fn gradient(w: usize, h: usize) -> Vec<u16> {
        (0..w * h)
            .flat_map(|i| {
                let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
                [x, y, 0.5].map(|v| (v * 65535.0) as u16)
            })
            .collect()
    }

    #[test]
    fn png_and_jpg_load_and_export() {
        let dir = folder("photo");
        let (w, h) = (96, 64);
        let source = dir.join("source.png");
        write_image(&source, true, w as u32, h as u32, gradient(w, h)).unwrap();

        let photo = load_photo(&source).unwrap();
        assert_eq!(photo.full_size, (w, h));
        assert!((photo.image.px[48][0] - 0.5).abs() < 1e-3);

        for (name, tolerance) in [("out.png", 1e-3), ("out.jpg", 0.03)] {
            let out = dir.join(name);
            export_photo(&source, &Lut::identity(33), Interp::Tetrahedral, &out).unwrap();
            let back = load_photo(&out).unwrap();
            for (a, b) in photo.image.px.iter().zip(&back.image.px) {
                assert!((0..3).all(|c| (a[c] - b[c]).abs() < tolerance), "{name}: {a:?} vs {b:?}");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unreadable_files_become_messages() {
        let dir = folder("broken");
        for name in ["bad.jpg", "bad.png", "bad.cr3", "bad.dng"] {
            let p = dir.join(name);
            std::fs::write(&p, b"this is not a photo").unwrap();
            assert!(load_photo(&p).err().unwrap().contains(name));
        }
        assert!(load_photo(&dir.join("missing.jpg")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
