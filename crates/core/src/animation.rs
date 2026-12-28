//! Writes animated GIFs.
//!
//! Only what changed since the previous picture is stored, in up to 255 colours chosen for that picture.
//! That keeps recordings of screens small and exact. Films and games change everywhere all the time,
//! which the format was never made for. Such a recording is made anew afterwards, with the changes to
//! size, speed and colours that it takes to stay below a limit (`fit`).

use crate::error::{Error, Result};
use gif::{DisposalMethod, Encoder, Frame, Repeat};
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::Path;

/// Marks pixels that stay as they were, until the final number is known.
const UNCHANGED: u8 = 255;

/// What may be lost to make a recording smaller.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Loss {
    /// A pixel whose colour differs no more than this from what is shown stays as it is: videos and
    /// gradients flicker that much all the time, and nobody sees it.
    still: u32,
    /// How different a colour may be from the right one, squared, if that makes a longer repetition.
    repeat: i32,
    colors: usize,
}

const BARELY: Loss = Loss { still: 5, repeat: 0, colors: 255 };

/// How much may be written by a point in time. Beyond that, pictures are left out.
#[derive(Clone, Copy)]
struct Budget {
    at_once: u64,
    per_second: u64,
}

/// While recording: generous, as `fit` follows. Only keeps the disk from filling up.
const RECORDING: Budget = Budget { at_once: 12_000_000, per_second: 2_500_000 };

fn failed(e: gif::EncodingError) -> Error {
    Error::Invalid(format!("The GIF could not be written: {e}"))
}

pub struct GifWriter {
    out: Encoder<BufWriter<File>>,
    painter: Painter,
}

impl GifWriter {
    pub fn create(path: &Path, width: u16, height: u16) -> Result<Self> {
        let mut out = Encoder::new(BufWriter::new(File::create(path)?), width, height, &[]).map_err(failed)?;
        out.set_repeat(Repeat::Infinite).map_err(failed)?;
        Ok(Self { out, painter: Painter::new(width as usize, BARELY, RECORDING) })
    }

    /// Adds a picture (`0x00RRGGBB`) that appears at `time` ms.
    pub fn add(&mut self, pixels: &[u32], time: u64) -> Result<()> {
        match self.painter.add(pixels, time) {
            Some(frame) => self.write(&frame),
            None => Ok(()),
        }
    }

    pub fn finish(mut self, time: u64) -> Result<()> {
        let until = time.max(self.painter.written_until * 10 + 100);
        for frame in self.painter.finish(until) {
            self.write(&frame)?;
        }
        Ok(())
    }

    fn write(&mut self, frame: &Frame) -> Result<()> {
        self.out.write_lzw_pre_encoded_frame(frame).map_err(failed)
    }
}

/// Turns pictures into the frames of a GIF.
struct Painter {
    width: usize,
    loss: Loss,
    budget: Budget,
    /// Size of all frames so far.
    size: u64,
    /// What a viewer sees at this point, in the colours of the file.
    shown: Vec<u32>,
    /// The latest picture, drawn once it is known how long it stays.
    waiting: Option<(Vec<u32>, u64)>,
    /// The latest picture that was left out. It is only needed if it turns out to be the last one.
    left_out: Option<(Vec<u32>, u64)>,
    /// How far in time the frames reach, in hundredths of a second: GIFs know nothing finer.
    written_until: u64,
}

impl Painter {
    fn new(width: usize, loss: Loss, budget: Budget) -> Self {
        Self { width, loss, budget, size: 0, shown: Vec::new(), waiting: None, left_out: None, written_until: 0 }
    }

    fn add(&mut self, pixels: &[u32], time: u64) -> Option<Frame<'static>> {
        if self.waiting.as_ref().is_some_and(|(p, _)| p == pixels) {
            self.left_out = None; // back to what is shown
            return None;
        }
        if self.size > self.budget.at_once + time * self.budget.per_second / 1000 {
            self.left_out = Some((pixels.to_vec(), time));
            return None;
        }
        self.left_out = None;
        let frame = self.draw_waiting(time);
        self.waiting = Some((pixels.to_vec(), time));
        frame
    }

    fn finish(&mut self, time: u64) -> Vec<Frame<'static>> {
        let mut frames = Vec::new();
        if let Some((pixels, since)) = self.left_out.take() {
            frames.extend(self.draw_waiting(since));
            self.waiting = Some((pixels, since));
        }
        frames.extend(self.draw_waiting(time));
        frames
    }

    fn draw_waiting(&mut self, until: u64) -> Option<Frame<'static>> {
        let (mut pixels, _) = self.waiting.take()?;
        if self.shown.len() == pixels.len() {
            for (new, old) in pixels.iter_mut().zip(&self.shown) {
                if similar(*new, *old, self.loss.still) {
                    *new = *old;
                }
            }
        }
        let until = (until / 10).max(self.written_until + 2); // viewers slow down anything shorter
        let delay = (until - self.written_until).min(u16::MAX as u64) as u16;
        self.written_until = until;
        let (left, top, w, h) = changed_area(&self.shown, &pixels, self.width);
        let (mut palette, mut buffer) = reduce(&self.shown, &pixels, self.width, (left, top, w, h), self.loss.colors);
        // The mark for "unchanged" comes right after the colours: fewer numbers need fewer bits.
        let unchanged = (palette.len() / 3) as u8;
        palette.extend([0, 0, 0]);
        buffer.iter_mut().filter(|i| **i == UNCHANGED).for_each(|i| *i = unchanged);
        let data = compress(&mut buffer, &palette, unchanged, self.loss.repeat);

        self.shown.resize(pixels.len(), 0);
        for (i, index) in buffer.iter().enumerate().filter(|b| *b.1 != unchanged) {
            let c = &palette[*index as usize * 3..][..3];
            self.shown[(top + i / w) * self.width + left + i % w] =
                (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
        }
        self.size += (data.len() + palette.len() + 30) as u64;
        Some(Frame {
            delay,
            dispose: DisposalMethod::Keep,
            transparent: Some(unchanged),
            left: left as u16,
            top: top as u16,
            width: w as u16,
            height: h as u16,
            palette: Some(palette),
            buffer: Cow::Owned(data),
            ..Default::default()
        })
    }
}

// ---------------------------------------------------------------- making it fit

/// Pictures that are drawn together, see `fit`.
const PART: usize = 12;

/// How a recording is made smaller: share of its width and height, pictures a second, and loss. In the
/// order in which it is noticed.
const STEPS: [(f32, u64, Loss); 9] = [
    (1.0, 12, Loss { still: 8, repeat: 500, colors: 255 }),
    (1.0, 12, Loss { still: 10, repeat: 1_100, colors: 200 }),
    (0.85, 12, Loss { still: 10, repeat: 1_100, colors: 200 }),
    (0.75, 10, Loss { still: 11, repeat: 1_300, colors: 160 }),
    (0.65, 10, Loss { still: 12, repeat: 1_600, colors: 128 }),
    (0.55, 9, Loss { still: 12, repeat: 1_900, colors: 128 }),
    (0.45, 8, Loss { still: 13, repeat: 2_200, colors: 96 }),
    (0.36, 7, Loss { still: 14, repeat: 2_500, colors: 64 }),
    (0.28, 6, Loss { still: 15, repeat: 3_000, colors: 64 }),
];

/// Makes a GIF anew if it is larger than `most` bytes, with as little loss as that takes. `progress` gets
/// percentages. The file stays as it was if anything goes wrong.
/// Leaves the file as it is if `progress` returns false, or if anything goes wrong.
pub fn fit(path: &Path, most: u64, progress: &dyn Fn(u32) -> bool) -> Result<()> {
    let size = std::fs::metadata(path)?.len();
    if size <= most {
        return Ok(());
    }
    let progress = |percent| match progress(percent) {
        true => Ok(()),
        false => Err(Error::Invalid("It was stopped.".into())),
    };
    progress(0)?;
    let info = Info::read(path)?;
    // Try each step on a few short pieces from all over the recording, rather than on all of it.
    let starts: Vec<u64> = (0..5).map(|i| info.length * (2 * i + 1) / 10).collect();
    let mut pieces: Vec<Vec<(Vec<u32>, u64)>> = vec![Vec::new(); starts.len()];
    each_picture(path, |pixels, time| {
        if let Some(piece) = starts.iter().rposition(|s| time >= *s).filter(|i| time < starts[*i] + 420) {
            pieces[piece].push((pixels.to_vec(), time));
        }
        Ok(())
    })?;
    progress(15)?;
    let guess = |step: &(f32, u64, Loss)| -> u64 {
        let size = info.scaled(step.0);
        // Size of the first picture, which is complete, and of those after it.
        let measure = |piece: &[(Vec<u32>, u64)]| -> (u64, u64, u64) {
            let mut painter = Painter::new(size.0, step.2, Budget { at_once: u64::MAX / 2, per_second: 0 });
            let mut timing = Timing::new(step.1);
            let mut sizes = Vec::new();
            for (pixels, time) in piece.iter().filter(|p| timing.wants(p.1)) {
                sizes.extend(painter.add(&info.scale(pixels, size), *time).map(|f| f.buffer.len() as u64 + 800));
            }
            sizes.extend(painter.finish(info.length).iter().map(|f| f.buffer.len() as u64 + 800));
            (sizes.first().copied().unwrap_or(0), sizes.iter().skip(1).sum(), sizes.len().saturating_sub(1) as u64)
        };
        let parts: Vec<(u64, u64, u64)> = std::thread::scope(|scope| {
            let threads: Vec<_> = pieces.iter().filter(|p| !p.is_empty()).map(|p| scope.spawn(|| measure(p))).collect();
            threads.into_iter().filter_map(|t| t.join().ok()).collect()
        });
        let n = parts.len().max(1) as u64;
        let (first, rest, count) = parts.iter().fold((0, 0, 0), |a, p| (a.0 + p.0, a.1 + p.1, a.2 + p.2));
        let pictures = (info.length * step.1 / 1000).min(info.count as u64);
        // Every part of the final work starts with a complete picture.
        let complete = pictures / PART as u64 + 1;
        first / n * complete + rest.checked_div(count).unwrap_or(0) * pictures.saturating_sub(complete)
    };
    let chosen = STEPS.iter().find(|s| guess(s) < most * 94 / 100).unwrap_or(&STEPS[STEPS.len() - 1]);
    progress(30)?;

    let size = info.scaled(chosen.0);
    let smaller = path.with_extension("smaller");
    let written = (|| -> Result<()> {
        let mut out = Encoder::new(BufWriter::new(File::create(&smaller)?), size.0 as u16, size.1 as u16, &[]).map_err(failed)?;
        out.set_repeat(Repeat::Infinite).map_err(failed)?;
        // Several parts of the recording at a time, each starting with a complete picture.
        let draw = &|part: Vec<(Vec<u32>, u64)>, until: u64| -> Vec<Frame<'static>> {
            let since = part.first().map_or(0, |p| p.1);
            // The guess may be off where a recording is uneven; the limit holds in any case.
            let share = most * 95 / 100 * (until - since) / info.length.max(1);
            let length = (until - since).max(1);
            let mut painter =
                Painter::new(size.0, chosen.2, Budget { at_once: share / 4, per_second: share * 3 / 4 * 1000 / length });
            let mut frames: Vec<_> =
                part.iter().filter_map(|(pixels, time)| painter.add(&info.scale(pixels, size), time - since)).collect();
            frames.extend(painter.finish(until - since));
            frames
        };
        let workers = std::thread::available_parallelism().map_or(2, |n| n.get() / 3).clamp(1, 4);
        std::thread::scope(|scope| {
            let mut running = VecDeque::new();
            let mut part: Vec<(Vec<u32>, u64)> = Vec::with_capacity(PART);
            let mut timing = Timing::new(chosen.1);
            let mut write = |frames: std::thread::Result<Vec<Frame>>| -> Result<()> {
                let frames = frames.map_err(|_| Error::Invalid("The GIF could not be made smaller.".into()))?;
                frames.iter().try_for_each(|f| out.write_lzw_pre_encoded_frame(f).map_err(failed))
            };
            each_picture(path, |pixels, time| {
                if !timing.wants(time) {
                    return Ok(());
                }
                if part.len() == PART {
                    let full = std::mem::take(&mut part);
                    running.push_back(scope.spawn(move || draw(full, time)));
                    if running.len() >= workers {
                        write(running.pop_front().expect("not empty").join())?;
                        progress(30 + (time * 70 / info.length.max(1)).min(70) as u32)?;
                    }
                }
                part.push((pixels.to_vec(), time));
                Ok(())
            })?;
            for thread in running {
                write(thread.join())?;
            }
            write(Ok(draw(part, info.length)))
        })
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&smaller);
        return Err(e);
    }
    std::fs::rename(&smaller, path)?;
    Ok(())
}

/// Picks pictures from a recording so that there are about as many a second as asked for.
struct Timing {
    interval: u64,
    next: u64,
}

impl Timing {
    fn new(per_second: u64) -> Self {
        Self { interval: 1000 / per_second, next: 0 }
    }
    fn wants(&mut self, time: u64) -> bool {
        // A little early is better than a whole picture late.
        if time + self.interval / 4 < self.next {
            return false;
        }
        self.next = (self.next + self.interval).max(time + self.interval / 2);
        true
    }
}

struct Info {
    width: usize,
    height: usize,
    count: usize,
    /// In ms.
    length: u64,
}

impl Info {
    fn read(path: &Path) -> Result<Self> {
        let mut options = gif::DecodeOptions::new();
        options.skip_frame_decoding(true);
        let mut file = options.read_info(BufReader::new(File::open(path)?)).map_err(unreadable)?;
        let (width, height) = (file.width() as usize, file.height() as usize);
        let (mut count, mut length) = (0, 0);
        while let Some(f) = file.next_frame_info().map_err(unreadable)? {
            count += 1;
            length += f.delay as u64 * 10;
        }
        Ok(Self { width, height, count, length })
    }

    fn scaled(&self, by: f32) -> (usize, usize) {
        let side = |v: usize| ((v as f32 * by).round() as usize).max(16).min(v);
        (side(self.width), side(self.height))
    }

    /// Averages the pixels that fall together, which is what small text needs to stay readable.
    fn scale<'a>(&self, pixels: &'a [u32], (w, h): (usize, usize)) -> Cow<'a, [u32]> {
        if (w, h) == (self.width, self.height) {
            return Cow::Borrowed(pixels);
        }
        // Shares of the old columns in each new one, in 256ths; rows work the same way.
        let shares = |old: usize, new: usize| -> Vec<(usize, Vec<u32>)> {
            let step = old as f32 / new as f32;
            (0..new)
                .map(|i| {
                    let (from, to) = (i as f32 * step, ((i + 1) as f32 * step).min(old as f32));
                    let first = from as usize;
                    let last = (to.ceil() as usize).clamp(first + 1, old);
                    let part = |x: usize| (to.min((x + 1) as f32) - from.max(x as f32)).max(0.0);
                    (first, (first..last).map(|x| (part(x) * 256.0 / step).round() as u32).collect())
                })
                .collect()
        };
        let (columns, rows) = (shares(self.width, w), shares(self.height, h));
        let mut out = Vec::with_capacity(w * h);
        for (top, parts) in &rows {
            for (left, across) in &columns {
                let mut sum = [0u32; 4];
                for (y, down) in parts.iter().enumerate() {
                    let line = &pixels[(top + y) * self.width + left..];
                    for (c, share) in line.iter().zip(across) {
                        let part = down * share;
                        sum[0] += part;
                        sum[1] += (c >> 16 & 255) * part;
                        sum[2] += (c >> 8 & 255) * part;
                        sum[3] += (c & 255) * part;
                    }
                }
                let of = |v: u32| v / sum[0].max(1);
                out.push(of(sum[1]) << 16 | of(sum[2]) << 8 | of(sum[3]));
            }
        }
        Cow::Owned(out)
    }
}

fn unreadable(e: gif::DecodingError) -> Error {
    Error::Invalid(format!("The GIF could not be read: {e}"))
}

/// Calls `f` with what a viewer sees after each picture, and when it appears in ms.
/// How long a GIF plays, in ms.
pub fn length(path: &Path) -> Result<u64> {
    Ok(Info::read(path)?.length)
}

/// Writes the part of a GIF from `from` to `to` ms into a new file.
pub fn trim(src: &Path, dst: &Path, from: u64, to: u64) -> Result<()> {
    if to < from + 100 {
        return Err(Error::Invalid("What is kept must be at least a tenth of a second long.".into()));
    }
    let info = Info::read(src)?;
    let written = (|| {
        let mut out = GifWriter::create(dst, info.width as u16, info.height as u16)?;
        // What is on the screen when the kept part starts.
        let mut before: Option<Vec<u32>> = None;
        let mut started = false;
        each_picture(src, |pixels, time| {
            if time <= from {
                before = Some(pixels.to_vec());
            } else if time < to {
                if !started {
                    out.add(before.as_deref().unwrap_or(pixels), 0)?;
                    started = true;
                }
                out.add(pixels, time - from)?;
            }
            Ok(())
        })?;
        if !started {
            let Some(p) = before else { return Err(Error::Invalid("The GIF contains no picture.".into())) };
            out.add(&p, 0)?;
        }
        out.finish(to.min(info.length.max(from + 100)) - from)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(dst);
    }
    written
}

fn each_picture(path: &Path, mut f: impl FnMut(&[u32], u64) -> Result<()>) -> Result<()> {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let mut file = options.read_info(BufReader::new(File::open(path)?)).map_err(unreadable)?;
    let width = file.width() as usize;
    let mut shown = vec![0u32; width * file.height() as usize];
    let mut time = 0;
    while let Some(frame) = file.read_next_frame().map_err(unreadable)? {
        let (left, top, w) = (frame.left as usize, frame.top as usize, frame.width as usize);
        for (y, line) in frame.buffer.chunks_exact(w * 4).enumerate() {
            let row = &mut shown[(top + y) * width + left..][..w];
            for (to, c) in row.iter_mut().zip(line.as_chunks::<4>().0).filter(|p| p.1[3] != 0) {
                *to = (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
            }
        }
        f(&shown, time)?;
        time += frame.delay as u64 * 10;
    }
    Ok(())
}

// ---------------------------------------------------------------- compression

/// The compression of GIFs (LZW), which replaces repetitions by short numbers. Where a repetition would
/// end because of a slightly different colour, up to `tolerance`, that colour is used instead and written
/// back to `pixels`. Starts with the number of bits that the pixels need, as the file does.
fn compress(pixels: &mut [u8], palette: &[u8], unchanged: u8, tolerance: i32) -> Vec<u8> {
    const MOST: usize = 4096;
    const NONE: u16 = u16::MAX;
    let colors = palette.as_chunks::<3>().0;
    let bits = (colors.len().max(4)).next_power_of_two().trailing_zeros() as usize;
    let (clear, end) = (1usize << bits, (1usize << bits) + 1);
    let distance = |a: u8, b: u8| -> i32 {
        if a == unchanged || b == unchanged {
            return i32::MAX;
        }
        let (a, b) = (colors[a as usize], colors[b as usize]);
        // Green counts most for the eye, blue least.
        let d = |i: usize| a[i] as i32 - b[i] as i32;
        (d(0) * d(0) * 3 + d(1) * d(1) * 6 + d(2) * d(2)) / 4
    };
    let distances: Vec<i32> = match tolerance {
        0 => Vec::new(),
        _ => (0..colors.len() * colors.len()).map(|i| distance((i / colors.len()) as u8, (i % colors.len()) as u8)).collect(),
    };

    let mut out = Vec::with_capacity(pixels.len() / 2 + 16);
    out.push(bits as u8);
    let (mut held, mut held_bits) = (0u32, 0usize);
    let mut put = |code: usize, size: usize| {
        held |= (code as u32) << held_bits;
        held_bits += size;
        while held_bits >= 8 {
            out.push(held as u8);
            held >>= 8;
            held_bits -= 8;
        }
    };
    // Known repetitions as a tree: what may follow each of them.
    let mut next_of = vec![NONE; MOST * 256];
    let mut entries: Vec<(u16, u8)> = Vec::with_capacity(MOST);
    let (mut child, mut sibling) = (vec![NONE; MOST], vec![NONE; MOST]);

    let mut size = bits + 1;
    put(clear, size);
    let mut pixel = pixels.iter_mut();
    let Some(first) = pixel.next() else {
        put(end, size);
        put(0, 7);
        return out;
    };
    let mut current = *first as usize;
    for p in pixel {
        let wanted = *p;
        let exact = next_of[current << 8 | wanted as usize];
        if exact != NONE {
            current = exact as usize;
            continue;
        }
        if tolerance > 0 && wanted != unchanged {
            let row = &distances[wanted as usize * colors.len()..][..colors.len()];
            let (mut best, mut off) = (NONE, tolerance);
            let mut c = child[current];
            while c != NONE {
                let d = row[entries[c as usize - end - 1].1 as usize];
                if d < off {
                    (best, off) = (c, d);
                }
                c = sibling[c as usize];
            }
            if best != NONE {
                *p = entries[best as usize - end - 1].1;
                current = best as usize;
                continue;
            }
        }
        put(current, size);
        let code = end + 1 + entries.len();
        if code < MOST {
            next_of[current << 8 | wanted as usize] = code as u16;
            entries.push((current as u16, wanted));
            (sibling[code], child[current]) = (child[current], code as u16);
            if code == 1 << size && size < 12 {
                size += 1;
            }
        } else {
            put(clear, size);
            for (i, (parent, value)) in entries.drain(..).enumerate() {
                next_of[(parent as usize) << 8 | value as usize] = NONE;
                (child[parent as usize], child[end + 1 + i], sibling[end + 1 + i]) = (NONE, NONE, NONE);
            }
            size = bits + 1;
        }
        current = wanted as usize;
    }
    put(current, size);
    if end + 1 + entries.len() == 1 << size && size < 12 {
        size += 1;
    }
    put(end, size);
    put(0, 7);
    out
}

// ---------------------------------------------------------------- colours

fn similar(a: u32, b: u32, off_by: u32) -> bool {
    let off = |shift: u32| (a >> shift & 255).abs_diff(b >> shift & 255);
    off(0) <= off_by && off(8) <= off_by && off(16) <= off_by
}

/// Smallest rectangle around all changes: left, top, width, height.
fn changed_area(old: &[u32], new: &[u32], width: usize) -> (usize, usize, usize, usize) {
    let height = new.len() / width;
    if old.len() != new.len() {
        return (0, 0, width, height);
    }
    let differs = |y: usize| old[y * width..(y + 1) * width] != new[y * width..(y + 1) * width];
    let Some(top) = (0..height).find(|y| differs(*y)) else { return (0, 0, 1, 1) };
    let bottom = (top..height).rev().find(|y| differs(*y)).unwrap_or(top);
    let (mut left, mut right) = (width, 0);
    for y in top..=bottom {
        let (a, b) = (&old[y * width..(y + 1) * width], &new[y * width..(y + 1) * width]);
        if let Some(x) = a.iter().zip(b).take(left).position(|(p, q)| p != q) {
            left = x;
        }
        if let Some(x) = (right..width).rev().find(|x| a[*x] != b[*x]) {
            right = x;
        }
    }
    (left, top, right + 1 - left, bottom + 1 - top)
}

/// Chooses up to `most` (at most 255) colours for the changed pixels and expresses them in those colours.
fn reduce(
    old: &[u32],
    new: &[u32],
    width: usize,
    area: (usize, usize, usize, usize),
    most: usize,
) -> (Vec<u8>, Vec<u8>) {
    let (left, top, w, h) = area;
    let first = old.len() != new.len();
    let pixel = |i: usize| {
        let at = (top + i / w) * width + left + i % w;
        (first || old[at] != new[at]).then(|| new[at] & 0xff_ffff)
    };
    let rgb = |c: u32| [(c >> 16) as u8, (c >> 8) as u8, c as u8];

    // Most screens have few colours: then every one is kept exactly.
    let mut exact: HashMap<u32, u8> = HashMap::new();
    let mut palette = Vec::new();
    let mut buffer = Vec::with_capacity(w * h);
    let mut previous = (u32::MAX, 0u8);
    for i in 0..w * h {
        let Some(c) = pixel(i) else {
            buffer.push(UNCHANGED);
            continue;
        };
        if c != previous.0 {
            let next = exact.len();
            let index = *exact.entry(c).or_insert_with(|| {
                palette.extend(rgb(c));
                next as u8
            });
            if exact.len() > most {
                break;
            }
            previous = (c, index);
        }
        buffer.push(previous.1);
    }
    if exact.len() <= most {
        return (palette, buffer);
    }

    // Too many: group similar colours by repeatedly halving the group that spreads furthest.
    #[derive(Clone, Copy, Default)]
    struct Bin {
        count: u64,
        sum: [u64; 3],
    }
    let bin_of = |c: u32| (c >> 9 & 0x7c00 | c >> 6 & 0x3e0 | c >> 3 & 0x1f) as usize;
    let mut bins = vec![Bin::default(); 1 << 15];
    for c in (0..w * h).filter_map(pixel) {
        let bin = &mut bins[bin_of(c)];
        bin.count += 1;
        for (sum, v) in bin.sum.iter_mut().zip(rgb(c)) {
            *sum += v as u64;
        }
    }
    let channel = |bin: usize, c: usize| bin >> (10 - 5 * c) & 31;
    struct Group {
        bins: Vec<usize>,
        axis: usize,
        worth: u64,
    }
    let group = |members: Vec<usize>| {
        let spread = |c: usize| {
            let values = members.iter().map(|b| channel(*b, c));
            values.clone().max().unwrap_or(0) - values.min().unwrap_or(0)
        };
        let axis = (0..3).max_by_key(|c| spread(*c)).unwrap_or(0);
        let count: u64 = members.iter().map(|b| bins[*b].count).sum();
        // Large areas matter more, but small colourful details must survive, too.
        let worth = ((count as f64).sqrt() * (spread(axis) as f64).powi(2)) as u64;
        Group { bins: members, axis, worth }
    };
    let mut groups = vec![group((0..bins.len()).filter(|b| bins[*b].count > 0).collect())];
    while groups.len() < most {
        let Some(at) = (0..groups.len()).filter(|g| groups[*g].worth > 0).max_by_key(|g| groups[*g].worth) else { break };
        let Group { bins: mut members, axis, .. } = groups.swap_remove(at);
        members.sort_unstable_by_key(|b| channel(*b, axis));
        let half = members.iter().map(|b| bins[*b].count).sum::<u64>() / 2;
        let mut seen = 0;
        let cut = members.iter().position(|b| {
            seen += bins[*b].count;
            seen > half
        });
        let cut = cut.unwrap_or(0).clamp(1, members.len() - 1);
        let upper = members.split_off(cut);
        groups.push(group(members));
        groups.push(group(upper));
    }
    let mut index_of = vec![0u8; bins.len()];
    let mut palette = Vec::with_capacity(groups.len() * 3);
    for (i, g) in groups.iter().enumerate() {
        let count: u64 = g.bins.iter().map(|b| bins[*b].count).sum::<u64>().max(1);
        palette.extend((0..3).map(|c| (g.bins.iter().map(|b| bins[*b].sum[c]).sum::<u64>() / count) as u8));
        g.bins.iter().for_each(|b| index_of[*b] = i as u8);
    }
    let buffer = (0..w * h).map(|i| pixel(i).map_or(UNCHANGED, |c| index_of[bin_of(c)])).collect();
    (palette, buffer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::AnimationDecoder;

    #[test]
    fn trimmed_gifs_keep_the_middle() {
        let dir = tempfile::tempdir().unwrap();
        let (src, dst) = (dir.path().join("a.gif"), dir.path().join("b.gif"));
        let (w, h) = (40usize, 30usize);
        let mut gif = GifWriter::create(&src, w as u16, h as u16).unwrap();
        for n in 0..30u64 {
            let color = [0xd02020, 0x20a040, 0x2040d0][n as usize / 10];
            gif.add(&vec![color; w * h], n * 100).unwrap();
        }
        gif.finish(3_000).unwrap();
        trim(&src, &dst, 1_050, 1_950).unwrap();
        let frames: Vec<_> = image::codecs::gif::GifDecoder::new(BufReader::new(File::open(&dst).unwrap()))
            .unwrap()
            .into_frames()
            .collect_frames()
            .unwrap();
        let length: u32 = frames.iter().map(|f| f.delay().numer_denom_ms().0 / f.delay().numer_denom_ms().1.max(1)).sum();
        assert!((850..=950).contains(&length), "about 0.9 s long: {length} ms");
        for f in [&frames[0], frames.last().unwrap()] {
            let p = f.buffer().get_pixel(w as u32 / 2, h as u32 / 2).0;
            assert!(p[1] > 120 && p[0] < 80, "green from start to end: {p:?}");
        }
    }

    #[test]
    fn recordings_play_back_as_they_were() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.gif");
        let (w, h) = (120usize, 80usize);
        // A square moving over a background with few colours, then one with thousands.
        let frame = |n: usize| -> Vec<u32> {
            (0..w * h)
                .map(|i| {
                    let (x, y) = (i % w, i / w);
                    let square = (n * 10..n * 10 + 20).contains(&x) && (20..40).contains(&y);
                    match (square, n < 3) {
                        (true, _) => 0xff3300,
                        (false, true) => if y < 10 { 0x112233 } else { 0xeeeeee },
                        (false, false) => ((x * 2) as u32) << 16 | ((y * 3) as u32) << 8 | 0x40,
                    }
                })
                .collect()
        };
        let mut gif = GifWriter::create(&path, w as u16, h as u16).unwrap();
        for n in 0..5 {
            gif.add(&frame(n), n as u64 * 100).unwrap();
            gif.add(&frame(n), n as u64 * 100 + 50).unwrap(); // nothing new
        }
        gif.finish(700).unwrap();

        let decoder = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(File::open(&path).unwrap())).unwrap();
        let frames = decoder.into_frames().collect_frames().unwrap();
        assert_eq!(frames.len(), 5);
        let delays: Vec<u32> = frames.iter().map(|f| f.delay().numer_denom_ms().0).collect();
        assert_eq!(delays, [100, 100, 100, 100, 300]);
        for (n, f) in frames.iter().enumerate() {
            let worst = f.buffer().pixels().zip(frame(n)).map(|(p, e)| {
                let e = [(e >> 16) as u8, (e >> 8) as u8, e as u8];
                (0..3).map(|c| p.0[c].abs_diff(e[c])).max().unwrap()
            });
            // Exact as long as there are few colours.
            let worst = worst.max().unwrap();
            assert!(worst <= if n < 3 { 0 } else { 16 }, "picture {n}: {worst}");
        }
    }

    #[test]
    fn busy_recordings_stay_small_and_end_correctly() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.gif");
        let (w, h) = (600usize, 400usize);
        let mut random = 7u32;
        let mut noise = || {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            random & 0xff_ffff
        };
        let mut gif = GifWriter::create(&path, w as u16, h as u16).unwrap();
        // 20 seconds of pictures that cannot be compressed at all.
        for n in 0..240u64 {
            let picture: Vec<u32> = (0..w * h).map(|_| noise()).collect();
            gif.add(&picture, n * 83).unwrap();
        }
        let last = vec![0x00aa44u32; w * h];
        gif.add(&last, 20_000).unwrap();
        gif.finish(20_500).unwrap();
        let size = std::fs::metadata(&path).unwrap().len();
        assert!(size < 63_000_000, "{size}");
        assert!(fit(&path, 5_000_000, &|percent| percent < 50).is_err());
        assert_eq!(std::fs::metadata(&path).unwrap().len(), size, "stopping keeps the recording");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        fit(&path, 5_000_000, &|_| true).unwrap();
        let size = std::fs::metadata(&path).unwrap().len();
        assert!((2_000_000..5_300_000).contains(&size), "{size}");
        let decoder = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(File::open(&path).unwrap())).unwrap();
        let (mut time, mut end) = (0, image::Rgba([0; 4]));
        for frame in decoder.into_frames() {
            let frame = frame.unwrap();
            time += frame.delay().numer_denom_ms().0;
            let (w, h) = frame.buffer().dimensions();
            end = *frame.buffer().get_pixel(w / 2, h / 2);
        }
        let off = end.0.iter().zip([0, 0xaa, 0x44, 255u8]).map(|(a, b)| a.abs_diff(b)).max();
        assert!(off <= Some(15), "the end is never left out: {end:?}");
        assert!((20_300..20_700).contains(&time), "{time}");
    }

    #[test]
    fn repetitions_are_written_so_that_every_program_can_read_them() {
        let palette: Vec<u8> = (0..=255u8).flat_map(|i| [i, i, i]).collect();
        let mut random = 9u32;
        for (count, colors) in [(1, 4), (2, 4), (3_000, 4), (5_000, 17), (70_000, 256), (300_000, 250), (65_536, 2)] {
            let mut pixels: Vec<u8> = (0..count)
                .map(|i| {
                    random = random.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    if i / 700 % 3 == 0 { (i / 50 % colors) as u8 } else { (random >> 16) as u8 % colors.min(255) as u8 }
                })
                .collect();
            for tolerance in [0, 900] {
                let before = pixels.clone();
                let data = compress(&mut pixels, &palette[..colors.max(4) * 3], 3, tolerance);
                assert!(tolerance > 0 || before == pixels);
                let mut file = Vec::new();
                let mut gif = Encoder::new(&mut file, count as u16, 1, &palette).unwrap();
                let wide = count <= u16::MAX as usize;
                if wide {
                    let frame = Frame { width: count as u16, height: 1, buffer: Cow::Owned(data), ..Default::default() };
                    gif.write_lzw_pre_encoded_frame(&frame).unwrap();
                    drop(gif);
                    let mut options = gif::DecodeOptions::new();
                    options.set_color_output(gif::ColorOutput::Indexed);
                    let mut back = options.read_info(&file[..]).unwrap();
                    assert!(back.read_next_frame().unwrap().unwrap().buffer[..] == pixels[..], "{count} {colors} {tolerance}");
                }
            }
        }
    }
}
