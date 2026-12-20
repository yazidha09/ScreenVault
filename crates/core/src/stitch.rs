//! Joins pictures of a page taken while it scrolls into one long picture.
//!
//! How far the page moved is found by looking for the same rows of pixels at another height. This is
//! done in narrow columns that vote, so headers that stay in place, sidebars, scroll bars and moving
//! pictures are simply outvoted.

use std::collections::HashMap;

/// Share of the height, from the top, that is never taken from later pictures. Headers that stay in
/// place are in there; they remain once, at the top of the result.
const SEAM: f32 = 0.35;
/// Most that a page may move between two pictures and still be recognised reliably.
pub const FARTHEST: f32 = 0.8;
/// Fewer matching rows than this could be a coincidence.
const FEW: u32 = 10;

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Step {
    /// The page did not move.
    Same,
    /// It moved up by this many pixels.
    Moved(usize),
    /// The picture has nothing recognisable in common with the one before.
    Lost,
}

pub struct Stitcher {
    width: usize,
    /// Height of each picture.
    height: usize,
    /// Everything so far, as `0x00RRGGBB`.
    pixels: Vec<u32>,
    /// Row in `pixels` where the latest picture starts.
    at: usize,
    last: Vec<u32>,
}

impl Stitcher {
    pub fn new(first: Vec<u32>, width: usize) -> Self {
        let height = first.len() / width.max(1);
        Self { width, height, pixels: first.clone(), at: 0, last: first }
    }

    pub fn height(&self) -> usize {
        self.pixels.len() / self.width.max(1)
    }

    pub fn last(&self) -> &[u32] {
        &self.last
    }

    pub fn add(&mut self, picture: Vec<u32>) -> Step {
        debug_assert_eq!(picture.len(), self.last.len());
        let step = movement(&self.last, &picture, self.width);
        match step {
            Step::Moved(by) => {
                self.at += by;
                // Taking over from the middle of the picture replaces buttons that float at the
                // bottom edge; they remain once, at the end of the result.
                let seam = ((self.height as f32 * SEAM) as usize).min(self.height - by);
                self.pixels.truncate((self.at + seam) * self.width);
                self.pixels.extend_from_slice(&picture[seam * self.width..]);
                self.last = picture;
            }
            Step::Same => self.last = picture,
            Step::Lost => {}
        }
        step
    }

    /// The whole page as RGBA, with its width and height.
    pub fn finish(self) -> (Vec<u8>, u32, u32) {
        let rgba = self.pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]).collect();
        (rgba, self.width as u32, (self.pixels.len() / self.width.max(1)) as u32)
    }
}

/// How far the content of `b` has moved up compared with `a`.
pub fn movement(a: &[u32], b: &[u32], width: usize) -> Step {
    let height = a.len() / width.max(1);
    if height < 16 || width < 16 {
        return Step::Lost;
    }
    let different = a.iter().zip(b).filter(|(x, y)| x != y).count();
    if different * 2_000 < a.len() {
        return Step::Same; // at most a blinking cursor
    }
    let columns = (width / 48).clamp(6, 40);
    let farthest = (height as f32 * FARTHEST) as usize;
    let mut votes = vec![0u32; height];
    for c in 0..columns {
        let (left, right) = (c * width / columns, (c + 1) * width / columns);
        let rows = |picture: &[u32]| -> HashMap<u64, Option<usize>> {
            let mut found = HashMap::with_capacity(height);
            for y in 0..height {
                let row = &picture[y * width + left..y * width + right];
                // Plain rows look the same everywhere and say nothing.
                if row.iter().all(|p| *p == row[0]) {
                    continue;
                }
                let hash = row.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, p| (h ^ *p as u64).wrapping_mul(0x100_0000_01b3).rotate_left(17));
                found.entry(hash).and_modify(|y| *y = None).or_insert(Some(y));
            }
            found
        };
        let (before, after) = (rows(a), rows(b));
        for (hash, y) in after {
            if let (Some(new), Some(Some(old))) = (y, before.get(&hash)) {
                if *old >= new {
                    votes[old - new] += 1;
                }
            }
        }
    }
    let best = (1..=farthest).max_by_key(|d| votes[*d]).unwrap_or(1);
    let second = (1..=farthest).filter(|d| d.abs_diff(best) > 2).map(|d| votes[d]).max().unwrap_or(0);
    if votes[best] >= FEW && votes[best] >= second * 2 {
        return Step::Moved(best);
    }
    match shading(a, b, width, height, farthest) {
        Some(d) => Step::Moved(d),
        // What stands still agrees exactly, so a page that does not move is full of agreement.
        None if votes[0] >= FEW && different * 12 < a.len() => Step::Same,
        None => Step::Lost,
    }
}

/// For programs that draw text anew at every position, so that no two rows are exactly equal:
/// compares the brightness of rows instead.
fn shading(a: &[u32], b: &[u32], width: usize, height: usize, farthest: usize) -> Option<usize> {
    const COLUMNS: usize = 24;
    let profile = |picture: &[u32]| -> Vec<[f32; COLUMNS]> {
        let mut rows: Vec<[f32; COLUMNS]> = picture
            .chunks_exact(width)
            .map(|row| {
                let mut out = [0f32; COLUMNS];
                for (c, o) in out.iter_mut().enumerate() {
                    let part = &row[c * width / COLUMNS..(c + 1) * width / COLUMNS];
                    let sum: u32 = part.iter().map(|p| (p >> 16 & 255) * 2 + (p >> 8 & 255) * 5 + (p & 255)).sum();
                    *o = sum as f32 / (8 * part.len()) as f32;
                }
                out
            })
            .collect();
        // Differences between neighbouring rows: edges count, large even areas do not.
        for y in (1..rows.len()).rev() {
            for c in 0..COLUMNS {
                rows[y][c] -= rows[y - 1][c];
            }
        }
        rows[0] = [0.0; COLUMNS];
        rows
    };
    let (pa, pb) = (profile(a), profile(b));
    // Rows and columns that have not changed belong to something fixed.
    let moving: Vec<usize> = (0..COLUMNS)
        .filter(|c| (0..height).map(|y| (pa[y][*c] - pb[y][*c]).abs()).sum::<f32>() > height as f32 * 0.4)
        .collect();
    if moving.is_empty() {
        return None;
    }
    // 0: the same content, 1: nothing in common. Relative to how much there is to compare, or else
    // blank areas would agree best of all.
    let cost = |d: usize| -> f32 {
        let from = ((height as f32 * SEAM) as usize).min((height - d) / 4);
        let (mut off, mut all) = (0.0, height as f32 * 0.2);
        for y in from..height - d {
            for c in &moving {
                let (x, y) = (pa[y + d][*c], pb[y][*c]);
                off += (x - y).abs();
                all += x.abs().max(y.abs());
            }
        }
        if all < height as f32 * 0.6 { 1.0 } else { off / all }
    };
    let costs: Vec<f32> = (0..=farthest).map(cost).collect();
    let best = (1..=farthest).min_by(|x, y| costs[*x].total_cmp(&costs[*y]))?;
    let second = (1..=farthest).filter(|d| d.abs_diff(best) > 3).map(|d| costs[d]).fold(f32::MAX, f32::min);
    (costs[best] < second * 0.5 && costs[best] < costs[0] * 0.5).then_some(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 400;
    const H: usize = 300;

    fn noise(x: usize, y: usize) -> u32 {
        let mut v = (x as u32).wrapping_mul(374_761_393) ^ (y as u32).wrapping_mul(668_265_263);
        v = (v ^ v >> 13).wrapping_mul(1_274_126_177);
        v ^ v >> 16
    }

    /// Lines of text-like marks with blank space between, as on most pages.
    fn page(height: usize) -> Vec<u32> {
        let ink = |x: usize, y: usize| {
            let line = y / 20;
            let length = 60 + noise(line, 1) as usize % 300;
            y % 20 < 11 && x > 20 && x < length && noise(x / 3, line * 20 + y % 20 / 2).is_multiple_of(3)
        };
        (0..height).flat_map(|y| (0..W).map(move |x| if ink(x, y) { 0x202020 } else { 0xf8f8f8 })).collect()
    }

    /// What a window shows of `page` at a scroll position, with fixed parts drawn over it.
    fn view(page: &[u32], at: usize, extras: bool) -> Vec<u32> {
        let mut v = page[at * W..(at + H) * W].to_vec();
        if extras {
            for y in 0..H {
                for x in 0..W {
                    let p = &mut v[y * W + x];
                    if y < 40 {
                        *p = 0x3355aa + (x / 9 % 2) as u32 * 0x111111; // header
                    } else if y > 250 && y < 280 && x > 340 && x < 380 {
                        *p = 0xee5500; // floating button
                    } else if x >= 392 {
                        *p = if y / 10 == at / 10 { 0x666666 } else { 0xcccccc }; // scroll bar
                    }
                }
            }
        }
        v
    }

    fn joined(steps: &[usize], extras: bool) -> (Vec<u32>, Vec<u32>) {
        let page = page(2_000);
        let mut s = Stitcher::new(view(&page, 0, extras), W);
        let mut at = 0;
        for by in steps {
            at += by;
            assert_eq!(s.add(view(&page, at, extras)), if *by == 0 { Step::Same } else { Step::Moved(*by) });
        }
        (s.pixels, page[..(at + H) * W].to_vec())
    }

    #[test]
    fn a_plain_page_is_restored_exactly() {
        let (got, expected) = joined(&[120, 117, 0, 200, 33, 1, 240], false);
        assert!(got == expected);
    }

    #[test]
    fn fixed_parts_appear_only_once() {
        let (got, page) = joined(&[120, 110, 130, 90], true);
        assert_eq!(got.len(), page.len());
        let rows = got.len() / W;
        let has = |color: u32| (0..rows).filter(|y| got[y * W..(y + 1) * W].contains(&color)).count();
        assert_eq!((has(0x3355aa), has(0xee5500)), (40, 29));
        // Everything else is the page itself.
        let content = |v: &[u32]| (60..rows - 60).map(|y| v[y * W..y * W + 330].to_vec()).collect::<Vec<_>>();
        assert!(content(&got) == content(&page));
    }

    #[test]
    fn text_drawn_anew_is_still_recognised() {
        let page = page(1_000);
        let speckle = |v: Vec<u32>, seed: usize| -> Vec<u32> {
            v.iter().enumerate().map(|(i, p)| p ^ (noise(i, seed) & 0x030303)).collect()
        };
        let (a, b) = (speckle(view(&page, 100, false), 1), speckle(view(&page, 233, false), 2));
        assert_eq!(movement(&a, &b, W), Step::Moved(133));
    }

    #[test]
    fn unrelated_and_empty_pictures_are_not_joined() {
        let (p, other) = (page(1_000), page(1_900));
        assert_eq!(movement(&view(&p, 0, false), &view(&other, 1_500, false), W), Step::Lost);
        let blank = vec![0xffffffu32; W * H];
        assert_eq!(movement(&blank, &blank, W), Step::Same);
        assert_eq!(movement(&view(&p, 0, false), &blank, W), Step::Lost);
    }
}
