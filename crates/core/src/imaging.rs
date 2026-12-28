//! Decoding, thumbnails, hashing.

use crate::error::{invalid, Result};
use image::{imageops::FilterType, DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::Path;

pub type Picture = DynamicImage;
pub const PNG: ImageFormat = ImageFormat::Png;
pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff"];
/// Longest thumbnail edge: sharp at gallery sizes on high-DPI screens.
const THUMB_SIZE: u32 = 480;
/// Pictures taller than this many times their width, such as scrolling captures, keep only their top
/// part in the thumbnail. The gallery crops them anyway, and all of it would be too small to read.
const MAX_THUMB_RATIO: u32 = 3;
const TALL_THUMB_RATIO: f32 = 1.2;

pub fn has_image_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Identifies the type from the file's content, not its extension.
pub fn sniff(header: &[u8]) -> Option<&'static str> {
    if crate::document::is_pdf(header) {
        return Some("pdf");
    }
    if header.get(4..8) == Some(b"ftyp") {
        return Some("mp4");
    }
    Some(match image::guess_format(header).ok()? {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::WebP => "webp",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Gif => "gif",
        ImageFormat::Tiff => "tiff",
        _ => return None,
    })
}

pub fn mime(format: &str) -> &'static str {
    match format {
        "png" => "image/png",
        "jpg" => "image/jpeg",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "gif" => "image/gif",
        "mp4" => "video/mp4",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// The picture in a file. Of recordings, the first one; of PDFs, the first page.
pub fn decode(path: &Path) -> Result<DynamicImage> {
    if crate::document::has_pdf_extension(path) {
        return crate::document::first_page(path);
    }
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")) {
        return crate::video::first_picture(path);
    }
    let reader = ImageReader::new(BufReader::new(File::open(path)?)).with_guessed_format()?;
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    if img.width() == 0 || img.height() == 0 {
        return invalid("The image is empty.");
    }
    Ok(img)
}

/// An opaque image from raw pixels. Some sources leave the alpha channel zeroed, so it is dropped.
pub fn from_rgba(rgba: Vec<u8>, width: u32, height: u32) -> Result<DynamicImage> {
    match image::RgbaImage::from_raw(width, height, rgba) {
        Some(img) => Ok(DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(img).into_rgb8())),
        None => invalid("The captured image is damaged."),
    }
}

/// Copies `src` into `dst` while hashing, returning the digest and size.
pub fn copy_hashed(src: &mut impl Read, dst: &mut impl Write) -> Result<([u8; 32], u64)> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0;
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            return Ok((hasher.finalize().into(), total));
        }
        hasher.update(&buf[..n]);
        dst.write_all(&buf[..n])?;
        total += n as u64;
    }
}

pub fn hash_file(path: &Path) -> Result<([u8; 32], u64)> {
    copy_hashed(&mut File::open(path)?, &mut std::io::sink())
}

/// Digest of the decoded pixels: equal for the same picture saved by two different encoders.
pub fn pixel_digest(rgba: &[u8], width: u32, height: u32) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(width.to_le_bytes());
    h.update(height.to_le_bytes());
    for px in rgba.as_chunks::<4>().0 {
        h.update(&px[..3]); // encoders disagree about alpha on opaque screenshots
    }
    h.finalize().into()
}

/// Writes a JPEG thumbnail atomically, so a crash never leaves a half-written one behind.
pub fn write_thumbnail(img: &DynamicImage, dest: &Path) -> Result<()> {
    let bytes = thumbnail_jpeg(img)?;
    let dir = dest.parent().expect("thumbnail paths always have a folder");
    std::fs::create_dir_all(dir)?;
    let tmp = dest.with_extension(format!("{:?}.part", std::thread::current().id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, dest)?;
    Ok(())
}

/// The thumbnail as JPEG bytes, without writing it anywhere.
pub fn thumbnail_jpeg(img: &DynamicImage) -> Result<Vec<u8>> {
    let (w, h) = (img.width(), img.height());
    let cropped;
    let img = if h > w * MAX_THUMB_RATIO {
        cropped = img.crop_imm(0, 0, w, (w as f32 * TALL_THUMB_RATIO) as u32);
        &cropped
    } else {
        img
    };
    let small = if img.width().max(img.height()) > THUMB_SIZE {
        img.thumbnail(THUMB_SIZE, THUMB_SIZE)
    } else {
        img.clone()
    };
    let rgb = flatten(&small);
    let mut bytes = Vec::with_capacity(48 * 1024);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 82).encode_image(&rgb)?;
    Ok(bytes)
}

/// Composites transparency onto a neutral dark background (JPEG has no alpha).
fn flatten(img: &DynamicImage) -> image::RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }
    let rgba = img.to_rgba8();
    image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let p = rgba.get_pixel(x, y).0;
        let a = p[3] as u32;
        let mix = |c: u8| ((c as u32 * a + 32 * (255 - a)) / 255) as u8;
        image::Rgb([mix(p[0]), mix(p[1]), mix(p[2])])
    })
}

/// (DCT hash, gradient hash). The first finds look-alikes; the second weeds out pages that merely
/// share a layout.
pub fn perceptual_hashes(img: &DynamicImage) -> (u64, u64) {
    // `thumbnail_exact` is an area average: cheap on huge inputs and immune to aliasing.
    let base = img.thumbnail_exact(64, 64).to_luma8();
    let grid = image::imageops::resize(&base, 32, 32, FilterType::Triangle);
    (dct_hash(&grid), gradient_hash(&base))
}

fn dct_hash(img: &image::GrayImage) -> u64 {
    const N: usize = 32;
    const K: usize = 8;
    let mut cos = [[0f32; N]; K];
    for (u, row) in cos.iter_mut().enumerate() {
        for (x, c) in row.iter_mut().enumerate() {
            *c = (((2 * x + 1) * u) as f32 * std::f32::consts::PI / (2 * N) as f32).cos();
        }
    }
    let mut rows = [[0f32; K]; N];
    for (y, row) in rows.iter_mut().enumerate() {
        for u in 0..K {
            row[u] = (0..N).map(|x| img.get_pixel(x as u32, y as u32).0[0] as f32 * cos[u][x]).sum();
        }
    }
    let mut coef = [0f32; K * K];
    for v in 0..K {
        for u in 0..K {
            coef[v * K + u] = (0..N).map(|y| rows[y][u] * cos[v][y]).sum();
        }
    }
    let mut ac = coef[1..].to_vec();
    if ac.iter().all(|c| c.abs() < 16.0) {
        return 0; // flat image: the remaining coefficients are rounding noise
    }
    ac.sort_by(f32::total_cmp);
    let median = ac[ac.len() / 2];
    (1..64).fold(0, |h, i| h | ((coef[i] > median) as u64) << i)
}

fn gradient_hash(img: &image::GrayImage) -> u64 {
    let g = image::imageops::resize(img, 9, 8, FilterType::Triangle);
    let mut hash = 0;
    for y in 0..8 {
        for x in 0..8 {
            let brighter = g.get_pixel(x, y).0[0] > g.get_pixel(x + 1, y).0[0].saturating_add(1);
            hash |= (brighter as u64) << (y * 8 + x);
        }
    }
    hash
}

/// Puts pictures one under the other, in order, each centred, with `gap` pixels of `background`
/// between them. Pictures are RGBA; so is the result.
pub fn stack(parts: &[(Vec<u8>, u32, u32)], gap: u32, background: [u8; 4]) -> (Vec<u8>, u32, u32) {
    let width = parts.iter().map(|p| p.1).max().unwrap_or(0);
    let height = parts.iter().map(|p| p.2).sum::<u32>() + gap * (parts.len() as u32).saturating_sub(1);
    let mut out = background.repeat((width * height) as usize);
    let mut top = 0;
    for (rgba, w, h) in parts {
        let left = (width - w) / 2;
        for row in 0..*h {
            let from = (row * w * 4) as usize;
            let to = (((top + row) * width + left) * 4) as usize;
            out[to..to + (*w * 4) as usize].copy_from_slice(&rgba[from..from + (*w * 4) as usize]);
        }
        top += h + gap;
    }
    (out, width, height)
}

/// A lighter copy for sending: at most `longest` pixels on its longest side, as JPEG or PNG, whichever
/// is smaller. Text on a plain background is often smaller as PNG; photos and gradients as JPEG.
/// Returns the file's bytes, its extension and the new size.
pub fn smaller(img: &DynamicImage, longest: u32) -> Result<(Vec<u8>, &'static str, u32, u32)> {
    let img = if img.width().max(img.height()) > longest {
        img.resize(longest, longest, FilterType::Triangle)
    } else {
        img.clone()
    };
    // JPEG has no transparency: what is see-through becomes white, as it looks on most pages.
    let mut rgb = image::RgbImage::new(img.width(), img.height());
    for (to, from) in rgb.pixels_mut().zip(img.to_rgba8().pixels()) {
        let a = from[3] as u32;
        let mix = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
        *to = image::Rgb([mix(from[0]), mix(from[1]), mix(from[2])]);
    }
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 82).encode_image(&rgb)?;
    let mut png = Vec::new();
    DynamicImage::ImageRgb8(rgb).write_to(&mut std::io::Cursor::new(&mut png), PNG)?;
    let (w, h) = (img.width(), img.height());
    Ok(if png.len() < jpeg.len() { (png, "png", w, h) } else { (jpeg, "jpg", w, h) })
}

#[cfg(test)]
mod tests {
    #[test]
    fn stacks_parts_in_order_centred_with_gaps() {
        let red = ([255, 0, 0, 255].repeat(4 * 2), 4, 2);
        let blue = ([0, 0, 255, 255].repeat(2 * 3), 2, 3);
        let (rgba, w, h) = super::stack(&[red, blue], 1, [9, 9, 9, 255]);
        assert_eq!((w, h), (4, 2 + 1 + 3));
        let at = |x: u32, y: u32| &rgba[((y * w + x) * 4) as usize..][..4];
        assert_eq!(at(0, 0), [255, 0, 0, 255]);
        assert_eq!(at(3, 1), [255, 0, 0, 255]);
        assert_eq!(at(0, 2), [9, 9, 9, 255], "the gap");
        assert_eq!(at(0, 3), [9, 9, 9, 255], "beside the narrower part");
        assert_eq!(at(1, 3), [0, 0, 255, 255], "centred");
        assert_eq!(at(2, 5), [0, 0, 255, 255]);
        assert_eq!(super::stack(&[], 8, [0; 4]), (vec![], 0, 0));
    }

    #[test]
    fn smaller_copies_are_smaller_and_fit() {
        // Noise, like a photo: JPEG wins, and the size comes down to the limit.
        let mut seed = 7u32;
        let noisy = image::RgbaImage::from_fn(2400, 1200, |_, _| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let v = (seed >> 16) as u8;
            image::Rgba([v, v / 2, 255 - v, 255])
        });
        let (bytes, ext, w, h) = super::smaller(&image::DynamicImage::ImageRgba8(noisy), 1600).unwrap();
        assert_eq!((ext, w, h), ("jpg", 1600, 800));
        let back = image::load_from_memory(&bytes).unwrap();
        assert_eq!((back.width(), back.height()), (1600, 800));
        // A flat picture, like a page of an app: PNG wins, and a small one keeps its size.
        let flat = image::RgbaImage::from_pixel(600, 400, image::Rgba([240, 242, 245, 255]));
        let (bytes, ext, _, _) = super::smaller(&image::DynamicImage::ImageRgba8(flat), 1600).unwrap();
        assert_eq!(ext, "png");
        assert_eq!(image::load_from_memory(&bytes).unwrap().width(), 600);
    }

    use super::*;

    fn scene(seed: u32) -> DynamicImage {
        DynamicImage::ImageRgb8(image::RgbImage::from_fn(640, 400, |x, y| {
            let on = ((x / 40 + seed) * 7 + (y / 40) * (3 + seed)) % 5 < 2;
            image::Rgb(if on { [230, 230, 225] } else { [(x / 4) as u8, 40, (y / 3) as u8] })
        }))
    }

    #[test]
    fn hashes_tolerate_rescaling_but_not_different_content() {
        let a = perceptual_hashes(&scene(1));
        let b = perceptual_hashes(&scene(1).resize_exact(500, 313, FilterType::Triangle));
        let c = perceptual_hashes(&scene(2));
        assert!((a.0 ^ b.0).count_ones() <= 5, "{}", (a.0 ^ b.0).count_ones());
        assert!((a.0 ^ c.0).count_ones() > 10);
    }

    #[test]
    fn flat_images_hash_to_zero() {
        let img = DynamicImage::ImageRgb8(image::RgbImage::from_pixel(300, 200, image::Rgb([250; 3])));
        assert_eq!(perceptual_hashes(&img), (0, 0));
    }

    #[test]
    fn tall_and_transparent_images_get_thumbnails() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("a/b.jpg");
        let img = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(100, 5000, image::Rgba([255, 0, 0, 0])));
        write_thumbnail(&img, &out).unwrap();
        let t = image::open(&out).unwrap();
        assert_eq!((t.width(), t.height()), (100, 120));
        assert!(t.to_rgb8().get_pixel(5, 5).0[0] < 60);
    }
}
