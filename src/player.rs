//! Plays audio and video inside the preview panel. Sound goes through rodio
//! (Rust decoders: MP3, FLAC, WAV, Ogg, AAC/ALAC in MP4); video frames are
//! decoded by Windows Media Foundation, which already handles H.264, HEVC,
//! VP9 and the other codecs installed on the PC. Both follow one clock.

use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The playback clock: position at the last start or seek, and when that was.
struct Clock {
    base: Duration,
    since: Option<Instant>,
}

impl Clock {
    fn now(&self) -> Duration {
        self.base + self.since.map_or(Duration::ZERO, |t| t.elapsed())
    }
}

pub struct Player {
    pub path: String,
    clock: Arc<Mutex<Clock>>,
    pub length: Option<Duration>,
    #[cfg(windows)]
    audio: Option<(rodio::MixerDeviceSink, rodio::Player)>,
    frame: Arc<Mutex<Option<(u64, egui::ColorImage)>>>,
    /// Bumped on seek, so the video thread jumps too.
    seek_gen: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    pub has_video: bool,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Player {
    pub fn open(path: &str, video: bool, length_s: Option<u64>, ctx: egui::Context) -> Option<Player> {
        #[cfg(not(windows))]
        {
            let _ = (path, video, length_s, ctx);
            None
        }
        #[cfg(windows)]
        {
            let mut p = Player {
                path: path.to_string(),
                clock: Arc::new(Mutex::new(Clock { base: Duration::ZERO, since: None })),
                length: length_s.map(Duration::from_secs),
                audio: open_audio(path),
                frame: Arc::default(),
                seek_gen: Arc::default(),
                stop: Arc::default(),
                has_video: false,
            };
            if video {
                p.has_video = video::start(path, p.clock.clone(), p.frame.clone(), p.seek_gen.clone(), p.stop.clone(), ctx);
            }
            (p.audio.is_some() || p.has_video).then_some(p)
        }
    }

    pub fn playing(&self) -> bool {
        self.clock.lock().since.is_some()
    }

    pub fn position(&self) -> Duration {
        let pos = self.clock.lock().now();
        self.length.map_or(pos, |l| pos.min(l))
    }

    pub fn finished(&self) -> bool {
        self.length.is_some_and(|l| self.position() >= l)
    }

    pub fn toggle(&mut self) {
        if self.playing() {
            self.pause();
        } else {
            if self.finished() {
                self.seek(Duration::ZERO);
            }
            self.play();
        }
    }

    pub fn play(&mut self) {
        let mut c = self.clock.lock();
        if c.since.is_none() {
            c.since = Some(Instant::now());
        }
        #[cfg(windows)]
        if let Some((_, a)) = &self.audio {
            a.play();
        }
    }

    pub fn pause(&mut self) {
        let mut c = self.clock.lock();
        c.base = c.now();
        c.since = None;
        #[cfg(windows)]
        if let Some((_, a)) = &self.audio {
            a.pause();
        }
    }

    pub fn seek(&mut self, to: Duration) {
        {
            let mut c = self.clock.lock();
            c.base = to;
            if c.since.is_some() {
                c.since = Some(Instant::now());
            }
        }
        #[cfg(windows)]
        if let Some((_, a)) = &self.audio {
            let _ = a.try_seek(to);
        }
        self.seek_gen.fetch_add(1, Ordering::Relaxed);
    }

    /// The newest video frame, once per new frame.
    pub fn take_frame(&self, last: &mut u64) -> Option<egui::ColorImage> {
        let f = self.frame.lock();
        let (n, img) = f.as_ref()?;
        if *n == *last {
            return None;
        }
        *last = *n;
        Some(img.clone())
    }
}

#[cfg(windows)]
fn open_audio(path: &str) -> Option<(rodio::MixerDeviceSink, rodio::Player)> {
    let mut sink = rodio::DeviceSinkBuilder::open_default_sink().ok()?;
    sink.log_on_drop(false);
    let player = rodio::Player::connect_new(sink.mixer());
    let file = std::fs::File::open(path).ok()?;
    let dec = rodio::Decoder::try_from(file).ok()?;
    player.pause();
    player.append(dec);
    Some((sink, player))
}

#[cfg(windows)]
mod video {
    use super::Clock;
    use parking_lot::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use windows::core::HSTRING;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

    /// Frames wider than this are scaled down (the panel is never larger).
    const MAX_W: usize = 1280;

    pub fn start(
        path: &str,
        clock: Arc<Mutex<Clock>>,
        out: Arc<Mutex<Option<(u64, egui::ColorImage)>>>,
        seek_gen: Arc<AtomicU64>,
        stop: Arc<AtomicBool>,
        ctx: egui::Context,
    ) -> bool {
        let (tx, rx) = std::sync::mpsc::channel();
        let path = path.to_string();
        std::thread::spawn(move || {
            let reader = unsafe { open(&path) };
            let Some((reader, w, h, stride)) = reader else {
                let _ = tx.send(false);
                return;
            };
            let _ = tx.send(true);
            let mut seen_gen = seek_gen.load(Ordering::Relaxed);
            let mut n = 0u64;
            loop {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let gen = seek_gen.load(Ordering::Relaxed);
                if gen != seen_gen {
                    seen_gen = gen;
                    let to = clock.lock().now();
                    let pos = PROPVARIANT::from((to.as_nanos() / 100) as i64);
                    unsafe {
                        let _ = reader.SetCurrentPosition(&windows::core::GUID::zeroed(), &pos);
                    }
                }
                // Paused and a frame already shown: wait.
                if clock.lock().since.is_none() && n > 0 {
                    std::thread::sleep(Duration::from_millis(30));
                    continue;
                }
                let Some((ts, img)) = (unsafe { next_frame(&reader, w, h, stride) }) else {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                };
                // Wait for the frame's time; late frames are shown at once.
                loop {
                    if stop.load(Ordering::Relaxed) || seek_gen.load(Ordering::Relaxed) != seen_gen {
                        break;
                    }
                    let c = clock.lock();
                    let now = c.now();
                    let paused = c.since.is_none();
                    drop(c);
                    if ts <= now || (paused && n == 0) {
                        break;
                    }
                    std::thread::sleep((ts - now).min(Duration::from_millis(15)));
                }
                n += 1;
                *out.lock() = Some((n, img));
                ctx.request_repaint();
            }
        });
        rx.recv().unwrap_or(false)
    }

    unsafe fn open(path: &str) -> Option<(IMFSourceReader, usize, usize, i32)> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_LITE).ok()?;
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 1).ok()?;
            let attrs = attrs?;
            // Let Windows convert any codec's output to plain RGB.
            attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1).ok()?;
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), &attrs).ok()?;
            let all = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
            let first_video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            reader.SetStreamSelection(all, false).ok()?;
            reader.SetStreamSelection(first_video, true).ok()?;
            let mt = MFCreateMediaType().ok()?;
            mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).ok()?;
            mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).ok()?;
            reader.SetCurrentMediaType(first_video, None, &mt).ok()?;
            let cur = reader.GetCurrentMediaType(first_video).ok()?;
            let size = cur.GetUINT64(&MF_MT_FRAME_SIZE).ok()?;
            let (w, h) = ((size >> 32) as usize, (size & 0xffff_ffff) as usize);
            if w == 0 || h == 0 {
                return None;
            }
            let stride = cur.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| s as i32).unwrap_or((w * 4) as i32);
            Some((reader, w, h, stride))
        }
    }

    /// The next frame and its time, scaled to at most MAX_W wide.
    unsafe fn next_frame(reader: &IMFSourceReader, w: usize, h: usize, stride: i32) -> Option<(Duration, egui::ColorImage)> {
        unsafe {
            let mut flags = 0u32;
            let mut ts = 0i64;
            let mut sample: Option<IMFSample> = None;
            reader
                .ReadSample(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))
                .ok()?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return None;
            }
            let sample = sample?;
            let buf = sample.ConvertToContiguousBuffer().ok()?;
            let mut ptr = std::ptr::null_mut();
            let mut len = 0u32;
            buf.Lock(&mut ptr, None, Some(&mut len)).ok()?;
            let data = std::slice::from_raw_parts(ptr, len as usize);
            let step = w.div_ceil(MAX_W).max(1);
            let (ow, oh) = (w / step, h / step);
            let row = stride.unsigned_abs() as usize;
            let mut rgba = vec![255u8; ow * oh * 4];
            for y in 0..oh {
                // Negative stride: rows stored bottom-up.
                let sy = y * step;
                let src_row = if stride < 0 { h - 1 - sy } else { sy };
                let base = src_row * row;
                for x in 0..ow {
                    let s = base + x * step * 4;
                    if s + 3 >= data.len() {
                        break;
                    }
                    let d = (y * ow + x) * 4;
                    rgba[d] = data[s + 2];
                    rgba[d + 1] = data[s + 1];
                    rgba[d + 2] = data[s];
                }
            }
            let _ = buf.Unlock();
            Some((Duration::from_nanos(ts.max(0) as u64 * 100), egui::ColorImage::from_rgba_unmultiplied([ow, oh], &rgba)))
        }
    }
}

/// "1:05" or "1:02:03".
pub fn clock_text(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}
