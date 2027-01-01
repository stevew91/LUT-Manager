# LUT Manager

A small, portable Windows app for creating, viewing, editing and exporting 3D LUTs (`.cube`) for DaVinci Resolve and other video editors. It is written in Rust, runs as a single EXE and works fully offline.

![Screenshot](/screenshot.png)

## Features

- **Create a LUT from scratch.** Open a JPG, PNG or camera RAW photo, grade it with live sliders and export the result as a `.cube` file.
- **Edit an existing LUT.** Open a `.cube` file, add adjustments on top and export both as one new LUT.
- **Create a LUT from two photos.** Give it an ungraded and a graded version of the same photo, and it works out the LUT that turns one into the other, in either direction.
- **Compare before and after.** Drag a split bar across the photo, with zoom and pan.
- **Check individual colours.** Ten swatches show how the LUT changes each colour. Click a swatch to replace it with any RGB or hex colour.
- **Export the graded photo** at full resolution, as JPG or 16-bit PNG.
- **Save your work** as a session file and pick it up later.

### Grading tools

- **Light:** exposure, contrast, highlights, shadows, whites, blacks
- **Colour:** temperature, tint, saturation, vibrance
- **Lift / gamma / gain:** master and per channel
- **Curves:** master, red, green, blue
- **Hue vs Hue** and **Hue vs Sat**

## Supported files

| Type | Formats |
|---|---|
| LUTs | Opens 3D `.cube` files from 2 to 129 points per side. Exports 17, 33 (default) or 65 |
| Photos | JPG, PNG |
| Camera RAW | CR3, CR2, NEF, ARW, DNG, RAF, RW2, ORF, PEF and others |

RAW support comes from [rawler](https://github.com/dnglab/dnglab) and depends on the camera model and compression mode, not only the file type. If a RAW file does not open, converting it to DNG or JPG usually helps.

## Build

You need 64-bit Windows 10 or later, Rust 1.95 or newer, and the MSVC Build Tools with a Windows SDK. The first build downloads the dependencies.

```
cargo build --release
```

The app is `target\release\LUT-Manager.exe`. You can copy that file anywhere; there is nothing to install.

Run the tests with `cargo test`.

## Using your LUT in Resolve

Exported LUTs expect Rec.709 pictures. Place them on Rec.709 footage, or after a Color Space Transform to Rec.709. The exception is a LUT built from log material, such as an edited C-Log3 to Rec.709 LUT, which goes on the matching log footage.

## Tips for matching two photos

- Use the same photo with the same crop and rotation. The resolution can differ.
- Choose a colourful photo. Colours that do not appear in it are estimated.
- To make a LUT for log footage, use a real log frame as the ungraded photo.
- A LUT cannot reproduce vignettes, masks, sharpening or grain. The app warns you when much of the difference is left over.

## How it works

The colour maths, `.cube` handling and photo matching are written from scratch in Rust. The interface uses [egui](https://github.com/emilk/egui). The preview applies the same LUT that gets exported, at the size you choose, so the photo on screen matches the file.

[SPEC.md](SPEC.md) has the formulas, accuracy measurements and design decisions.

## Third-party licence

The RAW decoder, `rawler`, is licensed under LGPL-2.1. If you share the EXE, make this source code available with it.
