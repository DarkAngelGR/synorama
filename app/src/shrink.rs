//! Makes a screen-sized, silent copy of a big video, because a player keeps many whole frames in
//! memory. The original file is only ever read.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;

/// Set while a game is up: the work waits.
pub static WAIT: AtomicBool = AtomicBool::new(false);

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// A film is not a wallpaper loop; copying one would take long and fill the disk.
const LONGEST: u64 = 15 * 60 * 10_000_000;

#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Already small enough, or not something to copy.
    Fine,
    Made,
}

/// The size to copy to: covers the screen, keeps the shape. None if there is little to gain.
fn smaller(video: (u32, u32), screen: (u32, u32)) -> Option<(u32, u32)> {
    let scale = (screen.0 as f64 / video.0 as f64).max(screen.1 as f64 / video.1 as f64);
    // Encoders need even sizes.
    let even = |v: u32| ((v as f64 * scale / 2.0).round() as u32 * 2).max(2);
    (scale < 0.85).then(|| (even(video.0), even(video.1)))
}

/// Where the copy for this exact video, as it is now, and this screen belongs.
pub fn place(video: &Path, screen: (i32, i32)) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let about = std::fs::metadata(video).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (video, about.len(), about.modified().ok(), screen).hash(&mut h);
    Some(folder()?.join(format!("video-{:016x}.mp4", h.finish())))
}

fn folder() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Synorama");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// Removes copies made for other videos. Only files this module named are touched.
pub fn tidy(keep: Option<&Path>) {
    let Some(files) = folder().and_then(|d| std::fs::read_dir(d).ok()) else { return };
    for path in files.flatten().map(|f| f.path()) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if name.starts_with("video-") && name.ends_with(".mp4") && Some(path.as_path()) != keep {
            let _ = std::fs::remove_file(&path);
        }
    }
}

fn graphics() -> Result<IMFDXGIDeviceManager> {
    unsafe {
        let mut device = None;
        let flags = D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut device), None, None)?;
        let device: ID3D11Device = device.ok_or_else(Error::empty)?;
        let _ = device.cast::<ID3D10Multithread>()?.SetMultithreadProtected(true);
        let (mut token, mut manager) = (0, None);
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager: IMFDXGIDeviceManager = manager.ok_or_else(Error::empty)?;
        manager.ResetDevice(&device, token)?;
        Ok(manager)
    }
}

fn attributes(count: u32) -> Result<IMFAttributes> {
    let mut a = None;
    unsafe { MFCreateAttributes(&mut a, count)? };
    a.ok_or_else(Error::empty)
}

fn picture(format: &GUID, (w, h): (u32, u32), rate: u64) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, format)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)?;
        t.SetUINT64(&MF_MT_FRAME_RATE, rate)?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        Ok(t)
    }
}

/// Call on its own thread: this takes a while.
pub fn make(video: &Path, to: &Path, screen: (i32, i32)) -> Result<Outcome> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        // Stay out of the way of whatever the PC is being used for.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        let half_done = to.with_extension("part.mp4");
        let result = copy(video, &half_done, screen);
        let result = match result {
            Ok(Outcome::Made) => std::fs::rename(&half_done, to).map(|_| Outcome::Made).map_err(Error::from),
            other => {
                let _ = std::fs::remove_file(&half_done);
                other
            }
        };
        let _ = MFShutdown();
        CoUninitialize();
        result
    }
}

unsafe fn copy(video: &Path, to: &Path, screen: (i32, i32)) -> Result<Outcome> {
    let manager = graphics()?;
    let options = attributes(3)?;
    options.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager)?;
    options.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
    options.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
    let reader = MFCreateSourceReaderFromURL(&HSTRING::from(video), &options)?;
    reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
    reader.SetStreamSelection(VIDEO, true)?;

    let native = reader.GetNativeMediaType(VIDEO, 0)?;
    let size = native.GetUINT64(&MF_MT_FRAME_SIZE)?;
    let size = ((size >> 32) as u32, size as u32);
    let rate = native.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or((30 << 32) | 1);
    // Filmed sideways with a note to turn it: play it as it is.
    let turned = native.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0) != 0;
    let length = reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION).ok().and_then(|v| u64::try_from(&v).ok());
    let Some(target) = smaller(size, (screen.0.max(1) as u32, screen.1.max(1) as u32)) else { return Ok(Outcome::Fine) };
    if turned || length.is_none_or(|l| l == 0 || l > LONGEST) {
        return Ok(Outcome::Fine);
    }

    let frames = picture(&MFVideoFormat_NV12, target, rate)?;
    reader.SetCurrentMediaType(VIDEO, None, &frames)?;
    let options = attributes(3)?;
    options.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &manager)?;
    options.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
    let writer = MFCreateSinkWriterFromURL(&HSTRING::from(to), None, &options)?;
    let coded = picture(&MFVideoFormat_H264, target, rate)?;
    let per_second = (rate >> 32) as f64 / (rate as u32).max(1) as f64;
    let bits = target.0 as f64 * target.1 as f64 * per_second * 0.14;
    coded.SetUINT32(&MF_MT_AVG_BITRATE, bits.clamp(2e6, 40e6) as u32)?;
    let stream = writer.AddStream(&coded)?;
    writer.SetInputMediaType(stream, &reader.GetCurrentMediaType(VIDEO)?, None)?;
    writer.BeginWriting()?;
    let mut written = 0;
    loop {
        while WAIT.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(500));
        }
        let (mut flags, mut sample) = (0u32, None);
        reader.ReadSample(VIDEO, 0, None, Some(&mut flags), None, Some(&mut sample))?;
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
            return Err(E_FAIL.into());
        }
        if let Some(s) = sample {
            writer.WriteSample(stream, &s)?;
            written += 1;
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            break;
        }
    }
    if written == 0 {
        return Err(E_FAIL.into());
    }
    writer.Finalize()?;
    Ok(Outcome::Made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_big_videos_are_copied() {
        let hd = (1920, 1080);
        assert_eq!(smaller((3840, 2160), hd), Some((1920, 1080)));
        assert_eq!(smaller((4500, 3000), hd), Some((1920, 1280)));
        assert_eq!(smaller((1920, 1080), hd), None);
        assert_eq!(smaller((1280, 720), hd), None);
        assert_eq!(smaller((3840, 1080), hd), None, "a wide video still needs its height");
    }

    /// Converts the video Windows ships with: cargo test -- --ignored live_shrink
    #[test]
    #[ignore]
    fn live_shrink() {
        let from = Path::new(r"C:\Windows\SystemApps\Microsoft.Windows.CloudExperienceHost_cw5n1h2txyewy\media\oobe-intro.mp4");
        for (w, h) in [(1920, 1080), (2560, 1440)] {
            let to = std::env::temp_dir().join(format!("synorama-test-{w}.mp4"));
            let began = std::time::Instant::now();
            assert_eq!(make(from, &to, (w, h)).unwrap(), Outcome::Made);
            println!("{} bytes in {:?}", std::fs::metadata(&to).unwrap().len(), began.elapsed());
        }
    }
}
