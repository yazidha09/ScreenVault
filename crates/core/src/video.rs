//! Writing screen recordings as MP4 and reading a picture out of them, with the codecs built into
//! Windows. Uses the graphics card's encoder where there is one.

/// Format of recorded sound: 48 kHz, stereo, 16 bit.
pub const SOUND_RATE: u32 = 48_000;
pub const SOUND_CHANNELS: u32 = 2;

pub use platform::{first_picture, trim, VideoWriter};

#[cfg(windows)]
mod platform {
    use super::*;
    use crate::error::{invalid, Error, Result};
    use crate::settings::VideoQuality;
    use image::DynamicImage;
    use std::path::Path;
    use std::sync::OnceLock;
    use windows::core::{GUID, HSTRING};
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::CoIncrementMTAUsage;

    /// 100 ns, the unit of time in Media Foundation, per ms.
    const MS: i64 = 10_000;

    fn failed(e: windows::core::Error) -> Error {
        Error::Invalid(format!("Windows could not process the video: {}", e.message()))
    }

    /// Starts the media system, once for the whole program: every start and stop leaves something behind
    /// in Windows and in the graphics driver.
    fn start() -> Result<()> {
        static STARTED: OnceLock<std::result::Result<(), String>> = OnceLock::new();
        let started = STARTED.get_or_init(|| {
            // SAFETY: neither has a precondition. The first lets every thread use COM without setup.
            unsafe { CoIncrementMTAUsage().and_then(|_| MFStartup(MF_VERSION, MFSTARTUP_LITE)) }.map_err(|e| e.message())
        });
        started.clone().map_err(|e| Error::Invalid(format!("Windows could not process the video: {e}")))
    }

    fn pair(high: u32, low: u32) -> u64 {
        (high as u64) << 32 | low as u64
    }

    fn media_type(major: &GUID, sub: &GUID) -> windows::core::Result<IMFMediaType> {
        // SAFETY: creates and fills a fresh object.
        unsafe {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, major)?;
            t.SetGUID(&MF_MT_SUBTYPE, sub)?;
            Ok(t)
        }
    }

    pub struct VideoWriter {
        writer: IMFSinkWriter,
        video: u32,
        sound: Option<u32>,
        width: usize,
        height: usize,
        /// The latest picture as the encoder wants it, and when it appears. Written once it is known
        /// how long it stays.
        waiting: Option<(IMFMediaBuffer, i64)>,
        finished: bool,
    }

    /// Bits a second. 1080p at 30 pictures a second gets about 3, 6 or 12 Mbit/s.
    fn bit_rate(w: u32, h: u32, fps: u32, quality: VideoQuality) -> u32 {
        let hundredths = match quality {
            VideoQuality::Small => 5,
            VideoQuality::Normal => 10,
            VideoQuality::High => 20,
        };
        (w as u64 * h as u64 * fps as u64 * hundredths / 100).clamp(100_000 * hundredths, 40_000_000) as u32
    }

    impl VideoWriter {
        /// `width` and `height` must be even.
        pub fn create(path: &Path, width: u32, height: u32, fps: u32, quality: VideoQuality, with_sound: bool) -> Result<Self> {
            if width < 2 || height < 2 || width % 2 + height % 2 > 0 {
                return invalid("This area is too small to record.");
            }
            start()?;
            // Encoders differ in the sizes they accept. Without the graphics card everything works.
            let rate = bit_rate(width, height, fps, quality);
            Self::open(path, (width, height), fps, rate, with_sound, true)
                .or_else(|_| Self::open(path, (width, height), fps, rate, with_sound, false))
                .map_err(failed)
        }

        fn open(
            path: &Path,
            (w, h): (u32, u32),
            fps: u32,
            rate: u32,
            with_sound: bool,
            hardware: bool,
        ) -> windows::core::Result<Self> {
            // SAFETY: COM calls on objects created here, with attributes of the documented types.
            unsafe {
                let mut options = None;
                MFCreateAttributes(&mut options, 3)?;
                let options = options.ok_or_else(windows::core::Error::empty)?;
                options.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, hardware as u32)?;
                // Otherwise it waits for sound and pictures to keep pace, which they need not do here.
                options.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
                options.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
                let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, &options)?;

                let describe = |t: &IMFMediaType| -> windows::core::Result<()> {
                    t.SetUINT64(&MF_MT_FRAME_SIZE, pair(w, h))?;
                    t.SetUINT64(&MF_MT_FRAME_RATE, pair(fps, 1))?;
                    t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
                    t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                    t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
                    t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
                    t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
                    t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)
                };
                let out = media_type(&MFMediaType_Video, &MFVideoFormat_H264)?;
                describe(&out)?;
                out.SetUINT32(&MF_MT_AVG_BITRATE, rate)?;
                out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
                let video = writer.AddStream(&out)?;
                let input = media_type(&MFMediaType_Video, &MFVideoFormat_NV12)?;
                describe(&input)?;
                input.SetUINT32(&MF_MT_DEFAULT_STRIDE, w)?;
                writer.SetInputMediaType(video, &input, None)?;

                let mut sound = None;
                if with_sound {
                    let format = |sub: &GUID, bytes_per_second: u32| -> windows::core::Result<IMFMediaType> {
                        let t = media_type(&MFMediaType_Audio, sub)?;
                        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, SOUND_RATE)?;
                        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, SOUND_CHANNELS)?;
                        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                        t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes_per_second)?;
                        Ok(t)
                    };
                    let stream = writer.AddStream(&format(&MFAudioFormat_AAC, 20_000)?)?;
                    let pcm = format(&MFAudioFormat_PCM, SOUND_RATE * SOUND_CHANNELS * 2)?;
                    pcm.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, SOUND_CHANNELS * 2)?;
                    writer.SetInputMediaType(stream, &pcm, None)?;
                    sound = Some(stream);
                }
                writer.BeginWriting()?;
                Ok(Self { writer, video, sound, width: w as usize, height: h as usize, waiting: None, finished: false })
            }
        }

        /// Adds a picture (`0x00RRGGBB`) that appears at `time` ms.
        pub fn add(&mut self, pixels: &[u32], time: u64) -> Result<()> {
            self.write_waiting(time as i64 * MS)?;
            let size = self.width * self.height * 3 / 2;
            let buffer = fill(size, |bytes| to_nv12(pixels, self.width, self.height, bytes)).map_err(failed)?;
            self.waiting = Some((buffer, time as i64 * MS));
            Ok(())
        }

        /// Adds interleaved samples, `at` being the position of the first one since the start.
        pub fn add_sound(&mut self, samples: &[i16], at: u64) -> Result<()> {
            let (Some(stream), false) = (self.sound, samples.is_empty()) else { return Ok(()) };
            let buffer = fill(samples.len() * 2, |bytes| {
                for (b, s) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(samples) {
                    *b = s.to_le_bytes();
                }
            });
            let time = |n: u64| (n * 10_000_000 / SOUND_RATE as u64) as i64;
            let count = samples.len() as u64 / SOUND_CHANNELS as u64;
            buffer.and_then(|b| self.write(stream, &b, time(at), time(at + count) - time(at))).map_err(failed)
        }

        /// Completes the file. The last picture stays until `time` ms.
        pub fn finish(mut self, time: u64) -> Result<()> {
            self.finished = true;
            self.write_waiting(time as i64 * MS)?;
            // SAFETY: called once, after which nothing more is written.
            unsafe { self.writer.Finalize() }.map_err(failed)
        }

        fn write_waiting(&mut self, until: i64) -> Result<()> {
            let Some((buffer, from)) = self.waiting.take() else { return Ok(()) };
            self.write(self.video, &buffer, from, (until - from).max(MS)).map_err(failed)
        }

        fn write(&self, stream: u32, buffer: &IMFMediaBuffer, time: i64, duration: i64) -> windows::core::Result<()> {
            // SAFETY: the sample takes its own reference to the buffer.
            unsafe {
                let sample = MFCreateSample()?;
                sample.AddBuffer(buffer)?;
                sample.SetSampleTime(time)?;
                sample.SetSampleDuration(duration)?;
                self.writer.WriteSample(stream, &sample)
            }
        }
    }

    impl Drop for VideoWriter {
        fn drop(&mut self) {
            if !self.finished {
                // SAFETY: lets go of the file so that it can be deleted.
                let _ = unsafe { self.writer.Finalize() };
            }
        }
    }

    fn fill(size: usize, f: impl FnOnce(&mut [u8])) -> windows::core::Result<IMFMediaBuffer> {
        // SAFETY: the memory is valid and ours between Lock and Unlock, and has `size` bytes.
        unsafe {
            let buffer = MFCreateMemoryBuffer(size as u32)?;
            let mut data = std::ptr::null_mut();
            buffer.Lock(&mut data, None, None)?;
            f(std::slice::from_raw_parts_mut(data, size));
            buffer.Unlock()?;
            buffer.SetCurrentLength(size as u32)?;
            Ok(buffer)
        }
    }

    /// Brightness for every pixel, then colour for every second one in both directions (BT.709).
    pub(super) fn to_nv12(pixels: &[u32], width: usize, height: usize, out: &mut [u8]) {
        let (luma, chroma) = out.split_at_mut(width * height);
        for (y, p) in luma.iter_mut().zip(pixels) {
            let (r, g, b) = ((p >> 16 & 255) as i32, (p >> 8 & 255) as i32, (p & 255) as i32);
            *y = ((11_966 * r + 40_254 * g + 4_064 * b + (16 << 16) + 32_768) >> 16) as u8;
        }
        for (row, line) in chroma.chunks_exact_mut(width).enumerate() {
            let top = &pixels[row * 2 * width..(row * 2 + 1) * width];
            let bottom = &pixels[(row * 2 + 1) * width..(row * 2 + 2) * width];
            for ((uv, t), b) in line.as_chunks_mut::<2>().0.iter_mut().zip(top.as_chunks::<2>().0).zip(bottom.as_chunks::<2>().0) {
                let sum = |shift: u32| [t[0], t[1], b[0], b[1]].iter().map(|p| (p >> shift & 255) as i32).sum::<i32>();
                let (r, g, b) = (sum(16), sum(8), sum(0));
                let half = (128 << 18) + (1 << 17);
                uv[0] = ((-6_596 * r - 22_189 * g + 28_784 * b + half) >> 18) as u8;
                uv[1] = ((28_784 * r - 26_145 * g - 2_639 * b + half) >> 18) as u8;
            }
        }
    }

    /// The first picture of a video.
    pub fn first_picture(path: &Path) -> Result<DynamicImage> {
        if !path.is_file() {
            return Err(Error::Missing(path.to_owned()));
        }
        start()?;
        read_picture(path).map_err(failed)?.map_or_else(|| invalid("The video contains no picture."), Ok)
    }

    fn read_picture(path: &Path) -> windows::core::Result<Option<DynamicImage>> {
        const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        // SAFETY: COM calls on objects created here; the locked memory is only read while locked.
        unsafe {
            let mut options = None;
            MFCreateAttributes(&mut options, 1)?;
            let options = options.ok_or_else(windows::core::Error::empty)?;
            options.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), &options)?;
            reader.SetCurrentMediaType(VIDEO, None, &media_type(&MFMediaType_Video, &MFVideoFormat_RGB32)?)?;
            for _ in 0..50 {
                let (mut flags, mut sample) = (0u32, None);
                reader.ReadSample(VIDEO, 0, None, Some(&mut flags), None, Some(&mut sample))?;
                if let Some(sample) = sample {
                    let t = reader.GetCurrentMediaType(VIDEO)?;
                    let size = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
                    let (w, h) = ((size >> 32) as usize, size as u32 as usize);
                    let stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(w as i32 * 4, |s| s as i32);
                    // Encoders work in blocks of 16 rows; what is added for that is not to be shown.
                    let (mut shown_w, mut shown_h) = (w, h);
                    let mut aperture = MFVideoArea::default();
                    let bytes = std::slice::from_raw_parts_mut((&raw mut aperture).cast::<u8>(), size_of::<MFVideoArea>());
                    if t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None).is_ok() {
                        shown_w = (aperture.Area.cx as usize).clamp(1, w);
                        shown_h = (aperture.Area.cy as usize).clamp(1, h);
                    }
                    let buffer = sample.ConvertToContiguousBuffer()?;
                    let (mut data, mut length) = (std::ptr::null_mut(), 0);
                    buffer.Lock(&mut data, None, Some(&mut length))?;
                    let bytes = std::slice::from_raw_parts(data, length as usize);
                    let pitch = stride.unsigned_abs() as usize;
                    let mut rgb = Vec::with_capacity(shown_w * shown_h * 3);
                    for y in 0..shown_h {
                        let row = if stride < 0 { h - 1 - y } else { y };
                        let line = bytes.get(row * pitch..row * pitch + shown_w * 4).unwrap_or_default();
                        rgb.extend(line.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0]]));
                    }
                    buffer.Unlock()?;
                    let image = image::RgbImage::from_raw(shown_w as u32, shown_h as u32, rgb);
                    return Ok(image.map(DynamicImage::ImageRgb8));
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    break;
                }
            }
            Ok(None)
        }
    }


    /// Writes the part of a recording from `from` to `to` ms into a new file, sound included. Pictures
    /// and sound are encoded anew, so the cut is exactly where it was asked for.
    pub fn trim(src: &Path, dst: &Path, from: u64, to: u64, quality: VideoQuality) -> Result<()> {
        if to < from + 100 {
            return invalid("What is kept must be at least a tenth of a second long.");
        }
        if !src.is_file() {
            return Err(Error::Missing(src.to_owned()));
        }
        start()?;
        let written = trim_into(src, dst, from as i64 * MS, to as i64 * MS, quality);
        if written.is_err() {
            let _ = std::fs::remove_file(dst);
        }
        written
    }

    fn trim_into(src: &Path, dst: &Path, from: i64, to: i64, quality: VideoQuality) -> Result<()> {
        const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        const SOUND: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
        // SAFETY: COM calls on objects created here; locked memory is only read while locked.
        unsafe {
            let mut options = None;
            MFCreateAttributes(&mut options, 1).map_err(failed)?;
            let options = options.ok_or_else(windows::core::Error::empty).map_err(failed)?;
            options.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1).map_err(failed)?;
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(src), &options).map_err(failed)?;
            let rate = reader.GetNativeMediaType(VIDEO, 0).and_then(|t| t.GetUINT64(&MF_MT_FRAME_RATE)).unwrap_or(pair(30, 1));
            let fps = ((rate >> 32) as u32).checked_div(rate as u32).unwrap_or(30).clamp(1, 60);
            reader.SetCurrentMediaType(VIDEO, None, &media_type(&MFMediaType_Video, &MFVideoFormat_RGB32).map_err(failed)?).map_err(failed)?;
            // The sound as recorded: 48 kHz stereo, decoded. Without it, a video without sound.
            let pcm = media_type(&MFMediaType_Audio, &MFAudioFormat_PCM).and_then(|t| {
                t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, SOUND_RATE)?;
                t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, SOUND_CHANNELS)?;
                t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, SOUND_CHANNELS * 2)?;
                t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, SOUND_RATE * SOUND_CHANNELS * 2)?;
                Ok(t)
            });
            let with_sound = reader.GetNativeMediaType(SOUND, 0).is_ok()
                && pcm.and_then(|t| reader.SetCurrentMediaType(SOUND, None, &t)).is_ok();
            if !with_sound {
                let _ = reader.SetStreamSelection(SOUND, false);
            }
            let shape = picture_shape(&reader.GetCurrentMediaType(VIDEO).map_err(failed)?).map_err(failed)?;
            // The encoder takes even sizes only.
            let (w, h) = (shape.shown.0 & !1, shape.shown.1 & !1);
            let mut out = VideoWriter::create(dst, w as u32, h as u32, fps, quality, with_sound)?;
            let mut before: Option<Vec<u32>> = None;
            let mut pictures = 0;
            let (mut video_done, mut sound_done) = (false, !with_sound);
            while !(video_done && sound_done) {
                let (mut index, mut flags, mut time, mut sample) = (0u32, 0u32, 0i64, None);
                let stream = if video_done { SOUND } else if sound_done { VIDEO } else { MF_SOURCE_READER_ANY_STREAM.0 as u32 };
                reader.ReadSample(stream, 0, Some(&mut index), Some(&mut flags), Some(&mut time), Some(&mut sample)).map_err(failed)?;
                let is_video = reader
                    .GetCurrentMediaType(index)
                    .and_then(|t| t.GetGUID(&MF_MT_MAJOR_TYPE))
                    .is_ok_and(|g| g == MFMediaType_Video);
                let ended = flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0;
                if let Some(sample) = sample.filter(|_| !(if is_video { video_done } else { sound_done })) {
                    if time >= to {
                        if is_video { video_done = true } else { sound_done = true }
                    } else if is_video {
                        let pixels = shape.pixels(&sample, w, h).map_err(failed)?;
                        if time < from {
                            before = Some(pixels); // what is on the screen when the kept part starts
                        } else {
                            if let Some(first) = before.take().filter(|_| time > from) {
                                out.add(&first, 0)?;
                                pictures += 1;
                            }
                            out.add(&pixels, ((time - from) / MS) as u64)?;
                            pictures += 1;
                        }
                    } else {
                        let samples = sound_of(&sample).map_err(failed)?;
                        let per_frame = SOUND_CHANNELS as usize;
                        let length = (samples.len() / per_frame) as i64 * 10_000_000 / SOUND_RATE as i64;
                        if time + length > from {
                            // Only the frames of sound within the kept part.
                            let skip = ((from - time).max(0) * SOUND_RATE as i64 / 10_000_000) as usize * per_frame;
                            let keep = (((to - time) * SOUND_RATE as i64 / 10_000_000).max(0) as usize * per_frame).min(samples.len());
                            if skip < keep {
                                let at = ((time.max(from) - from) * SOUND_RATE as i64 / 10_000_000) as u64;
                                out.add_sound(&samples[skip..keep], at)?;
                            }
                        }
                    }
                }
                if ended {
                    // `index` is the stream that ended, whichever was asked for.
                    if is_video { video_done = true } else { sound_done = true }
                }
            }
            if let Some(first) = before.take().filter(|_| pictures == 0) {
                out.add(&first, 0)?; // the kept part has no picture of its own: the one before stays
            }
            out.finish(((to - from) / MS) as u64)
        }
    }

    /// Size and layout of the pictures a reader gives.
    struct Shape {
        coded: (usize, usize),
        shown: (usize, usize),
        stride: i32,
    }

    unsafe fn picture_shape(t: &IMFMediaType) -> windows::core::Result<Shape> {
        let size = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (w, h) = ((size >> 32) as usize, size as u32 as usize);
        let stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(w as i32 * 4, |s| s as i32);
        let mut shown = (w, h);
        let mut aperture = MFVideoArea::default();
        let bytes = std::slice::from_raw_parts_mut((&raw mut aperture).cast::<u8>(), size_of::<MFVideoArea>());
        if t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None).is_ok() {
            shown = ((aperture.Area.cx as usize).clamp(1, w), (aperture.Area.cy as usize).clamp(1, h));
        }
        Ok(Shape { coded: (w, h), shown, stride })
    }

    impl Shape {
        /// The top left `w` by `h` pixels of a picture, as `0x00RRGGBB`.
        unsafe fn pixels(&self, sample: &IMFSample, w: usize, h: usize) -> windows::core::Result<Vec<u32>> {
            let buffer = sample.ConvertToContiguousBuffer()?;
            let (mut data, mut length) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut data, None, Some(&mut length))?;
            let bytes = std::slice::from_raw_parts(data, length as usize);
            let pitch = self.stride.unsigned_abs() as usize;
            let mut out = Vec::with_capacity(w * h);
            for y in 0..h {
                let row = if self.stride < 0 { self.coded.1 - 1 - y } else { y };
                let line = bytes.get(row * pitch..row * pitch + w * 4).unwrap_or_default();
                out.extend(line.as_chunks::<4>().0.iter().map(|p| u32::from_le_bytes(*p) & 0x00ff_ffff));
                out.resize((y + 1) * w, 0);
            }
            buffer.Unlock()?;
            Ok(out)
        }
    }

    unsafe fn sound_of(sample: &IMFSample) -> windows::core::Result<Vec<i16>> {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut data, mut length) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut data, None, Some(&mut length))?;
        let bytes = std::slice::from_raw_parts(data, length as usize);
        let samples = bytes.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
        buffer.Unlock()?;
        Ok(samples)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn trimmed_recordings_keep_the_middle_exactly() {
            let dir = tempfile::tempdir().unwrap();
            let (w, h) = (320usize, 180usize);
            let src = dir.path().join("long.mp4");
            let mut video = VideoWriter::create(&src, w as u32, h as u32, 30, VideoQuality::Normal, true).unwrap();
            // Red for a second, green for a second, blue for a second, with sound throughout.
            for n in 0..90u64 {
                let color = [0xd02020, 0x20a040, 0x2040d0][n as usize / 30];
                video.add(&vec![color; w * h], n * 1000 / 30).unwrap();
                let tone: Vec<i16> = (0..3_200).map(|i| ((i as f32 / 20.0).sin() * 500.0) as i16).collect();
                video.add_sound(&tone, n * 1_600).unwrap();
            }
            video.finish(3_000).unwrap();
            let dst = dir.path().join("middle.mp4");
            trim(&src, &dst, 1_100, 1_900, VideoQuality::Normal).unwrap();
            let first = first_picture(&dst).unwrap().to_rgb8();
            assert_eq!(first.dimensions(), (w as u32, h as u32));
            let p = first.get_pixel(w as u32 / 2, h as u32 / 2).0;
            assert!(p[1] > 120 && p[0] < 80 && p[2] < 110, "starts green: {p:?}");
            assert!(trim(&src, &dir.path().join("x.mp4"), 500, 520, VideoQuality::Normal).is_err(), "too short");
        }

        /// Four colours in a picture whose height is not a multiple of 16.
        fn picture(w: usize, h: usize, shift: usize) -> Vec<u32> {
            let colors = [0xd02020, 0x20a040, 0x2040d0, 0xf0f0f0];
            (0..w * h).map(|i| colors[(i % w + shift) * 2 / w % 2 + 2 * (i / w * 2 / h)]).collect()
        }

        #[test]
        fn recordings_keep_size_and_colours() {
            let dir = tempfile::tempdir().unwrap();
            for (w, h, sound) in [(640usize, 360usize, true), (1920, 1080, false), (222, 130, false)] {
                let path = dir.path().join(format!("{w}.mp4"));
                let mut video = VideoWriter::create(&path, w as u32, h as u32, 30, VideoQuality::Normal, sound).unwrap();
                for n in 0..15u64 {
                    video.add(&picture(w, h, 0), n * 33).unwrap();
                    if sound {
                        let tone: Vec<i16> = (0..3_200).map(|i| ((i as f32 / 20.0).sin() * 500.0) as i16).collect();
                        video.add_sound(&tone, n * 1_600).unwrap();
                    }
                }
                video.finish(500).unwrap();
                let image = first_picture(&path).unwrap().to_rgb8();
                assert_eq!(image.dimensions(), (w as u32, h as u32));
                let expected = picture(w, h, 0);
                for (x, y) in [(w / 4, h / 4), (w * 3 / 4, h / 4), (w / 4, h * 3 / 4), (w * 3 / 4, h * 3 / 4), (w / 4, h - 2)] {
                    let (got, want) = (image.get_pixel(x as u32, y as u32).0, expected[y * w + x]);
                    let off = (0..3).map(|c| got[c].abs_diff((want >> (16 - 8 * c)) as u8)).max().unwrap();
                    assert!(off <= 8, "{w}x{h} at {x},{y}: {got:?} instead of {want:06x}");
                }
            }
            assert!(VideoWriter::create(&dir.path().join("odd.mp4"), 33, 20, 30, VideoQuality::Normal, false).is_err());
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use crate::error::{invalid, Result};
    use crate::settings::VideoQuality;
    use std::path::Path;

    pub struct VideoWriter;
    impl VideoWriter {
        pub fn create(_: &Path, _: u32, _: u32, _: u32, _: VideoQuality, _: bool) -> Result<Self> {
            invalid("Recording needs Windows.")
        }
        pub fn add(&mut self, _: &[u32], _: u64) -> Result<()> {
            Ok(())
        }
        pub fn add_sound(&mut self, _: &[i16], _: u64) -> Result<()> {
            Ok(())
        }
        pub fn finish(self, _: u64) -> Result<()> {
            Ok(())
        }
    }
    pub fn first_picture(_: &Path) -> Result<image::DynamicImage> {
        invalid("Videos need Windows.")
    }
    pub fn trim(_: &Path, _: &Path, _: u64, _: u64, _: VideoQuality) -> Result<()> {
        invalid("Videos need Windows.")
    }
}
