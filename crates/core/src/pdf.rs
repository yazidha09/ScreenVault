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
            match pictures(path, format, page) {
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

/// The pages a picture takes. Long pages, such as scrolling captures, are cut across pages.
fn pictures(path: &Path, format: &str, page: PageSize) -> Result<Vec<Page>> {
    let (w, h) = image::image_dimensions(path).map_err(|e| Error::Invalid(format!("The picture could not be read: {e}")))?;
    let (w, h) = (w.max(1), h.max(1));
    // Which rows of the picture go on each page, and at what scale.
    let (size, scale, rows): ((f32, f32), f32, u32) = match page {
        PageSize::Picture => {
            let scale = PER_PIXEL.min(LARGEST / w as f32);
            let rows = ((LARGEST / scale) as u32).min(h);
            ((0.0, 0.0), scale, rows)
        }
        PageSize::A4 | PageSize::Letter => {
            let (short, long) = if page == PageSize::A4 { (595.28, 841.89) } else { (612.0, 792.0) };
            let size = if w > h { (long, short) } else { (short, long) };
            let room = (size.0 - 2.0 * MARGIN, size.1 - 2.0 * MARGIN);
            let mut scale = PER_PIXEL.min(room.0 / w as f32);
            let long_picture = h as f32 > w as f32 * 1.6;
            if !long_picture {
                scale = scale.min(room.1 / h as f32);
            }
            let rows = ((room.1 / scale) as u32).clamp(1, h);
            (size, scale, rows)
        }
    };
    let whole = rows >= h;
    let jpeg = whole && matches!(format, "jpg" | "jpeg") && plain_jpeg(path);
    let rgb = if jpeg { None } else { Some(flat(path)?) };
    let mut out = Vec::new();
    let mut top = 0;
    while top < h {
        let count = rows.min(h - top);
        let image = match &rgb {
            None => {
                let gray = ImageReader::open(path)?.with_guessed_format()?.into_decoder().map(|d| d.color_type());
                let gray = matches!(gray, Ok(image::ColorType::L8));
                Encoded { width: w, height: h, gray, jpeg: true, data: std::fs::read(path)? }
            }
            Some(rgb) => {
                let part = image::imageops::crop_imm(rgb, 0, top, w, count).to_image();
                Encoded { width: w, height: count, gray: false, jpeg: false, data: deflate(part.as_raw())? }
            }
        };
        let shown = (w as f32 * scale, count as f32 * scale);
        let (width, height) = if page == PageSize::Picture { shown } else { size };
        // Centred across; centred down if it is the whole picture, otherwise from the top.
        let x = (width - shown.0) / 2.0;
        let y = if whole { (height - shown.1) / 2.0 } else { height - MARGIN - shown.1 };
        let y = if page == PageSize::Picture { 0.0 } else { y };
        out.push(Page { width, height, x, y, shown, image });
        top += count;
    }
    Ok(out)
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
}
