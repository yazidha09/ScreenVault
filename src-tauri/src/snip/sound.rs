//! Records what the computer plays. Microphones are never opened.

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

/// Calls `deliver` with samples and their position since `start`, without gaps, until `stop` is set.
/// Returns once the last ones have been delivered. Fails if there is no sound device.
pub fn record(start: Instant, stop: Arc<AtomicBool>, deliver: impl FnMut(Vec<i16>, u64)) -> Result<()> {
    // SAFETY: balanced on this thread, with everything created in between already released.
    unsafe {
        let ready = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let result = listen(start, stop, deliver);
        if ready {
            CoUninitialize();
        }
        result
    }
}

fn listen(start: Instant, stop: Arc<AtomicBool>, mut deliver: impl FnMut(Vec<i16>, u64)) -> Result<()> {
    let channels = SOUND_CHANNELS as usize;
    // SAFETY: COM calls on objects created here. The buffer is read within the length it came with
    // and given back before the next one is requested.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let client: IAudioClient = devices.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)?;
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
        let flags =
            AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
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
