//! Describing what pictures show, so that "a red car" finds one. Runs entirely on this device.
//!
//! The model (Google's SigLIP, Apache 2.0) turns pictures and phrases into lists of 768 numbers that
//! point in similar directions when they belong together. It is not part of the installer: the user
//! starts its download once, which is the only time ScreenVault itself uses the network.

use crate::db::lock;
use crate::error::{invalid, Error, Result};
use image::DynamicImage;
use ort::session::Session;
use ort::value::Tensor;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const DIMENSIONS: usize = 768;
/// A description, scaled so that its largest number fits a byte. Comparing bytes is several times
/// faster than comparing floats and changes the result by less than 1%.
pub type Look = Vec<i8>;

/// Side of the square the model looks at.
const SIDE: u32 = 224;
/// Longest phrase, in word pieces.
const PIECES: usize = 64;
/// Memory is given back after this long without use.
const IDLE: Duration = Duration::from_secs(240);

struct Source {
    name: &'static str,
    path: &'static str,
    size: u64,
    sha256: &'static str,
}
/// Pinned to one revision, and every file is checked against its fingerprint.
const ORIGIN: &str =
    "https://huggingface.co/Xenova/siglip-base-patch16-224/resolve/4649052661e53c7000355844105f8a1792088239/";
const FILES: [Source; 3] = [
    Source {
        name: "tokenizer.json",
        path: "tokenizer.json",
        size: 2_398_744,
        sha256: "4a17c975210be5ab4c36b47d8dae4eefb866dbfb1e676e394aad85dc30a3ae08",
    },
    Source {
        name: "pictures.onnx",
        path: "onnx/vision_model_int8.onnx",
        size: 94_098_316,
        sha256: "6d00762fcb4aef9bdee1b886fcccc7df466f9eae321e180f97d88e24fa13ac72",
    },
    Source {
        name: "words.onnx",
        path: "onnx/text_model_quantized.onnx",
        size: 111_475_220,
        sha256: "ad0329b1f35acc66d8953ff2559ce358da8eb0a7011794cf951523d63a4dbce2",
    },
];

pub fn download_size() -> u64 {
    FILES.iter().map(|f| f.size).sum()
}

fn vision_error(e: impl std::fmt::Display) -> Error {
    Error::Invalid(format!("Picture search is not available: {e}"))
}

/// The model and the library that runs it. Both are loaded when first needed.
pub struct Eyes {
    /// Folder with `onnxruntime.dll`.
    runtime: PathBuf,
    /// Folder for the downloaded model.
    dir: PathBuf,
    environment: OnceLock<std::result::Result<ort::environment::Environment, String>>,
    pictures: Mutex<Option<Session>>,
    words: Mutex<Option<(Session, Tokenizer)>>,
    used: Mutex<Instant>,
}

impl Eyes {
    pub fn new(runtime: PathBuf, dir: PathBuf) -> Self {
        Self {
            runtime,
            dir,
            environment: OnceLock::new(),
            pictures: Mutex::new(None),
            words: Mutex::new(None),
            used: Mutex::new(Instant::now()),
        }
    }

    /// Whether the model has been downloaded. Its files only get their final names once verified.
    pub fn is_ready(&self) -> bool {
        FILES.iter().all(|f| self.dir.join(f.name).is_file())
    }

    /// Downloads what is missing, continuing where an earlier attempt stopped. `progress` is told
    /// how many bytes are done and may stop the download by returning false.
    pub fn download(&self, progress: &dyn Fn(u64) -> bool) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let mut before = 0;
        for f in &FILES {
            let done = self.dir.join(f.name);
            if !done.is_file() {
                fetch(f, &done, &|n| progress(before + n))?;
            }
            before += f.size;
            if !progress(before) {
                return Err(Error::Cancelled);
            }
        }
        Ok(())
    }

    /// Deletes the downloaded model.
    pub fn remove(&self) -> Result<()> {
        *lock(&self.pictures) = None;
        *lock(&self.words) = None;
        for f in &FILES {
            for path in [self.dir.join(f.name), partial(&self.dir.join(f.name))] {
                if path.exists() {
                    std::fs::remove_file(path)?;
                }
            }
        }
        Ok(())
    }

    /// Loads the part that understands pictures. Fails if the model as a whole is unusable.
    pub fn prepare(self: &Arc<Self>) -> Result<()> {
        self.open(&self.pictures, || self.session("pictures.onnx", 1)).map(drop)
    }

    /// One description per part of the picture: long ones are cut up, as they would otherwise be
    /// squeezed beyond recognition.
    pub fn describe(self: &Arc<Self>, img: &DynamicImage) -> Result<Vec<Look>> {
        let mut slot = self.open(&self.pictures, || self.session("pictures.onnx", 1))?;
        let session = slot.as_mut().expect("opened above");
        parts(img)
            .iter()
            .map(|part| {
                let input = Tensor::from_array(([1usize, 3, SIDE as usize, SIDE as usize], pixels(part)?)).map_err(vision_error)?;
                let out = session.run(ort::inputs!["pixel_values" => &input]).map_err(vision_error)?;
                to_look(&out["pooler_output"])
            })
            .collect()
    }

    pub fn describe_words(self: &Arc<Self>, text: &str) -> Result<Look> {
        let mut slot = self.open(&self.words, || {
            let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 4).clamp(1, 4);
            Ok((self.session("words.onnx", threads)?, Tokenizer::open(&self.dir.join("tokenizer.json"))?))
        })?;
        let (session, tokenizer) = slot.as_mut().expect("opened above");
        let input = Tensor::from_array(([1usize, PIECES], tokenizer.encode(text))).map_err(vision_error)?;
        let out = session.run(ort::inputs!["input_ids" => &input]).map_err(vision_error)?;
        to_look(&out["pooler_output"])
    }

    /// Loads the part that understands words, so that the first search does not have to wait for it.
    pub fn warm_up(self: &Arc<Self>) {
        if self.is_ready() {
            let _ = self.describe_words("picture");
        }
    }

    fn open<'a, T: Send>(
        self: &Arc<Self>,
        slot: &'a Mutex<Option<T>>,
        load: impl FnOnce() -> Result<T>,
    ) -> Result<std::sync::MutexGuard<'a, Option<T>>> {
        let mut guard = lock(slot);
        *lock(&self.used) = Instant::now();
        if guard.is_none() {
            *guard = Some(load()?);
            self.forget_when_idle();
        }
        Ok(guard)
    }

    /// The loaded model takes up to 300 MB, which other programs can use better while nobody searches.
    fn forget_when_idle(self: &Arc<Self>) {
        let eyes = Arc::downgrade(self);
        let _ = std::thread::Builder::new().name("sv-forget".into()).spawn(move || loop {
            std::thread::sleep(IDLE / 4);
            let Some(eyes) = eyes.upgrade() else { return };
            if lock(&eyes.used).elapsed() >= IDLE {
                *lock(&eyes.pictures) = None;
                *lock(&eyes.words) = None;
                return;
            }
        });
    }

    fn session(&self, file: &str, threads: usize) -> Result<Session> {
        let environment = self.environment.get_or_init(|| start_runtime(&self.runtime)).as_ref();
        let environment = environment.map_err(vision_error)?;
        let build = || -> ort::Result<Session> {
            Session::builder(environment)?
                .with_intra_threads(threads)?
                .with_intra_op_spinning(false)? // waiting threads would keep the processor busy
                .commit_from_file(self.dir.join(file))
        };
        build().map_err(vision_error)
    }
}

fn start_runtime(folder: &Path) -> std::result::Result<ort::environment::Environment, String> {
    let library = std::path::absolute(folder.join("onnxruntime.dll")).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::System::LibraryLoader::*;
        // Loaded here first so that it finds the Visual C++ files next to it.
        let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
        // SAFETY: a full path to our own library, which stays loaded until the program ends.
        unsafe { LoadLibraryExW(&HSTRING::from(library.as_path()), None, flags) }.map_err(|e| e.message())?;
    }
    let builder = ort::init_from(&library).map_err(|e| e.to_string())?;
    builder.with_telemetry(false).build().map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- download

fn partial(path: &Path) -> PathBuf {
    path.with_extension("part")
}

fn fetch(f: &Source, dest: &Path, progress: &dyn Fn(u64) -> bool) -> Result<()> {
    let offline = |e: ureq::Error| Error::Invalid(format!("The download stopped: {e}. Try again to continue it."));
    let part = partial(dest);
    let mut file = File::options().create(true).truncate(false).read(true).write(true).open(&part)?;
    let mut have = file.seek(std::io::SeekFrom::End(0))?;
    if have > f.size {
        file.set_len(0)?;
        have = 0;
    }
    if have < f.size {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).build())
            .build()
            .into();
        let request = agent.get(format!("{ORIGIN}{}", f.path)).header("Range", format!("bytes={have}-"));
        let response = request.call().map_err(offline)?;
        if response.status() != 206 {
            have = 0; // the whole file is coming
        }
        file.set_len(have)?;
        file.seek(std::io::SeekFrom::Start(have))?;
        let mut body = response.into_body().into_reader().take(f.size - have + 1);
        let mut buffer = vec![0u8; 128 * 1024];
        loop {
            let n = body.read(&mut buffer).map_err(|e| offline(e.into()))?;
            if n == 0 {
                break;
            }
            file.write_all(&buffer[..n])?;
            have += n as u64;
            if !progress(have) {
                return Err(Error::Cancelled);
            }
        }
        file.sync_data()?;
    }
    drop(file);
    if have < f.size {
        return invalid("The download stopped early. Try again to continue it.");
    }
    if hash(&part)? != f.sha256 {
        std::fs::remove_file(&part)?;
        return invalid("The downloaded file was damaged and has been removed. Try again.");
    }
    std::fs::rename(part, dest)?;
    Ok(())
}

fn hash(path: &Path) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut file = File::open(path)?;
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => hasher.update(&buffer[..n]),
        }
    }
}

// ---------------------------------------------------------------- pictures

fn parts(img: &DynamicImage) -> Vec<std::borrow::Cow<'_, DynamicImage>> {
    const LONG: f32 = 2.4;
    const MOST: u32 = 8;
    let (w, h) = (img.width(), img.height());
    let (long, short) = (w.max(h), w.min(h).max(1));
    if (long as f32) < short as f32 * LONG {
        return vec![std::borrow::Cow::Borrowed(img)];
    }
    let count = (long as f32 / (short as f32 * 1.3)).ceil().min(MOST as f32) as u32;
    let length = long / count;
    (0..count)
        .map(|i| {
            let at = i * length;
            let part = if h > w { img.crop_imm(0, at, w, length) } else { img.crop_imm(at, 0, length, h) };
            std::borrow::Cow::Owned(part)
        })
        .collect()
}

/// The picture as the model wants it: 224 x 224, channel after channel, from -1 to 1.
fn pixels(img: &DynamicImage) -> Result<Vec<f32>> {
    use fast_image_resize::{images::Image, FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
    let rgb = img.to_rgb8();
    let source = Image::from_vec_u8(rgb.width(), rgb.height(), rgb.into_raw(), PixelType::U8x3).map_err(vision_error)?;
    let mut small = Image::new(SIDE, SIDE, PixelType::U8x3);
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::CatmullRom));
    Resizer::new().resize(&source, &mut small, &options).map_err(vision_error)?;
    let area = (SIDE * SIDE) as usize;
    let mut out = vec![0f32; 3 * area];
    for (i, p) in small.buffer().as_chunks::<3>().0.iter().enumerate() {
        for c in 0..3 {
            out[c * area + i] = p[c] as f32 / 127.5 - 1.0;
        }
    }
    Ok(out)
}

fn to_look(value: &ort::value::DynValue) -> Result<Look> {
    let (_, v) = value.try_extract_tensor::<f32>().map_err(vision_error)?;
    let largest = v.iter().fold(0f32, |m, x| m.max(x.abs()));
    if v.len() != DIMENSIONS || !largest.is_normal() {
        return Err(vision_error("the model gave an unusable answer"));
    }
    Ok(v.iter().map(|x| (x / largest * 127.0).round() as i8).collect())
}

/// Length of a description as an arrow; needed to compare directions only.
pub fn length(look: &[i8]) -> f32 {
    (look.iter().map(|x| *x as i32 * *x as i32).sum::<i32>() as f32).sqrt()
}

/// How well two descriptions agree, before dividing by their lengths.
pub fn product(a: &[i8], b: &[i8]) -> i32 {
    // Fixed-size blocks let the compiler use vector instructions.
    let (a, b) = (a.as_chunks::<32>().0, b.as_chunks::<32>().0);
    a.iter().zip(b).map(|(a, b)| (0..32).map(|i| a[i] as i16 as i32 * b[i] as i16 as i32).sum::<i32>()).sum()
}

// ---------------------------------------------------------------- words

/// Cuts a phrase into the word pieces the model knows, choosing the likeliest combination.
struct Tokenizer {
    pieces: HashMap<String, (i64, f32)>,
    longest: usize,
    unknown: f32,
}

impl Tokenizer {
    const END: i64 = 1;
    const UNKNOWN: i64 = 2;

    fn open(path: &Path) -> Result<Self> {
        #[derive(serde::Deserialize)]
        struct Model {
            vocab: Vec<(String, f32)>,
        }
        #[derive(serde::Deserialize)]
        struct Layout {
            model: Model,
        }
        let layout: Layout = serde_json::from_slice(&std::fs::read(path)?).map_err(vision_error)?;
        let vocab = layout.model.vocab;
        let worst = vocab.iter().map(|v| v.1).fold(0.0, f32::min);
        let longest = vocab.iter().map(|v| v.0.chars().count()).max().unwrap_or(1);
        let pieces = vocab.into_iter().enumerate().map(|(i, (piece, score))| (piece, (i as i64, score))).collect();
        Ok(Self { pieces, longest, unknown: worst - 10.0 })
    }

    fn encode(&self, text: &str) -> Vec<i64> {
        // As the model was trained: lower case, without punctuation, single spaces.
        let plain: String = text.to_lowercase().chars().filter(|c| !c.is_ascii_punctuation()).collect();
        let marked: Vec<char> =
            plain.split_whitespace().flat_map(|w| std::iter::once('▁').chain(w.chars())).take(400).collect();
        // Best way to reach each position: score, where its last piece starts, and that piece.
        let mut best = vec![(f32::NEG_INFINITY, 0usize, Self::UNKNOWN); marked.len() + 1];
        best[0].0 = 0.0;
        for end in 1..=marked.len() {
            for start in end.saturating_sub(self.longest)..end {
                let piece: String = marked[start..end].iter().collect();
                let (id, score) = match self.pieces.get(&piece) {
                    Some(p) => *p,
                    None if end - start == 1 => (Self::UNKNOWN, self.unknown),
                    None => continue,
                };
                let total = best[start].0 + score;
                if total > best[end].0 {
                    best[end] = (total, start, id);
                }
            }
        }
        let mut ids = Vec::new();
        let mut at = marked.len();
        while at > 0 {
            let (_, start, id) = best[at];
            // Neighbouring unknown characters count as one piece.
            if !(id == Self::UNKNOWN && ids.last() == Some(&Self::UNKNOWN)) {
                ids.push(id);
            }
            at = start;
        }
        ids.reverse();
        ids.truncate(PIECES - 1);
        ids.resize(PIECES, Self::END); // the end mark also fills the rest
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_pictures_are_cut_into_parts() {
        let count = |w, h| parts(&DynamicImage::new_rgb8(w, h)).len();
        assert_eq!((count(1920, 1080), count(800, 1600)), (1, 1));
        assert_eq!((count(1000, 5000), count(5000, 1000)), (4, 4));
        assert_eq!(count(900, 30_000), 8);
        assert_eq!(count(1, 400), 8);
    }

    #[test]
    fn descriptions_compare_by_direction() {
        let a: Vec<i8> = (0..DIMENSIONS).map(|i| (i % 200) as i8).collect();
        let same = product(&a, &a) as f32 / (length(&a) * length(&a));
        assert!((same - 1.0).abs() < 1e-3);
        let opposite: Vec<i8> = a.iter().map(|x| x.saturating_neg()).collect();
        assert!(product(&a, &opposite) < 0);
    }

    /// Needs the downloaded model: set SCREENVAULT_MODEL to its folder and SCREENVAULT_RUNTIME to
    /// the folder with onnxruntime.dll.
    #[test]
    #[ignore]
    fn words_are_cut_like_the_original() {
        let dir = PathBuf::from(std::env::var("SCREENVAULT_MODEL").unwrap());
        let t = Tokenizer::open(&dir.join("tokenizer.json")).unwrap();
        // One JSON array per line: the phrase and the pieces the reference implementation gives.
        let expected = std::fs::read_to_string(dir.join("pieces.jsonl")).unwrap();
        let mut wrong = 0;
        for line in expected.lines() {
            let (phrase, ids): (String, Vec<i64>) = serde_json::from_str(line).unwrap();
            if t.encode(&phrase) != ids {
                eprintln!("{phrase:?}\n {:?}\n {:?}", &t.encode(&phrase)[..16], &ids[..16]);
                wrong += 1;
            }
        }
        assert_eq!(wrong, 0);
    }
}
