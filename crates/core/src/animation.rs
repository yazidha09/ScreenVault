//! Writes animated GIFs. Only what changed since the previous picture is stored, which keeps
//! recordings of screens small and sharp.

use crate::error::{Error, Result};
use gif::{DisposalMethod, Encoder, Frame, Repeat};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

/// Marks pixels that stay as they were.
const UNCHANGED: u8 = 255;
/// Bytes a second may take on average, and how far a burst may exceed that. Recordings full of movement
/// get fewer pictures instead of hundreds of megabytes, which nobody could send or even open.
const PER_SECOND: u64 = 1_000_000;
const BURST: u64 = 4_000_000;
/// A pixel whose colour differs less than this from what is shown stays as it is: videos and gradients
/// flicker that much all the time, and nobody sees it.
const INVISIBLE: u32 = 5;

/// Counts what is written.
struct Counted(BufWriter<File>, u64);

impl std::io::Write for Counted {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let n = self.0.write(data)?;
        self.1 += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

pub struct GifWriter {
    out: Encoder<Counted>,
    width: usize,
    /// What a viewer sees at this point, in the colours of the file.
    shown: Vec<u32>,
    /// The latest picture, written once it is known how long it stays.
    waiting: Option<(Vec<u32>, u64)>,
    /// The latest picture that was left out. It is only needed if it turns out to be the last one.
    left_out: Option<(Vec<u32>, u64)>,
    /// Where the file is in time, in hundredths of a second: GIFs know nothing finer.
    written_until: u64,
}

fn failed(e: gif::EncodingError) -> Error {
    Error::Invalid(format!("The GIF could not be written: {e}"))
}

impl GifWriter {
    pub fn create(path: &Path, width: u16, height: u16) -> Result<Self> {
        let mut out = Encoder::new(Counted(BufWriter::new(File::create(path)?), 0), width, height, &[]).map_err(failed)?;
        out.set_repeat(Repeat::Infinite).map_err(failed)?;
        Ok(Self { out, width: width as usize, shown: Vec::new(), waiting: None, left_out: None, written_until: 0 })
    }

    /// Adds a picture (`0x00RRGGBB`) that appears at `time` ms.
    pub fn add(&mut self, pixels: &[u32], time: u64) -> Result<()> {
        if self.waiting.as_ref().is_some_and(|(p, _)| p == pixels) {
            self.left_out = None; // back to what is shown
            return Ok(());
        }
        if self.out.get_ref().1 > BURST + time * PER_SECOND / 1000 {
            self.left_out = Some((pixels.to_vec(), time));
            return Ok(());
        }
        self.left_out = None;
        self.write_waiting(time)?;
        self.waiting = Some((pixels.to_vec(), time));
        Ok(())
    }

    pub fn finish(mut self, time: u64) -> Result<()> {
        if let Some((pixels, since)) = self.left_out.take() {
            self.write_waiting(since)?;
            self.waiting = Some((pixels, since));
        }
        self.write_waiting(time.max(self.written_until * 10 + 100))
    }

    fn write_waiting(&mut self, until: u64) -> Result<()> {
        let Some((mut pixels, _)) = self.waiting.take() else { return Ok(()) };
        if self.shown.len() == pixels.len() {
            for (new, old) in pixels.iter_mut().zip(&self.shown) {
                if similar(*new, *old) {
                    *new = *old;
                }
            }
        }
        let until = (until / 10).max(self.written_until + 2); // viewers slow down anything shorter
        let delay = (until - self.written_until).min(u16::MAX as u64) as u16;
        self.written_until = until;
        let (left, top, w, h) = changed_area(&self.shown, &pixels, self.width);
        let (palette, buffer) = reduce(&self.shown, &pixels, self.width, (left, top, w, h));
        self.shown.resize(pixels.len(), 0);
        for (i, index) in buffer.iter().enumerate().filter(|b| *b.1 != UNCHANGED) {
            let c = &palette[*index as usize * 3..][..3];
            self.shown[(top + i / w) * self.width + left + i % w] = (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
        }
        let frame = Frame {
            delay,
            dispose: DisposalMethod::Keep,
            transparent: Some(UNCHANGED),
            left: left as u16,
            top: top as u16,
            width: w as u16,
            height: h as u16,
            palette: Some(palette),
            buffer: Cow::Owned(buffer),
            ..Default::default()
        };
        self.out.write_frame(&frame).map_err(failed)
    }
}

fn similar(a: u32, b: u32) -> bool {
    let off = |shift: u32| (a >> shift & 255).abs_diff(b >> shift & 255);
    off(0) <= INVISIBLE && off(8) <= INVISIBLE && off(16) <= INVISIBLE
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

/// Chooses up to 255 colours for the changed pixels and expresses them in those colours.
fn reduce(old: &[u32], new: &[u32], width: usize, area: (usize, usize, usize, usize)) -> (Vec<u8>, Vec<u8>) {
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
            if exact.len() > UNCHANGED as usize {
                break;
            }
            previous = (c, index);
        }
        buffer.push(previous.1);
    }
    if exact.len() <= UNCHANGED as usize {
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
    while groups.len() < UNCHANGED as usize {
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
        assert!(size < 27_000_000, "{size}");
        let decoder = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(File::open(&path).unwrap())).unwrap();
        let (mut time, mut end) = (0, image::Rgba([0; 4]));
        for frame in decoder.into_frames() {
            let frame = frame.unwrap();
            time += frame.delay().numer_denom_ms().0;
            end = *frame.buffer().get_pixel(300, 200);
        }
        assert_eq!(end.0, [0, 0xaa, 0x44, 255], "the end is never left out");
        assert!((20_300..20_700).contains(&time), "{time}");
    }
}
