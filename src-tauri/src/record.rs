//! Recording a part of the screen as a video or GIF.

use crate::snip::screen::{Pointer, Screen};
use crate::clicks::Watcher;
use crate::snip::{sound, Canvas, HudButton, Rect};
use screenvault_core::animation::GifWriter;
use screenvault_core::settings::VideoQuality;
use screenvault_core::video::VideoWriter;
use screenvault_core::{Error, Result};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::Arc;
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
    pub sound: bool,
    pub pointer: bool,
    /// Rings where the mouse clicks.
    pub clicks: bool,
    /// Keyboard shortcuts, never what is typed.
    pub keys: bool,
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

/// Puts together what a picture of the recording shows.
struct Composer {
    area: Rect,
    canvas: Canvas,
    /// Present if the recording is smaller than the area.
    small: Option<Canvas>,
    marks: Watcher,
}

impl Composer {
    fn compose(&mut self, pixels: &[u32], pointer: Pointer, mut buffer: Vec<u32>) -> Vec<u32> {
        self.canvas.pixels_mut().copy_from_slice(pixels);
        pointer.draw(&self.canvas, &self.area);
        self.marks.draw(&mut self.canvas, &self.area, Instant::now());
        let source = match &self.small {
            Some(small) => {
                self.canvas.shrink_to(small);
                small
            }
            None => &self.canvas,
        };
        buffer.clear();
        buffer.extend(source.pixels().iter().map(|p| p & 0xff_ffff));
        buffer
    }
}

/// Records until a button arrives or the time limit is reached. Returns the length in ms, or `None`
/// if it was cancelled. `tick` is called with the seconds so far.
pub fn record(options: &Options, file: &Path, buttons: &Receiver<HudButton>, tick: &dyn Fn(u64)) -> Result<Option<i64>> {
    let failed = |e: windows::core::Error| Error::Invalid(format!("The screen could not be recorded: {}", e.message()));
    let limits = if options.gif { (GIF_LONGEST_SIDE, GIF_LONGEST_SIDE) } else { VIDEO_LARGEST };
    let (w, h) = output_size(&options.area, limits, options.gif);
    if w < 16 || h < 16 {
        return Err(Error::Invalid("Select a larger area to record.".into()));
    }
    // An odd column or row is left out rather than squeezed in, which would blur everything.
    let scaled = w < options.area.width() - 1 || h < options.area.height() - 1;
    let area = if scaled { options.area } else { Rect::new(options.area.left, options.area.top, w, h) };
    let fps = if options.gif { GIF_FPS } else { options.fps.clamp(10, 60) };
    let limit = if options.gif { GIF_LIMIT } else { VIDEO_LIMIT };
    let with_sound = options.sound && !options.gif;

    let mut screen = Screen::open(area).map_err(failed)?;
    let mut composer = Composer {
        area,
        canvas: Canvas::new(area.width(), area.height()).map_err(failed)?,
        small: if scaled { Some(Canvas::new(w, h).map_err(failed)?) } else { None },
        marks: Watcher::start(options.clicks, options.keys, crate::snip::scale_at((area.left + area.width() / 2, area.top + area.height() / 2))),
    };

    let (parts, inbox) = sync_channel::<Part>(6);
    let (recycle, spare) = sync_channel::<Vec<u32>>(6);
    let format = Format { size: (w as u32, h as u32), fps, quality: options.quality, gif: options.gif, sound: with_sound };
    let path = file.to_owned();
    let encoder = std::thread::Builder::new().name("sv-encode".into()).spawn(move || encode(&path, format, inbox, recycle))?;

    let start = Instant::now();
    let stop = Arc::new(AtomicBool::new(false));
    let listener = with_sound.then(|| {
        let (parts, stop) = (parts.clone(), stop.clone());
        std::thread::spawn(move || {
            let result = sound::record(start, stop, |samples, at| drop(parts.send(Part::Sound(samples, at))));
            if let Err(e) = result {
                eprintln!("recording without sound: {}", e.message());
            }
        })
    });

    let interval = Duration::from_secs(1) / fps;
    let (mut unsent, mut pointer, mut sent_at) = (true, Pointer::default(), Duration::ZERO);
    let (mut round, mut ticked) = (0u32, u64::MAX);
    let mut problem = None;
    let keep = loop {
        let now = start.elapsed();
        match screen.update() {
            Ok(changed) => unsent |= changed,
            Err(e) => {
                problem = Some(failed(e));
                break true; // keep what there is
            }
        }
        if options.pointer {
            let current = Pointer::now();
            unsent |= current != pointer;
            pointer = current;
        }
        unsent |= composer.marks.moving(); // a ring growing, a shortcut fading
        if unsent || now >= sent_at + HEARTBEAT {
            let picture = composer.compose(screen.pixels(), pointer, spare.try_recv().unwrap_or_default());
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
            Err(RecvTimeoutError::Timeout) => {}
        }
    };
    let length = start.elapsed().as_millis() as u64;
    stop.store(true, Relaxed);
    if let Some(l) = listener {
        let _ = l.join();
    }
    // What could not be sent yet is how the recording ends, so it must not be lost.
    if unsent && keep {
        let _ = parts.send(Part::Picture(composer.compose(screen.pixels(), pointer, Vec::new()), length));
    }
    drop(parts);
    let encoded = encoder.join().unwrap_or_else(|_| Err(Error::Invalid("The recording could not be written.".into())));
    if !keep {
        return Ok(None);
    }
    encoded?;
    match problem {
        Some(e) if length < 500 => Err(e),
        _ => Ok(Some(length as i64)),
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
            area,
            canvas: Canvas::new(400, 300).unwrap(),
            small: None,
            marks: Watcher::start(false, false, 1.0),
        };
        assert!(!composer.marks.moving());
        let black = vec![0u32; 400 * 300];
        let plain = composer.compose(&black, Pointer::default(), Vec::new());
        assert!(plain.iter().all(|&p| p == 0));
        composer.marks.pretend((300, 200), "Ctrl + C");
        assert!(composer.marks.moving());
        let shown = composer.compose(&black, Pointer::default(), Vec::new());
        // The ring is around the click, in the area's own coordinates: (200, 100).
        let edge = shown[100 * 400 + 200 + 14];
        assert!(edge >> 16 & 255 > 200 && edge >> 8 & 255 > 150 && edge & 255 < 60, "yellow: {edge:06x}");
        // The shortcut, white letters on a dark pill, at the bottom in the middle.
        let bottom: Vec<u32> = (230..290).flat_map(|y| (150..250).map(move |x| (x, y))).map(|(x, y)| shown[y * 400 + x]).collect();
        assert!(bottom.contains(&0xffffff), "white text");
        assert!(bottom.iter().any(|&p| p != 0 && p != 0xffffff), "dark pill");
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
