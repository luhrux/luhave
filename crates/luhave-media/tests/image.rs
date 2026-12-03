//! Screenshots: what is saved is what was captured.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::process::Command;

use luhave_media::image::{ImageFormat, save_image};

/// Decode with the ffmpeg program to RGB.
fn decode(file: &Path) -> Vec<u8> {
    let exe = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../third_party/ffmpeg/sdk/bin/ffmpeg")
        .with_extension(std::env::consts::EXE_EXTENSION);
    let out = Command::new(exe)
        .args(["-v", "error", "-i"])
        .arg(file)
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .unwrap();
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

#[test]
fn png_is_exact_and_jpeg_is_close() {
    // An odd size, smooth colors and a garbage fourth byte (Windows leaves it undefined).
    let (w, h) = (321u32, 203u32);
    let rgb: Vec<u8> = (0..h)
        .flat_map(|y| (0..w).flat_map(move |x| [(x * 255 / w) as u8, (y * 255 / h) as u8, 200]))
        .collect();
    let bgrx: Vec<u8> = rgb.chunks(3).flat_map(|p| [p[2], p[1], p[0], 7]).collect();
    let dir = std::env::temp_dir().join(format!("luhave-image-test-{}", std::process::id()));

    let png = dir.join("a.png");
    save_image(&bgrx, w, h, ImageFormat::Png, &png).unwrap();
    assert!(decode(&png) == rgb, "PNG is lossless");

    let mut sizes = Vec::new();
    for quality in [100, 90, 20] {
        let jpg = dir.join(format!("{quality}.jpg"));
        save_image(&bgrx, w, h, ImageFormat::Jpeg { quality }, &jpg).unwrap();
        let got = decode(&jpg);
        assert_eq!(got.len(), rgb.len());
        let error: f64 = got
            .iter()
            .zip(&rgb)
            .map(|(a, b)| f64::from(a.abs_diff(*b)))
            .sum::<f64>()
            / rgb.len() as f64;
        let limit = if quality >= 90 { 3.0 } else { 12.0 };
        assert!(error < limit, "quality {quality}: {error}");
        sizes.push(std::fs::metadata(&jpg).unwrap().len());
    }
    assert!(sizes[0] > sizes[1] && sizes[1] > sizes[2], "{sizes:?}");

    // Thumbnails work for both kinds of screenshot.
    for file in [png, dir.join("90.jpg")] {
        let t = dir.join("thumb.jpg");
        luhave_media::thumb::thumbnail(&file, &t, 0.0, 160).unwrap();
        assert_eq!(decode(&t).len(), 160 * 100 * 3);
    }
    assert!(save_image(&bgrx, w + 1, h, ImageFormat::Png, &dir.join("x.png")).is_err());
    let files = std::fs::read_dir(&dir).unwrap().count();
    assert_eq!(files, 5, "no temporary files left");
    std::fs::remove_dir_all(&dir).unwrap();
}
