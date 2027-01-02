//! Puts screenshots into one PDF file, a picture per page. Written by hand: a PDF of pictures needs
//! only a few kinds of objects, and a library for it would be larger than this file.
//!
//! JPEG files go in as they are. Everything else is stored without loss, compressed like a PNG, so
//! that text in screenshots stays sharp.

use crate::backup::{OnProgress, Report};
use crate::db::Db;
use crate::error::{Error, Result};
use crate::imaging;
use flate2::{write::ZlibEncoder, Compression};
use image::{ImageDecoder, ImageReader, RgbImage};
use rusqlite::OptionalExtension;
use serde::Deserialize;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PageSize {
    A4,
    Letter,
    /// Each page as large as its picture.
    Picture,
}

/// Points (1/72 inch) per pixel: pictures appear at the size they had on a usual screen.
const PER_PIXEL: f32 = 0.75;
/// PDF readers refuse pages larger than 200 inches.
const LARGEST: f32 = 14_000.0;
const MARGIN: f32 = 28.0;

/// Writes the screenshots `ids` into `out`, in that order. Videos are left out and counted as skipped.
pub fn make(db: &Db, ids: &[i64], out: &Path, page: PageSize, progress: OnProgress) -> Result<Report> {
    let mut files = Vec::with_capacity(ids.len());
    for id in ids {
        let row = db.read(|c| {
            Ok(c.prepare_cached("SELECT file_path, filename, file_format FROM screenshots WHERE id = ?1")?
                .query_row([id], |r| Ok((r.get::<_, String>(0)?.into(), r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
                .optional()?)
        })?;
        files.extend(row);
    }
    make_from(&files, out, page, progress)
}

/// A file, its name to show, and its format.
type Source = (PathBuf, String, String);

fn make_from(files: &[Source], out: &Path, page: PageSize, progress: OnProgress) -> Result<Report> {
    let folder = out.parent().map(Path::to_owned).unwrap_or_default();
    let mut report = Report { folder, ..Default::default() };
    // Written next to it first: an existing file is only replaced by a complete one.
    let part = out.with_extension("pdf.part");
    let result = write(files, &part, page, &mut report, progress);
    if result.is_err() || report.done == 0 {
        let _ = std::fs::remove_file(&part);
        result?;
        let reason = if report.skipped > 0 { "Videos and PDFs cannot go into a PDF." } else { "None of the pictures could be read." };
        return Err(Error::Invalid(reason.into()));
    }
    std::fs::rename(&part, out)?;
    Ok(report)
}

fn write(files: &[Source], to: &Path, page: PageSize, report: &mut Report, progress: OnProgress) -> Result<()> {
    let mut pdf = Writer::create(to)?;
    let (catalog, pages) = (pdf.reserve(), pdf.reserve());
    let mut kids = Vec::new();
    for (i, (path, name, format)) in files.iter().enumerate() {
        if format == "mp4" || format == "pdf" {
            report.skipped += 1;
        } else {
            // Step guides are named so by ScreenVault: each step gets a page of its own.
            let guide = name.starts_with("Step guide");
            match pictures(path, format, page, guide) {
                Ok(list) => {
                    for p in list {
                        kids.push(pdf.page(pages, &p)?);
                    }
                    report.done += 1;
                }
                Err(e) => report.failed.push((name.clone(), e.to_string())),
            }
        }
        progress(i + 1, files.len());
    }
    let list: Vec<String> = kids.iter().map(|k| format!("{k} 0 R")).collect();
    pdf.object(pages, &format!("<< /Type /Pages /Kids [{}] /Count {} >>", list.join(" "), kids.len()))?;
    pdf.object(catalog, &format!("<< /Type /Catalog /Pages {pages} 0 R >>"))?;
    let info = pdf.reserve();
    pdf.object(info, "<< /Producer (ScreenVault) /Creator (ScreenVault) >>")?;
    pdf.finish(catalog, info)
}

/// One page: a picture, or a part of one, and where it goes.
struct Page {
    /// Page size in points.
    width: f32,
    height: f32,
    /// Where the picture goes, in points from the bottom left.
    x: f32,
    y: f32,
    shown: (f32, f32),
    image: Encoded,
}

struct Encoded {
    width: u32,
    height: u32,
    gray: bool,
    jpeg: bool,
    data: Vec<u8>,
}

/// Rows of a picture that are all one colour, such as the space between paragraphs or between steps.
fn plain_rows(rgb: &RgbImage) -> Vec<bool> {
    rgb.rows()
        .map(|mut row| {
            let first = row.next().copied();
            row.all(|p| Some(*p) == first)
        })
        .collect()
}

/// Where a long picture is cut into pages of at most `rows` rows: as low as possible where a row is all one
/// colour, so that no line of text is cut in half, else where the page is full. As (top, count).
fn cuts(plain: &[bool], rows: u32) -> Vec<(u32, u32)> {
    let h = plain.len() as u32;
    let mut out = Vec::new();
    let mut top = 0;
    while top < h {
        let limit = (top + rows).min(h);
        let end = if limit == h {
            h
        } else {
            // Not in the upper half of the page: a page should not be mostly empty.
            (top + rows / 2..limit).rev().find(|&r| plain[r as usize]).filter(|&r| r > top).unwrap_or(limit)
        };
        out.push((top, end - top));
        top = end;
    }
    out
}

/// The steps of a guide: parts with a band of one colour at least `GAP` rows tall between them, each with a little
/// of that band around it. A part too small to be a step, such as the title, goes with the next one.
fn sections(plain: &[bool]) -> Vec<(u32, u32)> {
    const GAP: usize = 24;
    const AROUND: usize = 12;
    const SMALLEST: usize = 160;
    let mut parts: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < plain.len() {
        if plain[i] {
            i += 1;
            continue;
        }
        let start = i;
        let mut end = i;
        // Until a band of GAP plain rows, or the end.
        while i < plain.len() {
            let run = plain[i..].iter().take_while(|&&p| p).count();
            if run >= GAP || i + run >= plain.len() {
                break;
            }
            i += run.max(1);
            end = i;
        }
        parts.push((start, end));
    }
    let mut merged: Vec<(usize, usize)> = Vec::new();
    let mut carry: Option<usize> = None;
    for (start, end) in parts {
        let start = carry.take().unwrap_or(start);
        if end - start < SMALLEST {
            carry = Some(start);
        } else {
            merged.push((start, end));
        }
    }
    if let (Some(start), Some(last)) = (carry, merged.last_mut()) {
        last.1 = plain.len().min(last.1.max(start)); // a small part at the very end goes with the last step
    }
    merged
        .into_iter()
        .map(|(s, e)| {
            let (s, e) = (s.saturating_sub(AROUND), (e + AROUND).min(plain.len()));
            (s as u32, (e - s) as u32)
        })
        .collect()
}

/// A page of `size` points (or as large as the picture) with `count` rows of `rgb` from `top`, at `scale`.
fn page_of(rgb: &RgbImage, top: u32, count: u32, scale: f32, size: Option<(f32, f32)>, centred: bool) -> Result<Page> {
    let w = rgb.width();
    let part = image::imageops::crop_imm(rgb, 0, top, w, count).to_image();
    let image = Encoded { width: w, height: count, gray: false, jpeg: false, data: deflate(part.as_raw())? };
    let shown = (w as f32 * scale, count as f32 * scale);
    let Some((width, height)) = size else {
        return Ok(Page { width: shown.0, height: shown.1, x: 0.0, y: 0.0, shown, image });
    };
    // Centred across; centred down if it is a whole picture, otherwise from the top.
    let x = (width - shown.0) / 2.0;
    let y = if centred { (height - shown.1) / 2.0 } else { height - MARGIN - shown.1 };
    Ok(Page { width, height, x, y, shown, image })
}

/// The size of a page, upright or turned for a wide picture.
fn paper(page: PageSize, wide: bool) -> Option<(f32, f32)> {
    let (short, long) = match page {
        PageSize::A4 => (595.28, 841.89),
        PageSize::Letter => (612.0, 792.0),
        PageSize::Picture => return None,
    };
    Some(if wide { (long, short) } else { (short, long) })
}

/// The pages a picture takes. Long pages, such as scrolling captures, are cut across pages; a step guide gets a
/// page for each step.
fn pictures(path: &Path, format: &str, page: PageSize, guide: bool) -> Result<Vec<Page>> {
    let (w, h) = image::image_dimensions(path).map_err(|e| Error::Invalid(format!("The picture could not be read: {e}")))?;
    let (w, h) = (w.max(1), h.max(1));
    if guide {
        let rgb = flat(path)?;
        let steps = sections(&plain_rows(&rgb));
        if steps.len() > 1 {
            return steps
                .into_iter()
                .map(|(top, count)| {
                    let size = paper(page, w > count);
                    let scale = match size {
                        Some((pw, ph)) => PER_PIXEL.min((pw - 2.0 * MARGIN) / w as f32).min((ph - 2.0 * MARGIN) / count as f32),
                        None => PER_PIXEL.min(LARGEST / w as f32).min(LARGEST / count as f32),
                    };
                    page_of(&rgb, top, count, scale, size, true)
                })
                .collect();
        }
    }
    // Which rows of the picture go on each page, and at what scale.
    let size = paper(page, w > h);
    let (scale, rows): (f32, u32) = match size {
        None => {
            let scale = PER_PIXEL.min(LARGEST / w as f32);
            (scale, ((LARGEST / scale) as u32).min(h))
        }
        Some(size) => {
            let room = (size.0 - 2.0 * MARGIN, size.1 - 2.0 * MARGIN);
            let mut scale = PER_PIXEL.min(room.0 / w as f32);
            let long_picture = h as f32 > w as f32 * 1.6;
            if !long_picture {
                scale = scale.min(room.1 / h as f32);
            }
            (scale, ((room.1 / scale) as u32).clamp(1, h))
        }
    };
    let whole = rows >= h;
    if whole && matches!(format, "jpg" | "jpeg") && plain_jpeg(path) {
        let gray = ImageReader::open(path)?.with_guessed_format()?.into_decoder().map(|d| d.color_type());
        let gray = matches!(gray, Ok(image::ColorType::L8));
        let image = Encoded { width: w, height: h, gray, jpeg: true, data: std::fs::read(path)? };
        let shown = (w as f32 * scale, h as f32 * scale);
        let (width, height) = size.unwrap_or(shown);
        let (x, y) = if size.is_some() { ((width - shown.0) / 2.0, (height - shown.1) / 2.0) } else { (0.0, 0.0) };
        return Ok(vec![Page { width, height, x, y, shown, image }]);
    }
    let rgb = flat(path)?;
    let parts = if whole { vec![(0, h)] } else { cuts(&plain_rows(&rgb), rows) };
    parts.into_iter().map(|(top, count)| page_of(&rgb, top, count, scale, size, whole)).collect()
}

/// JPEG files that PDF readers can show without help: grey or colour, not printing colours (CMYK).
fn plain_jpeg(path: &Path) -> bool {
    let decoder = ImageReader::open(path).ok().and_then(|r| r.with_guessed_format().ok()?.into_decoder().ok());
    decoder.is_some_and(|d| matches!(d.color_type(), image::ColorType::L8 | image::ColorType::Rgb8))
}

/// The picture on white: PDF pictures have no see-through parts of their own.
fn flat(path: &Path) -> Result<RgbImage> {
    let img = imaging::decode(path)?;
    if !img.color().has_alpha() {
        return Ok(img.into_rgb8());
    }
    let rgba = img.into_rgba8();
    let mut out = RgbImage::new(rgba.width(), rgba.height());
    for (o, p) in out.pixels_mut().zip(rgba.pixels()) {
        let a = p[3] as u32;
        for c in 0..3 {
            o[c] = ((p[c] as u32 * a + 255 * (255 - a)) / 255) as u8;
        }
    }
    Ok(out)
}

fn deflate(raw: &[u8]) -> Result<Vec<u8>> {
    let mut z = ZlibEncoder::new(Vec::with_capacity(raw.len() / 4), Compression::new(6));
    z.write_all(raw)?;
    Ok(z.finish()?)
}

/// Writes objects one after the other and remembers where each one starts, for the index at the end.
struct Writer {
    out: BufWriter<File>,
    at: u64,
    starts: Vec<u64>,
}

impl Writer {
    fn create(path: &Path) -> Result<Self> {
        let mut w = Self { out: BufWriter::new(File::create(path)?), at: 0, starts: Vec::new() };
        // The second line tells programs that the file holds more than plain text.
        w.put(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")?;
        Ok(w)
    }

    fn put(&mut self, bytes: &[u8]) -> Result<()> {
        self.out.write_all(bytes)?;
        self.at += bytes.len() as u64;
        Ok(())
    }

    /// A number for an object that is written later.
    fn reserve(&mut self) -> usize {
        self.starts.push(0);
        self.starts.len()
    }

    fn begin(&mut self, number: usize) -> Result<()> {
        self.starts[number - 1] = self.at;
        self.put(format!("{number} 0 obj\n").as_bytes())
    }

    fn object(&mut self, number: usize, body: &str) -> Result<()> {
        self.begin(number)?;
        self.put(format!("{body}\nendobj\n").as_bytes())
    }

    fn stream(&mut self, number: usize, dictionary: &str, data: &[u8]) -> Result<()> {
        self.begin(number)?;
        self.put(format!("<< {dictionary} /Length {} >>\nstream\n", data.len()).as_bytes())?;
        self.put(data)?;
        self.put(b"\nendstream\nendobj\n")
    }

    /// Writes a page and its picture; returns the number of the page.
    fn page(&mut self, pages: usize, p: &Page) -> Result<usize> {
        let (image, content, page) = (self.reserve(), self.reserve(), self.reserve());
        let i = &p.image;
        let colour = if i.gray { "/DeviceGray" } else { "/DeviceRGB" };
        let filter = if i.jpeg { "/DCTDecode" } else { "/FlateDecode" };
        let dictionary = format!(
            "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {colour} /BitsPerComponent 8 /Filter {filter}",
            i.width, i.height
        );
        self.stream(image, &dictionary, &i.data)?;
        let draw = format!("q {:.2} 0 0 {:.2} {:.2} {:.2} cm /Im Do Q", p.shown.0, p.shown.1, p.x, p.y);
        self.stream(content, "", draw.as_bytes())?;
        self.object(
            page,
            &format!(
                "<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 {:.2} {:.2}] /Resources << /XObject << /Im {image} 0 R >> >> /Contents {content} 0 R >>",
                p.width, p.height
            ),
        )?;
        Ok(page)
    }

    fn finish(mut self, catalog: usize, info: usize) -> Result<()> {
        let index = self.at;
        let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", self.starts.len() + 1);
        for start in &self.starts {
            xref.push_str(&format!("{start:010} 00000 n \n"));
        }
        xref.push_str(&format!(
            "trailer\n<< /Size {} /Root {catalog} 0 R /Info {info} 0 R >>\nstartxref\n{index}\n%%EOF\n",
            self.starts.len() + 1
        ));
        self.put(xref.as_bytes())?;
        self.out.flush()?;
        self.out.into_inner().map_err(|e| Error::Io(e.into_error()))?.sync_all()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every entry of the index must point at the start of its object, or readers call the file damaged.
    fn check_index(bytes: &[u8]) -> usize {
        assert!(bytes.starts_with(b"%PDF-1.4") && bytes.ends_with(b"%%EOF\n"));
        // The end of the file is plain text; pictures before it are not.
        let tail_at = bytes.windows(10).rposition(|w| w == b"startxref\n").unwrap();
        let start: usize = std::str::from_utf8(&bytes[tail_at + 10..]).unwrap().lines().next().unwrap().parse().unwrap();
        assert!(bytes[start..].starts_with(b"xref\n"));
        let index = std::str::from_utf8(&bytes[start..]).unwrap();
        let entries: Vec<&str> = index.lines().skip(3).take_while(|l| l.ends_with(" n ")).collect();
        for (i, e) in entries.iter().enumerate() {
            let at: usize = e[..10].parse().unwrap();
            assert!(bytes[at..].starts_with(format!("{} 0 obj", i + 1).as_bytes()), "object {}", i + 1);
        }
        bytes.windows(12).filter(|w| w == b"/Type /Page ").count()
    }

    #[test]
    fn writes_a_page_for_each_picture_and_splits_long_ones() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("wide.png");
        image::RgbaImage::from_pixel(300, 200, image::Rgba([200, 30, 30, 128])).save(&png).unwrap();
        let jpg = dir.path().join("photo.jpg");
        image::RgbImage::from_pixel(200, 300, image::Rgb([20, 120, 200])).save(&jpg).unwrap();
        let tall = dir.path().join("tall.png");
        image::RgbImage::from_pixel(800, 6000, image::Rgb([240, 240, 240])).save(&tall).unwrap();
        let files: Vec<Source> = vec![
            (png, "wide.png".into(), "png".into()),
            (jpg.clone(), "photo.jpg".into(), "jpg".into()),
            (dir.path().join("clip.mp4"), "clip.mp4".into(), "mp4".into()),
            (dir.path().join("gone.png"), "gone.png".into(), "png".into()),
            (tall, "tall.png".into(), "png".into()),
        ];
        let out = dir.path().join("Screenshots.pdf");
        let report = make_from(&files, &out, PageSize::A4, &|_, _| {}).unwrap();
        assert_eq!((report.done, report.skipped, report.failed.len()), (3, 1, 1));
        let bytes = std::fs::read(&out).unwrap();
        // 800 px wide fits A4 at 0.674 pt a pixel, 1166 rows a page: 6000 rows take 6 pages.
        assert_eq!(check_index(&bytes), 1 + 1 + 6);
        // The JPEG went in unchanged.
        let jpeg = std::fs::read(&jpg).unwrap();
        assert!(bytes.windows(jpeg.len()).any(|w| w == jpeg));
        assert!(!dir.path().join("Screenshots.pdf.part").exists());

        let same = make_from(&files, &out, PageSize::Picture, &|_, _| {}).unwrap();
        assert_eq!(same.done, 3);
        assert_eq!(check_index(&std::fs::read(&out).unwrap()), 3);
    }

    #[test]
    fn nothing_usable_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("x.pdf");
        let files: Vec<Source> = vec![(dir.path().join("a.mp4"), "a.mp4".into(), "mp4".into())];
        assert!(make_from(&files, &out, PageSize::A4, &|_, _| {}).is_err());
        assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
    }

    #[test]
    fn long_pictures_are_cut_between_lines_not_through_them() {
        // Text lines of 20 rows with 10 plain rows between them; pages of 100 rows.
        let plain: Vec<bool> = (0..300).map(|r| r % 30 >= 20).collect();
        let pages = cuts(&plain, 100);
        assert_eq!(pages.iter().map(|p| p.1).sum::<u32>(), 300, "every row, once");
        for (top, count) in &pages[..pages.len() - 1] {
            let end = top + count;
            assert!(plain[end as usize - 1] || plain[end as usize], "cut through a line at {end}");
            assert!(*count > 50, "not mostly empty: {count}");
        }
        // Nothing plain: cut where the page is full.
        assert_eq!(cuts(&vec![false; 250], 100), [(0, 100), (100, 100), (200, 50)]);
    }

    #[test]
    fn a_step_guide_gets_a_page_for_each_step() {
        // A title, then three steps of 400 rows, each with a caption above its picture, 44 plain rows apart.
        let mut plain = vec![true; 26];
        plain.extend([false; 38]);
        let step = |plain: &mut Vec<bool>| {
            plain.extend([true; 44]);
            plain.extend([false; 40]); // the caption
            plain.extend([true; 10]);
            plain.extend([false; 400]); // the picture
        };
        for _ in 0..3 {
            step(&mut plain);
        }
        plain.extend([true; 28]);
        let steps = sections(&plain);
        assert_eq!(steps.len(), 3, "{steps:?}");
        assert_eq!(steps[0].0, 14, "the title goes with the first step");
        for (top, count) in &steps {
            assert!(!plain[(*top + 12) as usize] || *top == 14, "each starts just before its caption");
            assert!(*count >= 450);
        }

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Step guide 2027-01-02 120000.png");
        let mut picture = image::RgbImage::from_pixel(900, plain.len() as u32, image::Rgb([238, 240, 243]));
        for (y, p) in plain.iter().enumerate() {
            if !p {
                for x in 30..870 {
                    picture.put_pixel(x, y as u32, image::Rgb([30, 30, 30]));
                }
            }
        }
        picture.save(&file).unwrap();
        let files: Vec<Source> = vec![(file, "Step guide 2027-01-02 120000.png".into(), "png".into())];
        let out = dir.path().join("Guide.pdf");
        make_from(&files, &out, PageSize::A4, &|_, _| {}).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        assert_eq!(check_index(&bytes), 3);
        // Wider than tall: pages lie on their side.
        assert!(String::from_utf8_lossy(&bytes).contains("/MediaBox [0 0 841.89 595.28]"));
    }

    /// A real guide, made by ScreenVault: SCREENVAULT_GUIDE=guide.png, SCREENVAULT_PDF=out.pdf.
    #[test]
    #[ignore = "needs a guide picture"]
    fn a_real_step_guide_becomes_a_page_for_each_step() {
        let file = std::path::PathBuf::from(std::env::var("SCREENVAULT_GUIDE").unwrap());
        let out = std::path::PathBuf::from(std::env::var("SCREENVAULT_PDF").unwrap());
        let files: Vec<Source> = vec![(file, "Step guide 2027-01-02 120000.png".into(), "png".into())];
        make_from(&files, &out, PageSize::A4, &|_, _| {}).unwrap();
        let pages = check_index(&std::fs::read(&out).unwrap());
        println!("pages: {pages}");
        if let Ok(look) = std::env::var("SCREENVAULT_LOOK") {
            crate::imaging::decode(&out).unwrap().save(look).unwrap();
        }
    }
}
