//! Scrolling through a window and joining everything it shows into one long picture.

use crate::snip::screen::Screen;
use crate::snip::{HudButton, Rect};
use screenvault_core::stitch::{Step, Stitcher, FARTHEST};
use screenvault_core::{Error, Result};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos, WHEEL_DELTA};

/// Share of the area to move by in one step: far enough to be quick, near enough to be certain.
const STRIDE: f32 = 0.58;
const _: () = assert!(STRIDE < FARTHEST);
/// Longest that a page may take to come to rest.
const SETTLE: Duration = Duration::from_millis(900);
/// Time to load more at what may be the end.
const LOADING: Duration = Duration::from_millis(1_100);
/// Beyond this, programs have trouble opening the picture.
const TALLEST: usize = 30_000;
const MOST_PIXELS: usize = 60_000_000;

pub struct Long {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Why it ended before the page did, if so.
    pub note: Option<&'static str>,
}

/// Scrolls `area` until its end or until a button arrives. `None` if it was cancelled. `tick` is
/// called with the height so far.
pub fn capture(area: Rect, buttons: &Receiver<HudButton>, tick: &dyn Fn(usize)) -> Result<Option<Long>> {
    let failed = |e: windows::core::Error| Error::Invalid(format!("The screen could not be read: {}", e.message()));
    let (width, height) = (area.width() as usize, area.height() as usize);
    if width < 60 || height < 100 {
        return Err(Error::Invalid("Select a larger area to scroll through.".into()));
    }
    let mut screen = Screen::open(area).map_err(failed)?;
    // Taken before the pointer moves there, as things light up under it.
    let mut page = Stitcher::new(screen.pixels().to_vec(), width);
    let mut hand = Hand::over(&area);
    let tallest = TALLEST.min(MOST_PIXELS / width);

    let mut notches = 1;
    let (mut still, mut lost) = (0, 0);
    let mut note = None;
    tick(height);
    let keep = loop {
        match pressed(buttons) {
            Some(HudButton::Done) => break true,
            Some(HudButton::Cancel) => break false,
            Some(HudButton::Undo) | None => {}
        }
        if !hand.wheel(notches) {
            // The user has taken the mouse, perhaps to reach a button.
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        settle(&mut screen, if still > 0 { LOADING } else { SETTLE }, still > 0).map_err(failed)?;
        match page.add(screen.pixels().to_vec()) {
            Step::Moved(by) => {
                (still, lost) = (0, 0);
                let per_notch = by as f32 / notches as f32;
                notches = ((height as f32 * STRIDE / per_notch) as i32).clamp(1, notches * 3);
                tick(page.height());
                if page.height() >= tallest {
                    note = Some("It stopped at the greatest length a picture can have.");
                    break true;
                }
            }
            Step::Same => {
                still += 1;
                if still == 2 {
                    break true;
                }
            }
            Step::Lost => {
                lost += 1;
                if lost == 3 {
                    note = Some("It stopped where the page could not be followed any more.");
                    break true;
                }
                // Too far, or the page was still moving: go back and take a smaller step.
                hand.wheel(-notches);
                settle(&mut screen, SETTLE, false).map_err(failed)?;
                notches = (notches / 2).max(1);
            }
        }
    };
    hand.rest();
    if !keep {
        return Ok(None);
    }
    if page.height() == height {
        note = Some(match lost {
            0 => "This area did not scroll, so only what was visible was saved.",
            _ => "The page could not be followed. Try selecting only the part that moves.",
        });
    }
    let (rgba, width, height) = page.finish();
    Ok(Some(Long { rgba, width, height, note }))
}

/// Waits until the area has stopped changing. `must_move`: standing still is not enough.
fn settle(screen: &mut Screen, longest: Duration, must_move: bool) -> windows::core::Result<()> {
    const QUIET: Duration = Duration::from_millis(90);
    let start = Instant::now();
    let (mut moved, mut last_change) = (false, start);
    while start.elapsed() < longest {
        std::thread::sleep(Duration::from_millis(12));
        if screen.update()? {
            (moved, last_change) = (true, Instant::now());
        }
        // Programs take a moment to react to the wheel at all.
        let quiet = if moved { QUIET } else { QUIET * 3 };
        if last_change.elapsed() >= quiet && (moved || !must_move) {
            break;
        }
    }
    Ok(())
}

/// A button of the panel, or Esc, which works without aiming.
fn pressed(buttons: &Receiver<HudButton>) -> Option<HudButton> {
    match buttons.try_recv() {
        Ok(b) => Some(b),
        Err(TryRecvError::Disconnected) => Some(HudButton::Cancel),
        Err(TryRecvError::Empty) => {
            // SAFETY: plain query of the keyboard.
            let state = unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) };
            (state < 0).then_some(HudButton::Cancel)
        }
    }
}

/// Turns the mouse wheel over the area, and steps aside while the user moves the mouse.
struct Hand {
    home: POINT,
    /// Where the pointer was before.
    origin: POINT,
    seen: POINT,
    moved_at: Option<Instant>,
}

impl Hand {
    fn over(area: &Rect) -> Self {
        // In the part that is never taken from later pictures, see `Stitcher::add`.
        let home = POINT { x: area.left + area.width() / 2, y: area.top + area.height() * 3 / 10 };
        let origin = Self::position();
        // SAFETY: moves the pointer.
        let _ = unsafe { SetCursorPos(home.x, home.y) };
        Self { home, origin, seen: home, moved_at: None }
    }

    fn position() -> POINT {
        let mut p = POINT::default();
        // SAFETY: plain query.
        let _ = unsafe { GetCursorPos(&mut p) };
        p
    }

    /// Scrolls down, or up if negative. False if the user is moving the mouse right now.
    fn wheel(&mut self, notches: i32) -> bool {
        let now = Self::position();
        if (now.x - self.seen.x).abs() + (now.y - self.seen.y).abs() > 3 {
            (self.seen, self.moved_at) = (now, Some(Instant::now()));
        }
        if self.moved_at.is_some_and(|t| t.elapsed() < Duration::from_millis(1_200)) {
            return false;
        }
        self.moved_at = None;
        let turn = MOUSEINPUT { mouseData: (-notches * WHEEL_DELTA as i32) as u32, dwFlags: MOUSEEVENTF_WHEEL, ..Default::default() };
        let input = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: turn } };
        // SAFETY: moves the pointer and sends one complete wheel event.
        unsafe {
            if now != self.home {
                let _ = SetCursorPos(self.home.x, self.home.y);
                self.seen = self.home;
                std::thread::sleep(Duration::from_millis(15));
            }
            SendInput(&[input], size_of::<INPUT>() as i32);
        }
        true
    }

    fn rest(&self) {
        if Self::position() == self.home {
            // SAFETY: puts the pointer back.
            let _ = unsafe { SetCursorPos(self.origin.x, self.origin.y) };
        }
    }
}
