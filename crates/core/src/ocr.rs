//! Text recognition. Runs entirely on this device.

use crate::error::{Error, Result};
use image::DynamicImage;
use serde::Serialize;

/// Raise this when recognition improves: existing images are then read again in the background.
pub const VERSION: i64 = 2;

pub trait OcrEngine {
    fn recognize(&self, image: &DynamicImage) -> Result<String>;
    /// The words of each line and where they are, in pixels of `image`. For hiding parts of it.
    fn words(&self, image: &DynamicImage) -> Result<Vec<Vec<Word>>>;
}

/// A recognised word and the area it covers.
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Language {
    pub tag: String,
    pub name: String,
}

/// Opens an engine for a BCP-47 tag, or for the user's own languages when `tag` is empty.
pub fn open(tag: &str) -> Result<Box<dyn OcrEngine>> {
    platform::open(tag)
}

/// Languages that can be recognised right now.
pub fn languages() -> Vec<Language> {
    platform::languages()
}

#[cfg(windows)]
mod platform {
    use super::*;
    use image::GrayImage;
    use windows::core::HSTRING;
    use windows::Globalization::Language as WinLanguage;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine as WinOcr;
    use windows::Security::Cryptography::CryptographicBuffer;

    impl From<windows::core::Error> for Error {
        fn from(e: windows::core::Error) -> Self {
            Error::Ocr(e.message())
        }
    }

    pub fn languages() -> Vec<Language> {
        let Ok(list) = WinOcr::AvailableRecognizerLanguages() else {
            return Vec::new();
        };
        list.into_iter()
            .filter_map(|l| {
                Some(Language {
                    tag: l.LanguageTag().ok()?.to_string(),
                    name: l.DisplayName().ok()?.to_string(),
                })
            })
            .collect()
    }

    pub fn open(tag: &str) -> Result<Box<dyn OcrEngine>> {
        let engine = if tag.is_empty() {
            WinOcr::TryCreateFromUserProfileLanguages()
        } else {
            WinLanguage::CreateLanguage(&HSTRING::from(tag)).and_then(|l| WinOcr::TryCreateFromLanguage(&l))
        };
        let engine = engine.map_err(|_| {
            Error::Ocr("no Windows text recognition language is installed for this setting".into())
        })?;
        Ok(Box::new(WindowsOcr { engine, max_side: WinOcr::MaxImageDimension()?.min(8_000) }))
    }

    struct WindowsOcr {
        engine: WinOcr,
        max_side: u32,
    }

    /// Small screen text needs enlarging, but captures this large are legible as they are.
    const TARGET_SIDE: u32 = 3_840;
    const TILE_OVERLAP: u32 = 80;

    struct Line {
        text: String,
        top: f32,
        bottom: f32,
        left: f32,
        right: f32,
        words: Vec<Word>,
    }

    impl OcrEngine for WindowsOcr {
        /// Reads the image at its own size and enlarged, then merges the two. Enlarging finds far
        /// more small text, yet now and then loses a whole line that the plain pass gets right.
        /// (Measured on 40 renderings of 4 fonts at 7 to 14 pt; see docs/ARCHITECTURE.md.)
        fn recognize(&self, image: &DynamicImage) -> Result<String> {
            let gray = image.to_luma8();
            let longest = gray.width().max(gray.height()) as f32;
            let scale = (TARGET_SIDE as f32 / longest).clamp(1.0, 2.0);
            let mut lines = self.read(&gray, 1.0)?;
            if scale > 1.1 {
                lines = merge(self.read(&gray, scale)?, lines);
            }
            if let Some(colour) = saturation(image) {
                for scale in COLOUR_SCALES {
                    add_missing(&mut lines, self.read(&colour, scale)?);
                }
            }
            Ok(lines.into_iter().map(|l| l.text).collect::<Vec<_>>().join("\n"))
        }

        /// Like `recognize`, without the passes for coloured titles: what needs hiding is ordinary text.
        fn words(&self, image: &DynamicImage) -> Result<Vec<Vec<Word>>> {
            let gray = image.to_luma8();
            let longest = gray.width().max(gray.height()) as f32;
            let scale = (TARGET_SIDE as f32 / longest).clamp(1.0, 2.0);
            let mut lines = self.read(&gray, 1.0)?;
            if scale > 1.1 {
                lines = merge(self.read(&gray, scale)?, lines);
            }
            Ok(lines.into_iter().map(|l| l.words).filter(|w| !w.is_empty()).collect())
        }
    }

    /// Titles on posters and games are large, and read better when reduced.
    const COLOUR_SCALES: [f32; 2] = [1.0, 0.5];

    /// How colourful each pixel is. Dark red on black or yellow on white have almost no contrast in
    /// brightness, but stand out here. `None` if the image has too little colour to contain any text.
    fn saturation(image: &DynamicImage) -> Option<GrayImage> {
        let rgb = image.to_rgb8();
        let sat: Vec<u8> = rgb
            .as_raw()
            .as_chunks::<3>()
            .0
            .iter()
            .map(|[r, g, b]| r.max(g).max(b) - r.min(g).min(b))
            .collect();
        let vivid = sat.iter().filter(|&&s| s > 70).count();
        (vivid * 300 > sat.len()).then(|| GrayImage::from_raw(rgb.width(), rgb.height(), sat))?
    }

    /// Adds lines that were found nowhere else. Never changes or removes existing ones: `pipeline.rs`
    /// relies on that to tell text the user edited from text an older version read.
    fn add_missing(lines: &mut Vec<Line>, found: Vec<Line>) {
        for mut f in found {
            // Pictures are full of shapes that resemble a letter or two; whole words are rarely chance.
            let words: Vec<&str> = f.text.split_whitespace().filter(|w| looks_like_word(w)).collect();
            if words.is_empty() {
                continue;
            }
            f.text = words.join(" ");
            let middle = (f.top + f.bottom) / 2.0;
            let covered: usize = lines
                .iter()
                .filter(|l| l.top < middle && middle < l.bottom && l.left < f.right && f.left < l.right)
                .map(|l| letters(&l.text))
                .sum();
            if covered * 10 < letters(&f.text) * 7 {
                let at = lines.iter().position(|l| l.top > middle).unwrap_or(lines.len());
                lines.insert(at, f);
            }
        }
    }

    fn letters(text: &str) -> usize {
        text.chars().filter(|c| c.is_alphanumeric()).count()
    }

    fn looks_like_word(word: &str) -> bool {
        let alphabetic = word.chars().filter(|c| c.is_alphabetic()).count();
        alphabetic >= 3 && alphabetic * 10 >= word.chars().count() * 6
    }

    /// Uses `main`, with lines from `extra` where `main` has little or nothing in the same place.
    fn merge(mut main: Vec<Line>, extra: Vec<Line>) -> Vec<Line> {
        for e in extra {
            let same_place = |m: &Line| {
                let middle = (m.top + m.bottom) / 2.0;
                middle > e.top && middle < e.bottom && m.left < e.right && e.left < m.right
            };
            let covered: usize = main.iter().filter(|m| same_place(m)).map(|m| letters(&m.text)).sum();
            if covered * 10 >= letters(&e.text) * 7 {
                continue;
            }
            let at = main.iter().position(|m| same_place(m) || m.top > e.bottom).unwrap_or(main.len());
            main.retain(|m| !same_place(m));
            main.insert(at.min(main.len()), e);
        }
        main
    }

    impl WindowsOcr {
        /// Recognises `gray` enlarged by `scale`. Positions are returned in original pixels.
        fn read(&self, gray: &GrayImage, scale: f32) -> Result<Vec<Line>> {
            // Wider than the engine accepts: shrink. Taller (scrolling captures): read in strips.
            let scale = scale.min(self.max_side as f32 / gray.width() as f32);
            let resized;
            let gray = if scale == 1.0 {
                gray
            } else {
                resized = resize(gray, scale)?;
                &resized
            };
            let mut lines: Vec<Line> = Vec::new();
            let mut top = 0;
            loop {
                let height = (gray.height() - top).min(self.max_side);
                let seam = lines.len().saturating_sub(6);
                let found = if height == gray.height() {
                    self.strip(gray)?
                } else {
                    self.strip(&image::imageops::crop_imm(gray, 0, top, gray.width(), height).to_image())?
                };
                for mut l in found {
                    // The overlap makes lines at the seam appear twice.
                    if top > 0 && lines[seam..].iter().any(|x| x.text == l.text) {
                        continue;
                    }
                    l.top = (l.top + top as f32) / scale;
                    l.bottom = (l.bottom + top as f32) / scale;
                    l.left /= scale;
                    l.right /= scale;
                    for w in &mut l.words {
                        w.x /= scale;
                        w.y = (w.y + top as f32) / scale;
                        w.w /= scale;
                        w.h /= scale;
                    }
                    lines.push(l);
                }
                if top + height >= gray.height() {
                    return Ok(lines);
                }
                top += height - TILE_OVERLAP;
            }
        }

        fn strip(&self, gray: &GrayImage) -> Result<Vec<Line>> {
            // The engine rejects slivers; pad them.
            let (w, h) = (gray.width().max(48), gray.height().max(48));
            let padded;
            let gray = if (w, h) == gray.dimensions() {
                gray
            } else {
                let mut p = GrayImage::from_pixel(w, h, *gray.get_pixel(0, 0));
                image::imageops::replace(&mut p, gray, 0, 0);
                padded = p;
                &padded
            };
            let buffer = CryptographicBuffer::CreateFromByteArray(gray.as_raw())?;
            let bitmap =
                SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Gray8, w as i32, h as i32)?;
            let result = self.engine.RecognizeAsync(&bitmap)?.join()?;
            let _ = bitmap.Close();
            let mut out = Vec::new();
            for line in result.Lines()? {
                let mut l = Line {
                    text: line.Text()?.to_string(),
                    top: f32::MAX,
                    bottom: 0.0,
                    left: f32::MAX,
                    right: 0.0,
                    words: Vec::new(),
                };
                for word in line.Words()? {
                    let r = word.BoundingRect()?;
                    l.top = l.top.min(r.Y);
                    l.bottom = l.bottom.max(r.Y + r.Height);
                    l.left = l.left.min(r.X);
                    l.right = l.right.max(r.X + r.Width);
                    l.words.push(Word { text: word.Text()?.to_string(), x: r.X, y: r.Y, w: r.Width, h: r.Height });
                }
                out.push(l);
            }
            Ok(out)
        }
    }

    fn resize(gray: &GrayImage, scale: f32) -> Result<GrayImage> {
        use fast_image_resize::{images::Image, images::ImageRef, FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
        let fail = |e: &dyn std::fmt::Display| Error::Ocr(format!("could not resize the image: {e}"));
        let (w, h) = gray.dimensions();
        let to = |v: u32| ((v as f32 * scale) as u32).max(1);
        let src = ImageRef::new(w, h, gray.as_raw(), PixelType::U8).map_err(|e| fail(&e))?;
        let mut dst = Image::new(to(w), to(h), PixelType::U8);
        let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3));
        Resizer::new().resize(&src, &mut dst, &options).map_err(|e| fail(&e))?;
        GrayImage::from_raw(to(w), to(h), dst.into_vec()).ok_or_else(|| fail(&"size mismatch"))
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;
    pub fn open(_: &str) -> Result<Box<dyn OcrEngine>> {
        Err(Error::Ocr("not available on this platform yet".into()))
    }
    pub fn languages() -> Vec<Language> {
        Vec::new()
    }
}
