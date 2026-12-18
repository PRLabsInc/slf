use std::ffi::c_void;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};

const SAMPLE_RATE: u32 = 16_000;
const CHANNELS: u16 = 1;
const BITS_PER_SAMPLE: u16 = 16;

#[repr(C)]
#[derive(Clone, Copy)]
struct AudioStreamBasicDescription {
    m_sample_rate: f64,
    m_format_id: u32,
    m_format_flags: u32,
    m_bytes_per_packet: u32,
    m_frames_per_packet: u32,
    m_bytes_per_frame: u32,
    m_channels_per_frame: u32,
    m_bits_per_channel: u32,
    m_reserved: u32,
}

#[repr(C)]
struct AudioQueueBuffer {
    m_audio_data_bytes_capacity: u32,
    m_audio_data: *mut c_void,
    m_audio_data_byte_size: u32,
    m_user_data: *mut c_void,
    m_packet_description_capacity: u32,
    m_packet_descriptions: *mut c_void,
    m_packet_description_count: u32,
}

type AudioQueueRef = *mut c_void;
type AudioQueueBufferRef = *mut AudioQueueBuffer;
type OSStatus = i32;

type AudioQueueInputCallback = unsafe extern "C" fn(
    in_user_data: *mut c_void,
    in_aq: AudioQueueRef,
    in_buffer: AudioQueueBufferRef,
    in_start_time: *const c_void,
    in_number_packet_descriptions: u32,
    in_packet_descs: *const c_void,
);

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioQueueNewInput(
        in_format: *const AudioStreamBasicDescription,
        in_callback_proc: AudioQueueInputCallback,
        in_user_data: *mut c_void,
        in_callback_run_loop: *mut c_void,
        in_callback_run_loop_mode: *const c_void,
        in_flags: u32,
        out_aq: *mut AudioQueueRef,
    ) -> OSStatus;
    fn AudioQueueAllocateBuffer(
        in_aq: AudioQueueRef,
        in_buffer_byte_size: u32,
        out_buffer: *mut AudioQueueBufferRef,
    ) -> OSStatus;
    fn AudioQueueEnqueueBuffer(
        in_aq: AudioQueueRef,
        in_buffer: AudioQueueBufferRef,
        in_num_packet_descs: u32,
        in_packet_descs: *const c_void,
    ) -> OSStatus;
    fn AudioQueueStart(in_aq: AudioQueueRef, in_start_time: *const c_void) -> OSStatus;
    fn AudioQueueStop(in_aq: AudioQueueRef, in_immediate: u8) -> OSStatus;
    fn AudioQueueDispose(in_aq: AudioQueueRef, in_immediate: u8) -> OSStatus;
}

struct CaptureState {
    samples: Arc<Mutex<Vec<i16>>>,
    levels: Arc<Mutex<Vec<f32>>>,
    running: AtomicBool,
}

const LEVELS_KEPT: usize = 120;

#[derive(Clone)]
pub struct MicTap {
    samples: Arc<Mutex<Vec<i16>>>,
}

impl MicTap {
    pub fn wav(&self, path: &Path) -> Result<usize> {
        let copy = self.samples.lock().map(|g| g.clone()).unwrap_or_default();
        if copy.len() < (SAMPLE_RATE as usize) / 2 {
            bail!("Not enough speech yet");
        }
        write_wav(path, &copy, SAMPLE_RATE)?;
        Ok(copy.len())
    }

    pub fn since(&self, from: usize) -> Vec<i16> {
        self.samples.lock().map(|g| g.get(from..).map(|s| s.to_vec()).unwrap_or_default()).unwrap_or_default()
    }
}

fn read_wav(path: &Path) -> Result<Vec<i16>> {
    let raw = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let at = raw.windows(4).position(|w| w == b"data").context("This file isn't a WAV recording")?;
    let body = raw.get(at + 8..).unwrap_or_default();
    Ok(body.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect())
}

fn push_level(levels: &Mutex<Vec<f32>>, slice: &[i16]) {
    if slice.is_empty() {
        return;
    }
    if let Ok(mut l) = levels.lock() {
        let energy: f64 = slice.iter().map(|s| (*s as f64) * (*s as f64)).sum::<f64>() / slice.len() as f64;
        l.push((energy.sqrt() / 32768.0) as f32);
        if l.len() > LEVELS_KEPT {
            let extra = l.len() - LEVELS_KEPT;
            l.drain(..extra);
        }
    }
}

unsafe extern "C" fn input_callback(
    in_user_data: *mut c_void,
    in_aq: AudioQueueRef,
    in_buffer: AudioQueueBufferRef,
    _in_start_time: *const c_void,
    _in_number_packet_descriptions: u32,
    _in_packet_descs: *const c_void,
) {
    if in_user_data.is_null() || in_buffer.is_null() {
        return;
    }
    let state = unsafe { &*(in_user_data as *const CaptureState) };
    if !state.running.load(Ordering::Acquire) {
        return;
    }
    let buf = unsafe { &*in_buffer };
    if !buf.m_audio_data.is_null() && buf.m_audio_data_byte_size >= 2 {
        let count = (buf.m_audio_data_byte_size / 2) as usize;
        let slice = unsafe { std::slice::from_raw_parts(buf.m_audio_data as *const i16, count) };
        if let Ok(mut g) = state.samples.lock() {
            if g.len() + slice.len() <= (SAMPLE_RATE as usize) * 300 {
                g.extend_from_slice(slice);
            }
        }
        push_level(&state.levels, slice);
    }
    if state.running.load(Ordering::Acquire) {
        unsafe {
            let _ = AudioQueueEnqueueBuffer(in_aq, in_buffer, 0, std::ptr::null());
        }
    }
}

pub struct MicRecorder {
    queue: AudioQueueRef,
    state: *mut CaptureState,
    out_path: PathBuf,
    samples: Arc<Mutex<Vec<i16>>>,
    levels: Arc<Mutex<Vec<f32>>>,
    started: std::time::Instant,
    feed: Option<Arc<AtomicBool>>,
}

unsafe impl Send for MicRecorder {}

impl MicRecorder {
    pub fn start(out_path: PathBuf) -> Result<MicRecorder> {
        let format = AudioStreamBasicDescription {
            m_sample_rate: SAMPLE_RATE as f64,
            m_format_id: u32::from_be_bytes(*b"lpcm"),
            m_format_flags: (1 << 2) | (1 << 3),
            m_bytes_per_packet: 2,
            m_frames_per_packet: 1,
            m_bytes_per_frame: 2,
            m_channels_per_frame: CHANNELS as u32,
            m_bits_per_channel: BITS_PER_SAMPLE as u32,
            m_reserved: 0,
        };
        let samples = Arc::new(Mutex::new(Vec::with_capacity(SAMPLE_RATE as usize * 10)));
        let levels = Arc::new(Mutex::new(Vec::with_capacity(LEVELS_KEPT + 8)));
        let state = Box::into_raw(Box::new(CaptureState {
            samples: samples.clone(),
            levels: levels.clone(),
            running: AtomicBool::new(true),
        }));
        let mut queue: AudioQueueRef = std::ptr::null_mut();
        let st = unsafe {
            AudioQueueNewInput(
                &format,
                input_callback,
                state as *mut c_void,
                std::ptr::null_mut(),
                std::ptr::null(),
                0,
                &mut queue,
            )
        };
        if st != 0 || queue.is_null() {
            unsafe {
                drop(Box::from_raw(state));
            }
            bail!("Couldn't open the Mac microphone (CoreAudio error {st}). Check Microphone access in System Settings.");
        }

        for _ in 0..4 {
            let mut buf: AudioQueueBufferRef = std::ptr::null_mut();
            let alloc = unsafe { AudioQueueAllocateBuffer(queue, 1280, &mut buf) };
            if alloc != 0 || buf.is_null() {
                unsafe {
                    let _ = AudioQueueDispose(queue, 1);
                    drop(Box::from_raw(state));
                }
                bail!("Couldn't allocate audio capture buffer ({alloc})");
            }
            let enq = unsafe { AudioQueueEnqueueBuffer(queue, buf, 0, std::ptr::null()) };
            if enq != 0 {
                unsafe {
                    let _ = AudioQueueDispose(queue, 1);
                    drop(Box::from_raw(state));
                }
                bail!("Couldn't enqueue audio capture buffer ({enq})");
            }
        }

        let start_status = unsafe { AudioQueueStart(queue, std::ptr::null()) };
        if start_status != 0 {
            unsafe {
                let _ = AudioQueueDispose(queue, 1);
                drop(Box::from_raw(state));
            }
            bail!("Couldn't start microphone recording (CoreAudio error {start_status}). Check Microphone access in System Settings.");
        }

        Ok(MicRecorder { queue, state, out_path, samples, levels, started: std::time::Instant::now(), feed: None })
    }

    pub fn play(file: &Path, out_path: PathBuf) -> Result<MicRecorder> {
        let all = read_wav(file)?;
        let samples = Arc::new(Mutex::new(Vec::with_capacity(all.len())));
        let levels = Arc::new(Mutex::new(Vec::with_capacity(LEVELS_KEPT + 8)));
        let on = Arc::new(AtomicBool::new(true));
        let (to, lv, live) = (samples.clone(), levels.clone(), on.clone());
        std::thread::spawn(move || {
            for chunk in all.chunks(640) {
                if !live.load(Ordering::Acquire) {
                    return;
                }
                if let Ok(mut g) = to.lock() {
                    g.extend_from_slice(chunk);
                }
                push_level(&lv, chunk);
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
            live.store(false, Ordering::Release);
        });
        Ok(MicRecorder { queue: std::ptr::null_mut(), state: std::ptr::null_mut(), out_path, samples, levels, started: std::time::Instant::now(), feed: Some(on) })
    }

    pub fn ended(&self) -> bool {
        self.feed.as_ref().is_some_and(|f| !f.load(Ordering::Acquire))
    }

    pub fn levels(&self) -> Vec<f32> {
        self.levels.lock().map(|l| l.clone()).unwrap_or_default()
    }

    pub fn seconds(&self) -> u64 {
        self.started.elapsed().as_secs()
    }

    pub fn tap(&self) -> MicTap {
        MicTap { samples: self.samples.clone() }
    }

    pub fn stop(mut self) -> Result<PathBuf> {
        let samples = self.shutdown_and_take();
        if samples.len() < (SAMPLE_RATE as usize) / 5 {
            bail!("Recording was too short — hold and speak for at least a moment");
        }
        write_wav(&self.out_path, &samples, SAMPLE_RATE)?;
        Ok(self.out_path.clone())
    }

    fn shutdown_and_take(&mut self) -> Vec<i16> {
        if let Some(feed) = self.feed.take() {
            feed.store(false, Ordering::Release);
            return self.samples.lock().map(|mut g| std::mem::take(&mut *g)).unwrap_or_default();
        }
        if self.queue.is_null() || self.state.is_null() {
            return Vec::new();
        }
        unsafe {
            (&*self.state).running.store(false, Ordering::Release);
            let _ = AudioQueueStop(self.queue, 1);
            let _ = AudioQueueDispose(self.queue, 1);
        }
        self.queue = std::ptr::null_mut();
        drop(unsafe { Box::from_raw(self.state) });
        self.state = std::ptr::null_mut();
        self.samples.lock().map(|mut g| std::mem::take(&mut *g)).unwrap_or_default()
    }
}

impl Drop for MicRecorder {
    fn drop(&mut self) {
        let _ = self.shutdown_and_take();
    }
}

pub fn write_wav(path: &Path, samples: &[i16], sample_rate: u32) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);
    let byte_rate = sample_rate * (CHANNELS as u32) * (BITS_PER_SAMPLE as u32 / 8);
    let block_align = CHANNELS * (BITS_PER_SAMPLE / 8);

    let mut f = std::fs::File::create(path).with_context(|| format!("create {}", path.display()))?;
    f.write_all(b"RIFF")?;
    f.write_all(&riff_size.to_le_bytes())?;
    f.write_all(b"WAVE")?;
    f.write_all(b"fmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&CHANNELS.to_le_bytes())?;
    f.write_all(&sample_rate.to_le_bytes())?;
    f.write_all(&byte_rate.to_le_bytes())?;
    f.write_all(&block_align.to_le_bytes())?;
    f.write_all(&BITS_PER_SAMPLE.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_bytes.to_le_bytes())?;
    let mut raw = Vec::with_capacity(samples.len() * 2);
    for &s in samples {
        raw.extend_from_slice(&s.to_le_bytes());
    }
    f.write_all(&raw)?;
    Ok(())
}

pub fn clean_for_speech(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let trimmed = line.trim().trim_start_matches('#').trim_start_matches(['-', '*', '•']).trim();
        if trimmed.is_empty() || trimmed.starts_with("```") {
            continue;
        }
        let cleaned = trimmed.replace("**", "").replace("__", "").replace('`', "");
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&cleaned);
    }
    out
}

#[derive(Clone, Default)]
pub struct Speaker {
    child: Arc<Mutex<Option<Child>>>,
}

impl Speaker {
    pub fn stop(&self) {
        if let Ok(mut g) = self.child.lock()
            && let Some(mut c) = g.take()
        {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    pub fn speak(&self, text: &str, on_done: impl FnOnce() + Send + 'static) -> Result<()> {
        self.stop();
        let spoken = clean_for_speech(text);
        if spoken.trim().is_empty() {
            on_done();
            return Ok(());
        }
        let child = Command::new("/usr/bin/say")
            .arg(&spoken)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("Couldn't start macOS speech (/usr/bin/say)")?;
        let pid = child.id();
        if let Ok(mut g) = self.child.lock() {
            *g = Some(child);
        }
        let slot = self.child.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_millis(120));
                let done = match slot.lock() {
                    Ok(mut g) => match g.as_mut() {
                        Some(c) if c.id() == pid => match c.try_wait() {
                            Ok(Some(_)) | Err(_) => {
                                *g = None;
                                true
                            }
                            Ok(None) => false,
                        },
                        _ => true,
                    },
                    Err(_) => true,
                };
                if done {
                    on_done();
                    break;
                }
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_valid_pcm_wav_header() {
        let p = std::env::temp_dir().join(format!("slf-wav-test-{}.wav", std::process::id()));
        let samples = vec![0i16, 1000, -1000, 32767];
        write_wav(&p, &samples, 16_000).unwrap();
        let bytes = std::fs::read(&p).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(bytes.len(), 44 + samples.len() * 2);
        std::fs::remove_file(p).ok();
    }

    #[test]
    fn cleans_markdown_for_speech() {
        let s = clean_for_speech("## Summary\n- **Car insurance** ends `May 2027`\n");
        assert_eq!(s, "Summary Car insurance ends May 2027");
    }
}
