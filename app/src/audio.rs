//! Four live sound levels (bass to treble) for the bars on the island.
//! Reads the speaker output ("loopback"), never the microphone. Samples stay in memory
//! just long enough to be measured; nothing is stored or sent anywhere.
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

pub const BANDS: usize = 4;
/// Edges in Hz: bass, low middle, high middle, treble.
const EDGES: [f32; BANDS + 1] = [40.0, 180.0, 800.0, 3500.0, 14000.0];
const SIZE: usize = 2048;

static LISTEN: AtomicBool = AtomicBool::new(false);
static LEVELS: [AtomicU32; BANDS] = [const { AtomicU32::new(0) }; BANDS];
static WORKER: std::sync::OnceLock<std::thread::Thread> = std::sync::OnceLock::new();

/// Capture only runs while the bars are actually on screen.
pub fn listen(on: bool) {
    if LISTEN.swap(on, Ordering::Relaxed) != on && on {
        if let Some(worker) = WORKER.get() {
            worker.unpark();
        }
    }
}

/// Current bar heights, each 0..1.
pub fn levels() -> [f32; BANDS] {
    std::array::from_fn(|i| f32::from_bits(LEVELS[i].load(Ordering::Relaxed)))
}

fn publish(values: [f32; BANDS]) {
    for (slot, v) in LEVELS.iter().zip(values) {
        slot.store(v.to_bits(), Ordering::Relaxed);
    }
}

/// In-place radix-2 Fourier transform.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let (step_sin, step_cos) = (-std::f32::consts::TAU / len as f32).sin_cos();
        for start in (0..n).step_by(len) {
            let (mut wr, mut wi) = (1.0f32, 0.0f32);
            for a in start..start + len / 2 {
                let b = a + len / 2;
                let (tr, ti) = (re[b] * wr - im[b] * wi, re[b] * wi + im[b] * wr);
                (re[b], im[b]) = (re[a] - tr, im[a] - ti);
                re[a] += tr;
                im[a] += ti;
                (wr, wi) = (wr * step_cos - wi * step_sin, wr * step_sin + wi * step_cos);
            }
        }
        len <<= 1;
    }
}

/// Loudness of each band in a block of mono samples. A full-scale tone is about 1.
fn measure(samples: &[f32], rate: f32) -> [f32; BANDS] {
    let n = samples.len();
    // Fixed buffers: this runs about thirty times a second.
    let (mut re, mut im) = ([0.0f32; SIZE], [0.0f32; SIZE]);
    for (i, (out, s)) in re.iter_mut().zip(samples).enumerate() {
        *out = s * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos());
    }
    fft(&mut re, &mut im);
    std::array::from_fn(|band| {
        let bin = |hz: f32| ((hz * n as f32 / rate) as usize).clamp(1, n / 2);
        let (from, to) = (bin(EDGES[band]), bin(EDGES[band + 1]));
        let energy: f32 = (from..to.max(from + 1)).map(|k| re[k] * re[k] + im[k] * im[k]).sum();
        energy.sqrt() * 4.0 / n as f32
    })
}

/// Turns raw loudness into lively bar heights that work at any volume.
#[derive(Default)]
struct Shaper {
    peak: [f32; BANDS],
    shown: [f32; BANDS],
}

impl Shaper {
    fn step(&mut self, raw: [f32; BANDS]) -> [f32; BANDS] {
        // The loudest recent band sets the scale, so quiet songs still move.
        let overall = self.peak.iter().copied().fold(0.0, f32::max);
        for i in 0..BANDS {
            self.peak[i] = raw[i].max(self.peak[i] * 0.995);
            // Each band has its own scale too, or treble would barely show next to bass.
            let scale = self.peak[i].max(overall * 0.15).max(0.002);
            let target = (raw[i] / scale).powf(1.4).min(1.0);
            // Jump up quickly, fall back gently.
            let speed = if target > self.shown[i] { 0.65 } else { 0.22 };
            self.shown[i] += (target - self.shown[i]) * speed;
        }
        self.shown
    }
}

fn default_device() -> Result<(IMMDevice, String)> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let id = device.GetId()?;
        let name = id.to_string().unwrap_or_default();
        CoTaskMemFree(Some(id.0 as _));
        Ok((device, name))
    }
}

/// Listens until the bars are hidden or the default speaker changes.
fn capture() -> Result<()> {
    unsafe {
        let (device, id) = default_device()?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = client.GetMixFormat()?;
        let (rate, channels, bits) = ((*format).nSamplesPerSec as f32, (*format).nChannels as usize, (*format).wBitsPerSample);
        // The shared mix is 32-bit float on all normal setups.
        let started = client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 2_000_000, 0, format, None);
        CoTaskMemFree(Some(format as _));
        started?;
        if bits != 32 || channels == 0 {
            return Err(Error::empty());
        }
        let reader: IAudioCaptureClient = client.GetService()?;
        client.Start()?;

        let mut window = vec![0.0f32; SIZE];
        let mut shaper = Shaper::default();
        let mut heard = Instant::now();
        let mut checked = Instant::now();
        while LISTEN.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(30));
            while reader.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                reader.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                if frames > 0 {
                    let samples = std::slice::from_raw_parts(data as *const f32, frames as usize * channels);
                    window.extend(samples.chunks_exact(channels).map(|c| if silent { 0.0 } else { c.iter().sum::<f32>() / channels as f32 }));
                    window.drain(..window.len() - SIZE);
                    heard = Instant::now();
                }
                reader.ReleaseBuffer(frames)?;
            }
            // Nothing arrives while nothing plays, so let the bars drop.
            let raw = if heard.elapsed() > Duration::from_millis(120) { [0.0; BANDS] } else { measure(&window, rate) };
            publish(shaper.step(raw));
            if checked.elapsed() > Duration::from_secs(2) {
                checked = Instant::now();
                if default_device()?.1 != id {
                    break;
                }
            }
        }
        client.Stop()?;
    }
    Ok(())
}

pub fn start() {
    let handle = std::thread::spawn(|| {
        unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                return;
            }
        }
        let mut reported = false;
        loop {
            if LISTEN.load(Ordering::Relaxed) {
                if let Err(e) = capture() {
                    if !std::mem::replace(&mut reported, true) {
                        crate::config::log(&format!("sound capture failed: {e}"));
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
                publish([0.0; BANDS]);
            }
            // Sleep with no wakeups at all until the bars are wanted again.
            while !LISTEN.load(Ordering::Relaxed) {
                std::thread::park();
            }
        }
    });
    let _ = WORKER.set(handle.thread().clone());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loudest(hz: f32) -> usize {
        let rate = 48_000.0;
        let tone: Vec<f32> = (0..SIZE).map(|i| (std::f32::consts::TAU * hz * i as f32 / rate).sin()).collect();
        let m = measure(&tone, rate);
        (0..BANDS).max_by(|a, b| m[*a].total_cmp(&m[*b])).unwrap()
    }

    #[test]
    fn each_tone_lands_in_its_own_bar() {
        assert_eq!(loudest(80.0), 0);
        assert_eq!(loudest(400.0), 1);
        assert_eq!(loudest(1800.0), 2);
        assert_eq!(loudest(8000.0), 3);
    }

    #[test]
    fn silence_is_flat_and_bars_fall_back() {
        assert_eq!(measure(&[0.0; SIZE], 48_000.0), [0.0; BANDS]);
        let mut s = Shaper::default();
        let up = s.step([0.5, 0.0, 0.0, 0.0]);
        assert!(up[0] > 0.5 && up[3] == 0.0);
        let down = s.step([0.0; BANDS]);
        assert!(down[0] < up[0] && down[0] > 0.0);
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// Run by hand with sound playing: cargo test -- --ignored --nocapture
    #[test]
    #[ignore]
    fn hears_the_speakers() {
        start();
        listen(true);
        for _ in 0..12 {
            std::thread::sleep(Duration::from_millis(250));
            let l = levels();
            println!("bass {:.2}  low-mid {:.2}  high-mid {:.2}  treble {:.2}", l[0], l[1], l[2], l[3]);
        }
    }
}
