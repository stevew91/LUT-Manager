# LUT Manager: Specification

Status: approved 28 Dec 2026, updated to match the code as built (Phases 2 and 3).

Offline, portable, 64-bit Windows 10+ app in Rust. It opens a photo, grades it, previews existing `.cube` LUTs, creates a LUT by comparing two versions of a photo, and exports a 3D `.cube` for DaVinci Resolve.

## 1. Decisions

| Topic | Decision |
|---|---|
| RAW crate | `rawler` (LGPL-2.1, see section 3.3) |
| Optional tools | RGB Curves and Hue vs Hue / Hue vs Sat are both included |
| Interpolation | Tetrahedral by default, with a Trilinear switch |
| Graded photo export | Included: JPG or 16-bit PNG at full resolution |
| LUT from two photos | Included, in either direction (section 5) |
| Sessions | Saved and opened on request only. Nothing is written to the registry or AppData |

## 2. Crates

| Purpose | Crate | Version | Notes |
|---|---|---|---|
| GUI | `eframe` / `egui` | `=0.38.1` | Default features off. Enable `wgpu`, `default_fonts`, `accesskit`, `clipboard`. `links` stays off (no browser launching) |
| JPG / PNG / ICO | `image` | `=0.25.10` | Default features off; only `jpeg`, `png`, `ico` |
| RAW | `rawler` | `=0.8.0` | Pinned exactly because its API does not follow SemVer. `rawdb` feature stays off: it pulls in an HTTP client |
| File dialogs | `rfd` | `=0.17.2` | Native Windows dialogs |
| EXE icon (build only) | `winresource` | 0.1 | Embeds `LUT_Manager_2.ico`; uses `rc.exe` from the Windows SDK |

Everything else uses only the standard library: `.cube` handling, interpolation, grading, photo matching, ICC profile conversion, sessions and multithreading. (The first draft listed `moxcms` and `rayon`; neither is needed directly.)

**Toolchain:** Rust 1.95 or newer (1.101.0 is installed).

**Portable build:** `.cargo/config.toml` sets `+crt-static` for `x86_64-pc-windows-msvc`, so the EXE does not need the Visual C++ Redistributable. Release builds hide the console window. `Cargo.lock` is created by the first build; keep it, so later builds use the same versions.

## 3. Image loading

### 3.1 JPG and PNG
- 8-bit and 16-bit input, converted to `f32` RGB. Alpha is ignored.
- EXIF rotation is applied. An embedded matrix profile (e.g. Display P3 from iPhones, Adobe RGB) is converted to sRGB. Untagged files, and the rare table-based profiles, are treated as sRGB.

### 3.2 RAW
| Maker | Extensions |
|---|---|
| Canon | `.cr3` `.cr2` `.crw` |
| Nikon | `.nef` `.nrw` |
| Sony | `.arw` `.srf` `.sr2` |
| Adobe / phones / drones | `.dng` |
| Fujifilm | `.raf` |
| Panasonic / Leica | `.rw2` `.rwl` |
| Olympus | `.orf` |
| Pentax | `.pef` |
| Samsung | `.srw` |
| Others | `.3fr` `.fff` `.iiq` `.mos` `.mef` `.mrw` `.erf` `.kdc` `.dcr` `.dcs` |

An extension alone does not guarantee support: it depends on the camera model and compression mode. The project's list includes, for example, Canon R5 / R6 II / R7 / R8, Nikon Z6 III / Z8 / Z9 / D850, Sony A7 III / A7 IV / A7 V / FX3 / FX30 and Fuji X-T4 / X-T5.

Known limits:
- **Nikon High Efficiency (HE / HE\*)** is not mentioned in that list. Treat it as unsupported until tested with a real file.
- `rawler` applies white balance, camera colour and sRGB gamma, but **no camera look or tone curve**. A RAW will look flatter than the camera's own JPG. That neutral version is the "Before" image.
- Workaround for any unsupported file: convert it to DNG or JPG.

### 3.3 Robustness and licence
- Decoding runs on a worker thread. `rawler` can panic on unusual sensor layouts, so the call is wrapped in `catch_unwind` and shows an error message instead of crashing. The release profile must therefore keep `panic = "unwind"`.
- LGPL-2.1 has no practical effect on personal use. If you distribute the EXE, recipients must be able to rebuild it with a modified `rawler`; sharing the project source is the simple way to do that. (General information, not legal advice.)

### 3.4 Working copy
The photo is downscaled once to at most 2048 px on the long edge. All preview and zoom uses this copy. The LUT itself never depends on photo resolution. Photo export re-reads the original file at full size.

## 4. Colour pipeline

### 4.1 Colour space
LUT input and output are **display-encoded sRGB / Rec.709 values, full range, 0-1**. Exported LUTs belong on Rec.709 footage, or after a Color Space Transform to Rec.709. They are not log-to-Rec.709 conversion LUTs.

An opened LUT designed for log footage will look wrong on a normal photo. That is expected: the file does not record its intended input, so the app cannot detect it.

### 4.2 Overall order
```
input -> opened LUT (if any) -> A..H below -> clamp -> output
```
- Values may go outside 0-1 between stages and are clamped only at the end, so Highlights can recover what Exposure pushed past white.
- The final clamp is 0-1. If the opened LUT itself goes further, its wider range is kept: the two Canon C-Log3 example LUTs run from -0.035 to 1.040, and re-exporting them must not lose that.
- **Any stage at its default is skipped entirely**, so zero adjustments return the input bit-for-bit.
- Every operation maps one colour to one colour, the only thing a LUT can store. Highlights and Shadows are therefore global, not area-aware as in Lightroom.

### 4.3 Stages
Sliders marked ±100 are divided by 100. `Y = 0.2126R + 0.7152G + 0.0722B`, measured on encoded values. `ss(a,b,x)` is smoothstep. For negative inputs, powers and sRGB conversions use `sign(v) * f(|v|)`.

**A. Exposure (EV ±5), Temperature T, Tint N (±100), in linear light**
```
g   = ( 2^(0.5T), 2^(-0.35N), 2^(-0.5T) )       +T warmer, +N magenta
g   = g / (0.2126 g.r + 0.7152 g.g + 0.0722 g.b)   keeps grey brightness constant
v   = srgb_encode( srgb_decode(v) * g * 2^EV )
```
**B. Highlights H, Shadows S (±100)**: one gain for all three channels, so hue is kept
```
v = v * 2^( 0.5 H ss(0.4, 1.0, Y) + 0.6 S (1 - ss(0.0, 0.6, Y)) )
```
**C. Whites W, Blacks B (±100)**: moves the end points
```
lo = -0.1 B ;  hi = 1 - 0.2 W ;  v = (v - lo) / (hi - lo)
```
**D. Contrast C (±100)**, pivot p = 0.435
```
C > 0:  k = 2^C ;  v < p : p (v/p)^k
                   v >= p: 1 - (1-p) ((1-v)/(1-p))^k
C < 0:  v = p + (v - p)(1 + 0.5 C)
```
**E. Lift L (±0.25), Gamma G (0.5-2), Gain A (0.5-2)**: master and per channel
```
v = A (v + L (1 - v)) ;  v = v^(1/G)
```
Master and channel values combine by adding (Lift) or multiplying (Gamma, Gain).

**F. RGB curves**: master, then R, G, B. Monotone cubic (Fritsch-Carlson) through the user's points, so curves never overshoot. The end points move vertically only; outside 0-1 the curve continues in a straight line.

**G. Saturation, Vibrance (±100)**, with `c = clamp(max - min, 0, 1)`
```
v = Y + (v - Y) (1 + Sat) (1 + Vib (1 - c)^2)      vibrance favours muted colours
```
**H. Hue vs Hue (±30°), Hue vs Sat (±100)**: six handles (R, Y, G, C, B, M) at 60° spacing, blended smoothly around the wheel. Work in hue / chroma / Y, change hue and chroma, then rebuild at the original Y. Greys are unaffected.

### 4.4 `.cube` reader
- Accepts `TITLE`, `LUT_3D_SIZE` (any 2-129, not only 17/33/65), `DOMAIN_MIN`, `DOMAIN_MAX`, Resolve's `LUT_3D_INPUT_RANGE`, `#` comments, blank lines, tabs, CRLF and a UTF-8 BOM.
- Row order is **red fastest**: `index = r + N (g + N b)`.
- Rejects, with a line number where relevant: 1D or shaper LUTs, wrong row count, non-numeric / NaN / infinite values, and a domain where min >= max.

### 4.5 `.cube` writer
- Sizes 17, **33 (default)**, 65. Six decimals, always `.` as the decimal separator.
- Writes `TITLE`, `LUT_3D_SIZE` and data. Exports always use the standard 0-1 domain, so `DOMAIN_*` lines are omitted: 0-1 is already the default, and there are reports of Resolve not honouring them. The library writes them only for a non-standard domain.
- Saves to a temporary file and then renames it, so a failed save cannot damage an existing LUT. Photo and session saving work the same way.

### 4.6 Baking
For each of the N³ grid points: look up the opened LUT, apply stages A-H, clamp, write. Re-exporting an opened standard-domain LUT at the same size with no edits reproduces its values. Exporting at a different size resamples it. Afterwards the opened LUT is no longer needed: the export contains the combined result.

### 4.7 Preview matches export
The preview does not run the formulas per pixel. It bakes a LUT at the chosen export size and applies that to the photo and swatches, so what you see includes the LUT's own rounding. It is also faster: 33³ is only 35,937 evaluations per slider move.

### 4.8 Measured accuracy
I prototyped stages A-E, G and H in Python and compared baked LUTs with the exact maths on 200,000 random colours (tetrahedral; units are 8-bit levels out of 255):

| Grade | 17³ mean / 99% | 33³ mean / 99% | 65³ mean / 99% |
|---|---|---|---|
| Typical | 0.40 / 2.9 | **0.11 / 1.3** | 0.03 / 0.5 |
| Very strong | 0.90 / 6.8 | **0.25 / 2.7** | 0.07 / 1.0 |

- Tetrahedral had a lower mean error than trilinear in both grades, at every size.
- Zero adjustments gave exactly zero change. Greys never reversed order in any tested tone-slider extreme.
- **Weak spot:** Gamma near 2.0 bends sharply at black. Near-black errors reached 11 levels at 33³ and 8 at 65³. This limit applies to any evenly spaced 3D LUT; use 65³ for extreme shadow lifts.

## 5. LUT from two photos (Match Photos)

Input: an ungraded and a graded version of the **same photo**, with the same crop and rotation. Resolution may differ. The direction can be reversed to create a LUT that removes the grade.

1. Shrink both to the same size (at most 1024 px on the long edge), so grain and compression average out.
2. Pair up the pixels: "this input colour became that output colour". Pixels on edges count less.
3. Fit an overall trend, then a 33x33x33 grid of corrections by regularised least squares. Where the photo has data the LUT follows it; elsewhere it continues smoothly.
4. Fit twice more with outliers (local edits, dust, watermarks) played down.

The result becomes the current LUT on the starting photo, ready for further edits and Export LUT. Adjustments are reset first.

**Measured** on test photos with known LUTs, after JPG compression (average difference from the true LUT, in 8-bit levels):

| Case | Colours in the matched photo | Colours from other photos |
|---|---|---|
| Typical grade | 0.5 to 0.8 | 1.4 to 7.9 |
| Canon C-Log3 to Rec.709 V1 (simulated log photos) | 0.6 to 0.7 | 1.5 to 4.8 |

**Limits**
- Colours missing from the photo are estimates. A colourful photo, or a frame with a colour chart, gives the most dependable LUT.
- A LUT cannot hold vignettes, masks, sharpening or grain. The app warns when the leftover difference is large.
- The app warns when the photos do not line up. A shift of 3 pixels in a 640-pixel-wide photo is already too much.
- Removing a grade cannot bring back detail that was clipped to black or white.
- For a LUT meant for C-Log3 footage, the ungraded picture must be an actual C-Log3 frame, for example a still exported from Resolve.

## 6. Sessions

`.lutsession` is a readable text file holding the adjustments, curves, swatches, export size, interpolation and split position. The opened or generated LUT is stored in full. The photo is stored as a path only; if it has moved, everything else is still restored.

## 7. Interface

```
+--------------------------------------------------------------------------------+
| Open Photo | Open LUT | Clear LUT | Match Photos | Export LUT [33] [Tetra]     |
| Export Photo | Open Session | Save Session | Reset                             |
+-------------------------------------------------------+------------------------+
|  BEFORE              |                 AFTER          | > Light                |
|                      |                                | > Colour               |
|                   <  |  >   draggable split           | > Lift / Gamma / Gain  |
|                      |                                | > RGB Curves           |
|                      |                                | > Hue vs Hue / Sat     |
+-------------------------------------------------------+------------------------+
| Colour spectrum: ten swatches, before on top, after below     Reset swatches   |
+--------------------------------------------------------------------------------+
| Status or progress          photo.cr3 6000 x 4000 RAW | LUT | Fit 100% - 85% + |
+--------------------------------------------------------------------------------+
```

- **Canvas:** drag the bar to compare; double-click it to re-centre. The mouse wheel zooms at the cursor (10-800%), and dragging elsewhere pans. 100% means one working-copy pixel per screen pixel. Moving the split only changes which part of each image is drawn, so nothing is recalculated.
- **Parameters:** slider plus typed value. Double-click a name to reset it. **Reset** clears all adjustments but keeps the photo, LUT and swatches.
- **Spectrum panel:** Before on top, After below, with hex values. Click a swatch for a colour picker with RGB and hex entry. Works without a photo.
- **Default swatches** (HSL, 100% saturation, 50% lightness, every 36°):
  `#FF0000 #FF9900 #CCFF00 #33FF00 #00FF66 #00FFFF #0066FF #3300FF #CC00FF #FF0099`
- **Swatch limit:** these colours are already at maximum saturation, so *raising* Saturation barely changes some of them, and red and cyan not at all. Swap in muted colours (skin, sky, foliage) to judge saturation boosts.
- **Responsiveness:** baking and rendering run on a worker that always jumps to the newest slider value. Measured on a 2-core test machine: 7 ms to bake 33x33x33 plus 45 ms to apply it to a full preview. A typical desktop CPU has more cores and should be faster.
- **Errors** appear in a dismissible message. A failed load keeps the current photo or LUT.
- **Icon:** `LUT_Manager_2.ico` (contains 16, 32, 48, 64, 128 and 256 px) for both the EXE and the window.

## 8. Project layout

```
LUT_Manager/
  Cargo.toml  build.rs  .cargo/config.toml
  LUT_Manager_2.ico  SPEC.md  README.md
  src/
    cube.rs         parse / write
    interp.rs       trilinear / tetrahedral
    grade.rs        parameters, stages A-H
    curves.rs       monotone cubic, hue bands
    bake.rs         opened LUT + parameters -> LUT
    photo_match.rs  two photos -> LUT
    session.rs      save / open sessions
    loader.rs       JPG / PNG / RAW loading, photo export
    icc.rs          embedded profiles -> sRGB
    image_buf.rs    preview copy, resampling
    swatch.rs       default colours, evaluation
    par.rs          multithreading
    main.rs         window setup
    ui/             mod, canvas, params, spectrum, worker
  tests/example_luts.rs   checks every .cube in the project folder
```
The library has no GUI dependency. The binary is named `LUT-Manager`, giving `target\release\LUT-Manager.exe`.

## 9. Tests

- `.cube` round trip at 17, 33 and 65: values within 0.000001. Red-fastest order checked with an asymmetric LUT.
- Identity LUT with zero adjustments: all 256 grey levels and a colour sample unchanged at 8-bit, for both interpolation methods.
- Zero adjustments alone: bit-exact.
- Parser: domain and input-range handling, comments, CRLF, BOM, and each rejection case.
- Each stage: neutral at default, moves in the right direction, no NaN at extremes. Greys never reverse order.
- Bake: opened LUT + edits equals applying them one after the other at the grid points.
- Photo match: recovers a known grade in both directions, survives a local edit, and reports misaligned photos.
- Sessions: round trip, damaged files.
- Every `.cube` in the project folder: opened and re-exported without change.
- Loader: generated PNG and JPG. RAW needs real camera files, so it is a manual test.

## 10. Not included in v1

1D LUTs, log or camera colour spaces, local or masked edits, grading scopes, batch processing, saved presets.

## 11. Sources

- rawler manifest: https://docs.rs/crate/rawler/0.8.0/source/Cargo.toml.orig
- rawler develop steps: https://docs.rs/crate/rawler/latest/source/src/imgop/develop.rs
- Supported cameras: https://github.com/dnglab/dnglab/blob/main/SUPPORTED_CAMERAS.md
- eframe: https://docs.rs/crate/eframe/latest
- Resolve `.cube` layout: https://forum.blackmagicdesign.com/viewtopic.php?p=232958
- Domain lines in Resolve: https://fftrac-bg.ffmpeg.org/ticket/10431
