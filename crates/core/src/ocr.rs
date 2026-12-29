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

static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Tells engines opened earlier that Windows has learned another language, so that they are opened anew.
pub fn languages_changed() {
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// Changes whenever `languages_changed` is called.
pub fn generation() -> u64 {
    GENERATION.load(std::sync::atomic::Ordering::Relaxed)
}

/// A line as an engine read it, with the area it covers in pixels of the image.
#[derive(Debug, Clone)]
struct Line {
    text: String,
    top: f32,
    bottom: f32,
    left: f32,
    right: f32,
    words: Vec<Word>,
}

/// The alphabets that tell the languages Windows can read apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Script {
    Latin,
    Cyrillic,
    Greek,
    Arabic,
    Hebrew,
    /// Chinese characters and Japanese kana.
    Han,
    Hangul,
    Other,
}

fn script_of(c: char) -> Script {
    match c as u32 {
        0x0041..=0x024F | 0x1E00..=0x1EFF => Script::Latin,
        0x0370..=0x03FF | 0x1F00..=0x1FFF => Script::Greek,
        0x0400..=0x052F => Script::Cyrillic,
        0x0590..=0x05FF => Script::Hebrew,
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => Script::Arabic,
        0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF => Script::Han,
        0x1100..=0x11FF | 0xAC00..=0xD7AF => Script::Hangul,
        _ => Script::Other,
    }
}

/// The alphabet a recognition language writes in, from its BCP-47 tag.
fn script_of_language(tag: &str) -> Script {
    let tag = tag.to_ascii_lowercase();
    let language = tag.split('-').next().unwrap_or("");
    match language {
        "ar" | "fa" | "ur" => Script::Arabic,
        "ru" | "uk" | "bg" | "be" | "mk" => Script::Cyrillic,
        "sr" if tag.contains("cyrl") => Script::Cyrillic,
        "el" => Script::Greek,
        "he" => Script::Hebrew,
        "zh" | "ja" => Script::Han,
        "ko" => Script::Hangul,
        _ => Script::Latin,
    }
}

fn is_right_to_left(word: &str) -> bool {
    word.chars().any(|c| matches!(script_of(c), Script::Arabic | Script::Hebrew))
}

/// Windows gives the words of a line from left to right as they stand on screen. Arabic and Hebrew are
/// read from right to left, with numbers and Latin words inside them read from left to right: this
/// puts the words in the order a reader follows. `None` for lines without such writing.
fn reading_order(words: &[Word]) -> Option<String> {
    if !words.iter().any(|w| is_right_to_left(&w.text)) {
        return None;
    }
    let mut on_screen: Vec<&Word> = words.iter().collect();
    on_screen.sort_by(|a, b| a.x.total_cmp(&b.x));
    // Neighbouring left-to-right words stay together, in their order.
    let mut runs: Vec<Vec<&str>> = Vec::new();
    let mut in_run = false;
    for w in on_screen {
        let rtl = is_right_to_left(&w.text);
        match runs.last_mut() {
            Some(run) if !rtl && in_run => run.push(&w.text),
            _ => runs.push(vec![&w.text]),
        }
        in_run = !rtl;
    }
    runs.reverse();
    Some(runs.into_iter().flatten().collect::<Vec<_>>().join(" "))
}

fn letters(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric()).count()
}

/// Whether a run of characters is a word rather than a shape mistaken for letters.
fn looks_like_word(word: &str) -> bool {
    let alphabetic = word.chars().filter(|c| c.is_alphabetic()).count();
    alphabetic >= 3 && alphabetic * 10 >= word.chars().count() * 6
}

/// How much real text a line holds: the letters of what looks like words.
fn quality(text: &str) -> usize {
    text.split_whitespace().filter(|w| looks_like_word(w)).map(|w| w.chars().filter(|c| c.is_alphabetic()).count()).sum()
}

/// The share of a line's letters that are in `script`, from 0 to 1.
fn share_in(text: &str, script: Script) -> f32 {
    let all = text.chars().filter(|c| c.is_alphabetic()).count();
    if all == 0 {
        return 0.0;
    }
    text.chars().filter(|c| c.is_alphabetic() && script_of(*c) == script).count() as f32 / all as f32
}

/// Takes what another language read where it read better. A language with its own alphabet wins a
/// line when it reads real words in that alphabet: the others read such lines as nonsense or as
/// Latin letters that look alike ("Bce xopowo" for "Все хорошо"). Between languages that use the same
/// letters, the one that reads more real words wins; "été" beats "6t6".
fn choose(lines: &mut Vec<Line>, found: Vec<Line>, script: Script) {
    for f in found {
        let q = quality(&f.text);
        if q == 0 {
            continue;
        }
        let middle = (f.top + f.bottom) / 2.0;
        let same_place = |l: &Line| {
            let m = (l.top + l.bottom) / 2.0;
            (l.top < middle && middle < l.bottom || f.top < m && m < f.bottom) && l.left < f.right && f.left < l.right
        };
        let there: usize = lines.iter().filter(|l| same_place(l)).map(|l| quality(&l.text)).sum();
        let better = if script == Script::Latin {
            q > there
        } else {
            share_in(&f.text, script) >= 0.6 && q * 2 >= there
        };
        if better || there == 0 && q >= 3 {
            lines.retain(|l| !same_place(l));
            let at = lines.iter().position(|l| l.top > f.top).unwrap_or(lines.len());
            lines.insert(at, f);
        }
    }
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

    /// One language, or with an empty `tag` every installed one, led by the user's own.
    pub fn open(tag: &str) -> Result<Box<dyn OcrEngine>> {
        let max_side = WinOcr::MaxImageDimension()?.min(8_000);
        let missing = |_| Error::Ocr("no Windows text recognition language is installed for this setting".into());
        if !tag.is_empty() {
            let engine = WinLanguage::CreateLanguage(&HSTRING::from(tag))
                .and_then(|l| WinOcr::TryCreateFromLanguage(&l))
                .map_err(missing)?;
            return Ok(Box::new(WindowsOcr { engine, max_side }));
        }
        let engine = WinOcr::TryCreateFromUserProfileLanguages().map_err(missing)?;
        let main_tag = engine.RecognizerLanguage()?.LanguageTag()?.to_string();
        let base = |t: &str| t.split('-').next().unwrap_or("").to_ascii_lowercase();
        let mut seen = vec![base(&main_tag)];
        let mut others = Vec::new();
        for language in WinOcr::AvailableRecognizerLanguages()? {
            let tag = language.LanguageTag()?.to_string();
            // en-GB beside en-US reads the same letters the same way.
            if seen.contains(&base(&tag)) {
                continue;
            }
            seen.push(base(&tag));
            if let Ok(engine) = WinOcr::TryCreateFromLanguage(&language) {
                others.push((WindowsOcr { engine, max_side }, script_of_language(&tag)));
            }
        }
        let main = WindowsOcr { engine, max_side };
        Ok(if others.is_empty() { Box::new(main) } else { Box::new(Several { main, others }) })
    }

    struct WindowsOcr {
        engine: WinOcr,
        max_side: u32,
    }

    /// Small screen text needs enlarging, but captures this large are legible as they are.
    const TARGET_SIDE: u32 = 3_840;
    const TILE_OVERLAP: u32 = 80;

    impl WindowsOcr {
        /// Reads the image at its own size and enlarged, then merges the two. Enlarging finds far
        /// more small text, yet now and then loses a whole line that the plain pass gets right.
        /// (Measured on 40 renderings of 4 fonts at 7 to 14 pt; see docs/ARCHITECTURE.md.)
        fn plain_lines(&self, image: &DynamicImage) -> Result<Vec<Line>> {
            let gray = image.to_luma8();
            let longest = gray.width().max(gray.height()) as f32;
            let scale = (TARGET_SIDE as f32 / longest).clamp(1.0, 2.0);
            let mut lines = self.read(&gray, 1.0)?;
            if scale > 1.1 {
                lines = merge(self.read(&gray, scale)?, lines);
            }
            Ok(lines)
        }

        /// As `plain_lines`, with passes for coloured titles, which have little contrast in brightness.
        fn all_lines(&self, image: &DynamicImage) -> Result<Vec<Line>> {
            let mut lines = self.plain_lines(image)?;
            if let Some(colour) = saturation(image) {
                for scale in COLOUR_SCALES {
                    add_missing(&mut lines, self.read(&colour, scale)?);
                }
            }
            Ok(lines)
        }
    }

    fn joined(lines: Vec<Line>) -> String {
        lines.into_iter().map(|l| l.text).collect::<Vec<_>>().join("\n")
    }

    impl OcrEngine for WindowsOcr {
        fn recognize(&self, image: &DynamicImage) -> Result<String> {
            Ok(joined(self.all_lines(image)?))
        }

        /// Without the passes for coloured titles: what needs hiding is ordinary text.
        fn words(&self, image: &DynamicImage) -> Result<Vec<Vec<Word>>> {
            Ok(self.plain_lines(image)?.into_iter().map(|l| l.words).filter(|w| !w.is_empty()).collect())
        }
    }

    /// The user's own language first, then every other language Windows can read here.
    struct Several {
        main: WindowsOcr,
        others: Vec<(WindowsOcr, Script)>,
    }

    impl OcrEngine for Several {
        fn recognize(&self, image: &DynamicImage) -> Result<String> {
            let mut lines = self.main.all_lines(image)?;
            for (engine, script) in &self.others {
                choose(&mut lines, engine.plain_lines(image)?, *script);
            }
            Ok(joined(lines))
        }

        /// With the lines only another language reads: what the import found must not slip through
        /// when it is hidden. A card number on an English receipt is sometimes read only in French.
        fn words(&self, image: &DynamicImage) -> Result<Vec<Vec<Word>>> {
            let mut lines = self.main.plain_lines(image)?;
            for (engine, _) in &self.others {
                add_missing(&mut lines, engine.plain_lines(image)?);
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
                if let Some(text) = reading_order(&l.words) {
                    l.text = text;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, top: f32) -> Line {
        Line { text: text.into(), top, bottom: top + 20.0, left: 10.0, right: 300.0, words: Vec::new() }
    }

    fn texts(lines: &[Line]) -> Vec<&str> {
        lines.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn a_language_with_its_own_alphabet_wins_its_lines() {
        // English read Arabic and Russian as nonsense or as letters that look alike.
        let mut lines = vec![line("Hello, how are you?", 0.0), line("Ji 41 L-T", 40.0), line("Bce xopowo", 80.0)];
        choose(&mut lines, vec![line("مرحبا كيف حالك", 40.0), line("Hello, how are you?", 0.0)], Script::Arabic);
        choose(&mut lines, vec![line("Все хорошо", 80.0), line("Hellо", 0.0)], Script::Cyrillic);
        assert_eq!(texts(&lines), ["Hello, how are you?", "مرحبا كيف حالك", "Все хорошо"]);
    }

    #[test]
    fn between_latin_languages_the_one_with_more_real_words_wins() {
        let mut lines = vec![line("Il a 6t6 tr6s content", 0.0), line("See you tomorrow", 40.0)];
        choose(&mut lines, vec![line("Il a été très content", 0.0), line("Sée you tomorrow", 40.0)], Script::Latin);
        assert_eq!(texts(&lines), ["Il a été très content", "See you tomorrow"]);
        // A line only the other language found is added in its place.
        choose(&mut lines, vec![line("Merci beaucoup", 20.0)], Script::Latin);
        assert_eq!(texts(&lines), ["Il a été très content", "Merci beaucoup", "See you tomorrow"]);
    }

    #[test]
    fn arabic_lines_are_read_from_the_right() {
        let word = |text: &str, x: f32| Word { text: text.into(), x, y: 0.0, w: 10.0, h: 10.0 };
        // On screen, left to right: المكتب في الاثنين يوم الاجتماع
        let line = [word("المكتب", 0.0), word("في", 20.0), word("الاثنين", 40.0), word("يوم", 60.0), word("الاجتماع", 80.0)];
        assert_eq!(reading_order(&line).unwrap(), "الاجتماع يوم الاثنين في المكتب");
        // A number and English words inside keep their own order.
        let line = [word("اليوم", 0.0), word("Order", 20.0), word("452", 40.0), word("رقم", 60.0)];
        assert_eq!(reading_order(&line).unwrap(), "رقم Order 452 اليوم");
        assert_eq!(reading_order(&[word("Hello", 0.0), word("there", 20.0)]), None, "left to right stays as Windows read it");
    }

    #[test]
    fn languages_are_told_apart_by_their_alphabet() {
        assert_eq!(script_of_language("ar-SA"), Script::Arabic);
        assert_eq!(script_of_language("ru-RU"), Script::Cyrillic);
        assert_eq!(script_of_language("sr-Cyrl-RS"), Script::Cyrillic);
        assert_eq!(script_of_language("sr-Latn-RS"), Script::Latin);
        assert_eq!(script_of_language("zh-Hans-CN"), Script::Han);
        assert_eq!(script_of_language("fr-FR"), Script::Latin);
        assert!(share_in("مرحبا abc", Script::Arabic) > 0.6);
    }
}
