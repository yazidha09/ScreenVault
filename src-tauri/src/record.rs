//! Recording a part of the screen, or one window wherever it goes, as a video or GIF.

use crate::clicks::Watcher;
use crate::snip::follow::Follow;
use crate::snip::screen::{Pointer, Screen};
use crate::snip::sound::{self, Mixer};
use crate::snip::{Canvas, HudButton, Rect};
use screenvault_core::animation::GifWriter;
use screenvault_core::settings::VideoQuality;
use screenvault_core::video::VideoWriter;
use screenvault_core::{Error, Result};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// GIFs are large and slow in the programs that show them, so they are kept small and short.
const GIF_FPS: u32 = 12;
const GIF_LONGEST_SIDE: i32 = 960;
pub const GIF_LIMIT: Duration = Duration::from_secs(60);
pub const VIDEO_LIMIT: Duration = Duration::from_secs(30 * 60);
/// What every H.264 decoder can play.
const VIDEO_LARGEST: (i32, i32) = (4_096, 2_304);
/// Players get stuck when a video has no new picture for a long time.
const HEARTBEAT: Duration = Duration::from_millis(500);

pub struct Options {
    pub area: Rect,
    pub gif: bool,
    pub fps: u32,
    pub quality: VideoQuality,
    /// What the computer plays.
    pub sound: bool,
    pub microphone: bool,
    /// A window to follow wherever it goes, instead of the area.
    pub follow: Option<isize>,
    pub pointer: bool,
    /// Rings where the mouse clicks.
    pub clicks: bool,
    /// Keyboard shortcuts, never what is typed.
    pub keys: bool,
}

/// A finished recording.
pub struct Recorded {
    /// In ms.
    pub length: i64,
    /// Something the user should know, such as a microphone that could not be used.
    pub note: Option<&'static str>,
}

enum Part {
    /// Pixels, and when they appear in ms.
    Picture(Vec<u32>, u64),
    /// Samples, and their position.
    Sound(Vec<i16>, u64),
}

/// Size of the recording for an area: within `limit`, and even, as video encoders require.
fn output_size(area: &Rect, limit: (i32, i32), gif: bool) -> (i32, i32) {
    let (w, h) = (area.width(), area.height());
    let fit = (limit.0 as f32 / w as f32).min(limit.1 as f32 / h as f32).min(1.0);
    let (w, h) = ((w as f32 * fit).round() as i32, (h as f32 * fit).round() as i32);
    if gif { (w, h) } else { (w & !1, h & !1) }
}

/// Where the pictures come from.
enum Pictures {
    Area(Screen, Rect),
    Window(Follow),
}

impl Pictures {
    fn update(&mut self) -> windows::core::Result<bool> {
        match self {
            Pictures::Area(s, _) => s.update(),
            Pictures::Window(w) => w.update(),
        }
    }

    fn pixels(&self) -> &[u32] {
        match self {
            Pictures::Area(s, _) => s.pixels(),
            Pictures::Window(w) => w.pixels(),
        }
    }

    /// What the pixels show: where on the desktop, and their size.
    fn area(&self) -> Rect {
        match self {
            Pictures::Area(_, a) => *a,
            Pictures::Window(w) => w.area(),
        }
    }

    /// The window that was followed has been closed.
    fn gone(&self) -> bool {
        matches!(self, Pictures::Window(w) if w.gone())
    }
}

/// Puts together what a picture of the recording shows.
struct Composer {
    /// The size of the pictures that come in, which changes with a followed window.
    canvas: Canvas,
    /// The size of the recording, when it differs.
    out: Option<Canvas>,
    size: (i32, i32),
    marks: Watcher,
}

impl Composer {
    fn compose(&mut self, pixels: &[u32], area: Rect, pointer: Pointer, mut buffer: Vec<u32>) -> windows::core::Result<Vec<u32>> {
        if (self.canvas.width, self.canvas.height) != (area.width(), area.height()) {
            self.canvas = Canvas::new(area.width(), area.height())?;
        }
        self.canvas.pixels_mut().copy_from_slice(pixels);
        pointer.draw(&self.canvas, &area);
        self.marks.draw(&mut self.canvas, &area, Instant::now());
        let source = if (self.canvas.width, self.canvas.height) == self.size {
            &self.canvas
        } else {
            let out = match self.out.take() {
                Some(out) => out,
                None => Canvas::new(self.size.0, self.size.1)?,
            };
            self.canvas.fit_to(&out);
            self.out.insert(out)
        };
        buffer.clear();
        buffer.extend(source.pixels().iter().map(|p| p & 0xff_ffff));
        Ok(buffer)
    }
}

/// Records until a button arrives or the time limit is reached, or the followed window is closed.
/// `None` if it was cancelled. `tick` is called with the seconds so far.
pub fn record(options: &Options, file: &Path, buttons: &Receiver<HudButton>, tick: &dyn Fn(u64)) -> Result<Option<Recorded>> {
    let failed = |e: windows::core::Error| Error::Invalid(format!("The screen could not be recorded: {}", e.message()));
    let limits = if options.gif { (GIF_LONGEST_SIDE, GIF_LONGEST_SIDE) } else { VIDEO_LARGEST };
    let too_small = || Error::Invalid("Select a larger area to record.".into());
    let (mut pictures, (w, h)) = match options.follow {
        Some(window) => {
            let follow = Follow::open(window).map_err(failed)?;
            let size = output_size(&follow.area(), limits, options.gif);
            (Pictures::Window(follow), size)
        }
        None => {
            let (w, h) = output_size(&options.area, limits, options.gif);
            if w < 16 || h < 16 {
                return Err(too_small());
            }
            // An odd column or row is left out rather than squeezed in, which would blur everything.
            let scaled = w < options.area.width() - 1 || h < options.area.height() - 1;
            let area = if scaled { options.area } else { Rect::new(options.area.left, options.area.top, w, h) };
            (Pictures::Area(Screen::open(area).map_err(failed)?, area), (w, h))
        }
    };
    if w < 16 || h < 16 {
        return Err(too_small());
    }
    let fps = if options.gif { GIF_FPS } else { options.fps.clamp(10, 60) };
    let limit = if options.gif { GIF_LIMIT } else { VIDEO_LIMIT };
    let sources: Vec<sound::Source> = [(options.sound, sound::Source::Computer), (options.microphone, sound::Source::Microphone)]
        .into_iter()
        .filter(|(on, _)| *on && !options.gif)
        .map(|(_, s)| s)
        .collect();

    let area = pictures.area();
    let center = (area.left + area.width() / 2, area.top + area.height() / 2);
    let mut composer = Composer {
        canvas: Canvas::new(area.width(), area.height()).map_err(failed)?,
        out: None,
        size: (w, h),
        marks: Watcher::start(options.clicks, options.keys, crate::snip::scale_at(center)),
    };

    let (parts, inbox) = sync_channel::<Part>(6);
    let (recycle, spare) = sync_channel::<Vec<u32>>(6);
    let format = Format { size: (w as u32, h as u32), fps, quality: options.quality, gif: options.gif, sound: !sources.is_empty() };
    let path = file.to_owned();
    let encoder = std::thread::Builder::new().name("sv-encode".into()).spawn(move || encode(&path, format, inbox, recycle))?;

    let start = Instant::now();
    let stop = Arc::new(AtomicBool::new(false));
    let mixer = Arc::new(Mutex::new(Mixer::new(sources.len())));
    let no_microphone = Arc::new(AtomicBool::new(false));
    let listeners: Vec<_> = sources
        .iter()
        .enumerate()
        .map(|(i, &source)| {
            let (parts, stop, mixer, no_microphone) = (parts.clone(), stop.clone(), mixer.clone(), no_microphone.clone());
            std::thread::spawn(move || {
                let pass_on = |mixed: Option<(Vec<i16>, u64)>| {
                    if let Some((samples, at)) = mixed {
                        let _ = parts.send(Part::Sound(samples, at));
                    }
                };
                let result = sound::record(source, start, stop, |samples, _| pass_on(mixer.lock().unwrap().add(i, &samples)));
                if let Err(e) = result {
                    eprintln!("recording without {source:?}: {}", e.message());
                    if source == sound::Source::Microphone {
                        no_microphone.store(true, Relaxed);
                    }
                }
                // From now on it is silence, and the other source goes on alone.
                pass_on(mixer.lock().unwrap().end(i));
            })
        })
        .collect();

    let interval = Duration::from_secs(1) / fps;
    let (mut unsent, mut pointer, mut sent_at) = (true, Pointer::default(), Duration::ZERO);
    let (mut round, mut ticked) = (0u32, u64::MAX);
    let mut problem = None;
    let keep = loop {
        let now = start.elapsed();
        match pictures.update() {
            Ok(changed) => unsent |= changed,
            Err(e) => {
                problem = Some(failed(e));
                break true; // keep what there is
            }
        }
        if pictures.gone() {
            break true;
        }
        if options.pointer {
            let current = Pointer::now();
            unsent |= current != pointer;
            pointer = current;
        }
        unsent |= composer.marks.moving(); // a ring growing, a shortcut fading
        if unsent || now >= sent_at + HEARTBEAT {
            let buffer = spare.try_recv().unwrap_or_default();
            let picture = match composer.compose(pictures.pixels(), pictures.area(), pointer, buffer) {
                Ok(p) => p,
                Err(e) => {
                    problem = Some(failed(e));
                    break true;
                }
            };
            match parts.try_send(Part::Picture(picture, now.as_millis() as u64)) {
                Ok(()) => (unsent, sent_at) = (false, now),
                // The encoder is behind: the next round tries again with a newer picture.
                Err(TrySendError::Full(_)) => unsent = true,
                Err(TrySendError::Disconnected(_)) => break true, // the reason is reported below
            }
        }
        if now.as_secs() != ticked {
            ticked = now.as_secs();
            tick(ticked);
        }
        if now >= limit {
            break true;
        }
        round += 1;
        if interval * round < now {
            round = (now.as_secs_f64() / interval.as_secs_f64()) as u32 + 1; // fell behind: do not rush after it
        }
        match buttons.recv_timeout((interval * round).saturating_sub(start.elapsed())) {
            Ok(HudButton::Done) => break true,
            Ok(HudButton::Cancel) | Err(RecvTimeoutError::Disconnected) => break false,
            Ok(HudButton::Undo) | Err(RecvTimeoutError::Timeout) => {}
        }
    };
    let length = start.elapsed().as_millis() as u64;
    stop.store(true, Relaxed);
    for l in listeners {
        let _ = l.join();
    }
    // What could not be sent yet is how the recording ends, so it must not be lost.
    if unsent && keep {
        if let Ok(last) = composer.compose(pictures.pixels(), pictures.area(), pointer, Vec::new()) {
            let _ = parts.send(Part::Picture(last, length));
        }
    }
    drop(parts);
    drop(pictures); // a followed window's border goes away now
    let encoded = encoder.join().unwrap_or_else(|_| Err(Error::Invalid("The recording could not be written.".into())));
    if !keep {
        return Ok(None);
    }
    encoded?;
    let note = no_microphone
        .load(Relaxed)
        .then_some("Recorded without the microphone. Windows did not allow it, or there is none: see Windows Settings, Privacy, Microphone.");
    match problem {
        Some(e) if length < 500 => Err(e),
        _ => Ok(Some(Recorded { length: length as i64, note })),
    }
}

struct Format {
    size: (u32, u32),
    fps: u32,
    quality: VideoQuality,
    gif: bool,
    sound: bool,
}

/// Writes what arrives until every sender is gone, then completes the file.
fn encode(path: &Path, f: Format, inbox: Receiver<Part>, recycle: SyncSender<Vec<u32>>) -> Result<()> {
    let frame = 1000 / f.fps as u64;
    let mut end = 0;
    if f.gif {
        let mut out = GifWriter::create(path, f.size.0 as u16, f.size.1 as u16)?;
        for part in inbox {
            if let Part::Picture(pixels, time) = part {
                out.add(&pixels, time)?;
                end = time;
                let _ = recycle.try_send(pixels);
            }
        }
        return out.finish(end + frame);
    }
    let mut out = VideoWriter::create(path, f.size.0, f.size.1, f.fps, f.quality, f.sound)?;
    for part in inbox {
        match part {
            Part::Picture(pixels, time) => {
                out.add(&pixels, time)?;
                end = time;
                let _ = recycle.try_send(pixels);
            }
            Part::Sound(samples, at) => out.add_sound(&samples, at)?,
        }
    }
    out.finish(end + frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_and_shortcuts_are_in_the_pictures() {
        let area = Rect::new(100, 100, 400, 300);
        let mut composer = Composer {
            canvas: Canvas::new(400, 300).unwrap(),
            out: None,
            size: (400, 300),
            marks: Watcher::start(false, false, 1.0),
        };
        assert!(!composer.marks.moving());
        let black = vec![0u32; 400 * 300];
        let plain = composer.compose(&black, area, Pointer::default(), Vec::new()).unwrap();
        assert!(plain.iter().all(|&p| p == 0));
        composer.marks.pretend((300, 200), "Ctrl + C");
        assert!(composer.marks.moving());
        let shown = composer.compose(&black, area, Pointer::default(), Vec::new()).unwrap();
        // The ring is around the click, in the area's own coordinates: (200, 100).
        let edge = shown[100 * 400 + 200 + 14];
        assert!(edge >> 16 & 255 > 200 && edge >> 8 & 255 > 150 && edge & 255 < 60, "yellow: {edge:06x}");
        // The shortcut, white letters on a dark pill, at the bottom in the middle.
        let bottom: Vec<u32> = (230..290).flat_map(|y| (150..250).map(move |x| (x, y))).map(|(x, y)| shown[y * 400 + x]).collect();
        assert!(bottom.contains(&0xffffff), "white text");
        assert!(bottom.iter().any(|&p| p != 0 && p != 0xffffff), "dark pill");
    }

    #[test]
    fn a_window_that_changes_size_keeps_its_shape_in_the_recording() {
        let mut composer = Composer {
            canvas: Canvas::new(400, 300).unwrap(),
            out: None,
            size: (400, 300),
            marks: Watcher::start(false, false, 1.0),
        };
        // Made narrower: 200 × 300, white. It goes in the middle, with black on both sides.
        let white = vec![0xffffffu32; 200 * 300];
        let shown = composer.compose(&white, Rect::new(0, 0, 200, 300), Pointer::default(), Vec::new()).unwrap();
        assert_eq!(shown.len(), 400 * 300, "the recording keeps its size");
        let at = |x: usize, y: usize| shown[y * 400 + x];
        assert_eq!((at(50, 150), at(350, 150)), (0, 0), "black at the sides");
        assert_eq!(at(200, 150), 0xffffff, "the window in the middle");
        // Made larger, twice as large: it fills the recording, made smaller.
        let white = vec![0xffffffu32; 800 * 600];
        let shown = composer.compose(&white, Rect::new(0, 0, 800, 600), Pointer::default(), Vec::new()).unwrap();
        assert!(shown.iter().all(|&p| p == 0xffffff));
        // Back to its own size: as it is.
        let gray = vec![0x808080u32; 400 * 300];
        let shown = composer.compose(&gray, Rect::new(0, 0, 400, 300), Pointer::default(), Vec::new()).unwrap();
        assert_eq!(shown, gray);
    }

    /// Records a coloured window while it moves, until it is closed: the video shows the window, not what
    /// is around it, and closing the window ends the recording without losing it.
    #[test]
    #[ignore = "shows a window on the screen for a moment"]
    fn a_followed_window_is_recorded_wherever_it_goes() {
        use crate::snip::follow::WindowThread;
        let window = WindowThread::start(0xcc3333, (100, 100, 400, 300));
        let handle = window.handle;
        let (_press, buttons) = std::sync::mpsc::channel::<HudButton>();
        let file = std::env::temp_dir().join(format!("sv-follow-test-{}.mp4", std::process::id()));
        let path = file.clone();
        let recorder = std::thread::spawn(move || {
            let options = Options {
                area: Rect::new(100, 100, 400, 300),
                gif: false,
                fps: 30,
                quality: VideoQuality::Normal,
                sound: false,
                microphone: false,
                follow: Some(handle),
                pointer: false,
                clicks: false,
                keys: false,
            };
            record(&options, &path, &buttons, &|_| {}).map(|r| r.map(|r| r.length))
        });
        std::thread::sleep(Duration::from_millis(600));
        window.place((700, 250, 400, 300));
        std::thread::sleep(Duration::from_millis(600));
        window.close();
        let length = recorder.join().unwrap().unwrap().expect("kept, not discarded");
        assert!(length >= 500, "{length} ms");
        let first = screenvault_core::imaging::decode(&file).unwrap().to_rgb8();
        let _ = std::fs::remove_file(&file);
        assert_eq!(first.dimensions(), (400, 300));
        let [r, g, b] = first.get_pixel(200, 150).0;
        assert!(r > 0xb0 && g < 0x50 && b < 0x50, "the window's red: {r} {g} {b}");
    }

    #[test]
    fn recordings_fit_what_players_can_show() {
        let size = |w, h, limit, gif| output_size(&Rect::new(0, 0, w, h), limit, gif);
        assert_eq!(size(1921, 1081, VIDEO_LARGEST, false), (1920, 1080));
        assert_eq!(size(7680, 2160, VIDEO_LARGEST, false), (4096, 1152));
        assert_eq!(size(1920, 1080, (960, 960), true), (960, 540));
        assert_eq!(size(401, 301, (960, 960), true), (401, 301));
    }
}
