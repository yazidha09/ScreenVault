//! Records what the computer plays, and the microphone only when the user has turned that on.

use screenvault_core::video::{SOUND_CHANNELS, SOUND_RATE};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::Result;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};

/// Windows delivers nothing while nothing plays. Silence is added once this much is missing.
const GAP: u64 = SOUND_RATE as u64 / 8;

/// Where the sound comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// What the computer plays.
    Computer,
    /// The microphone chosen in Windows.
    Microphone,
}

/// Calls `deliver` with samples and their position since `start`, without gaps, until `stop` is set.
/// Returns once the last ones have been delivered. Fails if there is no such device, or Windows does not
/// allow it.
pub fn record(source: Source, start: Instant, stop: Arc<AtomicBool>, deliver: impl FnMut(Vec<i16>, u64)) -> Result<()> {
    // SAFETY: balanced on this thread, with everything created in between already released.
    unsafe {
        let ready = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let result = listen(source, start, stop, deliver);
        if ready {
            CoUninitialize();
        }
        result
    }
}

fn listen(source: Source, start: Instant, stop: Arc<AtomicBool>, mut deliver: impl FnMut(Vec<i16>, u64)) -> Result<()> {
    let channels = SOUND_CHANNELS as usize;
    // SAFETY: COM calls on objects created here. The buffer is read within the length it came with
    // and given back before the next one is requested.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let flow = if source == Source::Computer { eRender } else { eCapture };
        let client: IAudioClient = devices.GetDefaultAudioEndpoint(flow, eConsole)?.Activate(CLSCTX_ALL, None)?;
        let block = (SOUND_CHANNELS * 2) as u16;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: SOUND_CHANNELS as u16,
            nSamplesPerSec: SOUND_RATE,
            nAvgBytesPerSec: SOUND_RATE * block as u32,
            nBlockAlign: block,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if source == Source::Computer {
            flags |= AUDCLNT_STREAMFLAGS_LOOPBACK; // what goes to the speakers, not a microphone
        }
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 10_000_000, 0, &format, None)?;
        let capture: IAudioCaptureClient = client.GetService()?;
        client.Start()?;

        let elapsed = || start.elapsed().as_micros() as u64 * SOUND_RATE as u64 / 1_000_000;
        let mut written = 0u64;
        loop {
            let last_round = stop.load(Relaxed);
            while capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut state) = (std::ptr::null_mut(), 0u32, 0u32);
                capture.GetBuffer(&mut data, &mut frames, &mut state, None, None)?;
                let count = frames as usize * channels;
                let silent = state & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null();
                let samples = match silent {
                    true => vec![0; count],
                    false => std::slice::from_raw_parts(data.cast::<i16>(), count).to_vec(),
                };
                capture.ReleaseBuffer(frames)?;
                // This packet has just ended, so it began `frames` ago.
                let began = elapsed().saturating_sub(frames as u64);
                if began > written + GAP {
                    deliver(vec![0; (began - written) as usize * channels], written);
                    written = began;
                }
                deliver(samples, written);
                written += frames as u64;
            }
            let now = elapsed();
            if now > written + 2 * GAP || last_round && now > written {
                let missing = now - written - if last_round { 0 } else { GAP };
                deliver(vec![0; missing as usize * channels], written);
                written += missing;
            }
            if last_round {
                return client.Stop();
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }
}

/// Puts two sources together as they arrive, the computer's sound and the microphone. Each arrives
/// without gaps from the start, so only how much of each has come matters.
pub struct Mixer {
    pending: [std::collections::VecDeque<i16>; 2],
    ended: [bool; 2],
    /// Frames passed on so far.
    sent: u64,
}

impl Mixer {
    /// For `count` sources, 1 or 2.
    pub fn new(count: usize) -> Self {
        Self { pending: Default::default(), ended: [false, count < 2], sent: 0 }
    }

    /// Adds samples of source `i`. Returns what can be passed on, with its position in frames.
    pub fn add(&mut self, i: usize, samples: &[i16]) -> Option<(Vec<i16>, u64)> {
        self.pending[i].extend(samples);
        self.take()
    }

    /// Source `i` has ended, or never started: from now on it counts as silence.
    pub fn end(&mut self, i: usize) -> Option<(Vec<i16>, u64)> {
        self.ended[i] = true;
        self.take()
    }

    fn take(&mut self) -> Option<(Vec<i16>, u64)> {
        let [a, b] = [self.pending[0].len(), self.pending[1].len()];
        // What has come from both, or from one if the other is silent for good.
        let ready = match self.ended {
            [false, false] => a.min(b),
            [true, false] => b,
            [false, true] => a,
            [true, true] => a.max(b),
        };
        if ready == 0 {
            return None;
        }
        let mixed = (0..ready)
            .map(|_| {
                let sum = self.pending[0].pop_front().unwrap_or(0) as i32 + self.pending[1].pop_front().unwrap_or(0) as i32;
                sum.clamp(i16::MIN as i32, i16::MAX as i32) as i16
            })
            .collect();
        let at = self.sent;
        self.sent += (ready / SOUND_CHANNELS as usize) as u64;
        Some((mixed, at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_sources_become_one_without_losing_or_repeating_anything() {
        let mut m = Mixer::new(2);
        assert_eq!(m.add(0, &[100, 100, 200, 200]), None, "waits for the other one");
        assert_eq!(m.add(1, &[1, 1]), Some((vec![101, 101], 0)));
        assert_eq!(m.add(1, &[2, 2, 3, 3]), Some((vec![202, 202], 1)));
        // Loud plus loud stays within what a sample can hold.
        assert_eq!(m.add(0, &[i16::MAX, i16::MIN]), Some((vec![i16::MAX, i16::MIN + 3], 2)));
        // The microphone stops, or could not be opened: the rest goes on alone.
        assert_eq!(m.end(1), None);
        assert_eq!(m.add(0, &[7, 7]), Some((vec![7, 7], 3)));
    }

    #[test]
    fn one_source_passes_straight_through() {
        let mut m = Mixer::new(1);
        assert_eq!(m.add(0, &[5, 6, 7, 8]), Some((vec![5, 6, 7, 8], 0)));
        assert_eq!(m.add(0, &[9, 9]), Some((vec![9, 9], 2)));
        assert_eq!(m.end(0), None);
    }

    #[test]
    fn what_is_left_at_the_end_is_not_lost() {
        let mut m = Mixer::new(2);
        m.add(0, &[1, 1, 1, 1]);
        m.add(1, &[2, 2]);
        assert_eq!(m.end(0), None, "nothing more has come from the microphone yet");
        assert_eq!(m.end(1), Some((vec![1, 1], 1)));
    }
}
