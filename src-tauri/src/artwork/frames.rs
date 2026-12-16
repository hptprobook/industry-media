//! Pictures to compare for one media file: the photo itself, or frames spread over a video.
//! FFmpeg writes each frame to a pipe; nothing temporary is left on disk.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use tokio::process::Command;
use tokio::sync::{Semaphore, SemaphorePermit};

pub(super) const VIDEO_FRAMES: u32 = 2;
const FRAME_MAX_WIDTH: u32 = 960;
const FFMPEG_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_SIDE: u32 = 10_000;
const MAX_ALLOC: u64 = 512 * 1024 * 1024;
/// FFmpeg and FFprobe runs at a time, each limited to one decoding thread: without a limit every
/// preview asked for at once starts its own FFmpeg, and each one takes every core.
const PARALLEL: u32 = 2;
/// Niceness of FFmpeg on Linux and macOS: the system hands the CPU to anything else first.
const NICENESS: &str = "15";

static RUNS: Semaphore = Semaphore::const_new(PARALLEL as usize);

/// A turn to run FFmpeg. When the machine is already busy (load above its cores), a run takes
/// every turn, so only one runs at a time.
async fn turn() -> Option<SemaphorePermit<'static>> {
    let permits = if busy() { PARALLEL } else { 1 };
    RUNS.acquire_many(permits).await.ok()
}

fn busy() -> bool {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    // No load average (Windows): never counted as busy.
    sysinfo::System::load_average().is_ok_and(|load| load.one > cores)
}

/// Decodes a picture with bounded dimensions and applies its EXIF orientation.
pub fn decode(bytes: &[u8]) -> Option<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().ok()?;
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    Some(image)
}

/// The Windows installer ships FFmpeg in `ffmpeg/` next to the app, which wins over anything on the
/// machine. Elsewhere, a desktop app does not inherit the shell's `PATH`, so the usual install
/// places are checked too.
pub fn find_tool(name: &str) -> Option<PathBuf> {
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("ffmpeg")));
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    dirs.extend(["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin"].map(PathBuf::from));
    find_in(name, bundled.into_iter().chain(dirs))
}

fn find_in(name: &str, dirs: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    dirs.into_iter()
        .filter(|d| d.is_absolute())
        .map(|d| d.join(&file))
        .find(|p| p.is_file())
}

async fn run(tool: &Path, args: &[&std::ffi::OsStr]) -> Option<Vec<u8>> {
    let _turn = turn().await?;
    // `nice` lowers the priority where it exists; without it FFmpeg runs as before.
    let nice = if cfg!(unix) { find_tool("nice") } else { None };
    let mut command = match &nice {
        Some(nice) => {
            let mut command = Command::new(nice);
            command.args(["-n", NICENESS]).arg(tool);
            command
        }
        None => Command::new(tool),
    };
    command
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    // CREATE_NO_WINDOW: otherwise every FFmpeg call flashes a console window;
    // BELOW_NORMAL_PRIORITY_CLASS: other programs get the CPU first.
    #[cfg(windows)]
    command.creation_flags(0x0800_0000 | 0x0000_4000);
    let output = command.output();
    let output = tokio::time::timeout(FFMPEG_TIMEOUT, output)
        .await
        .ok()?
        .ok()?;
    output.status.success().then_some(output.stdout)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FrameError {
    FfmpegMissing,
    Unreadable,
}

impl FrameError {
    pub fn code(self) -> &'static str {
        match self {
            Self::FfmpegMissing => "ARTWORK_FFMPEG_MISSING",
            Self::Unreadable => "ARTWORK_MEDIA_UNREADABLE",
        }
    }
}

/// The pictures of one downloaded media file. `path` must be absolute.
pub async fn media_images(path: &Path, mime: &str) -> Result<Vec<DynamicImage>, FrameError> {
    if mime.starts_with("video/") {
        return video_frames(path).await;
    }
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|_| FrameError::Unreadable)?;
    tokio::task::spawn_blocking(move || decode(&bytes))
        .await
        .ok()
        .flatten()
        .map(|image| vec![image])
        .ok_or(FrameError::Unreadable)
}

/// `path` must be absolute (an app-owned media file).
pub async fn video_frames(path: &Path) -> Result<Vec<DynamicImage>, FrameError> {
    sample(path, VIDEO_FRAMES).await
}

/// The first of `video_frames` alone.
pub async fn video_still(path: &Path) -> Result<DynamicImage, FrameError> {
    let first = sample(path, 1).await?.into_iter().next();
    first.ok_or(FrameError::Unreadable)
}

async fn sample(path: &Path, count: u32) -> Result<Vec<DynamicImage>, FrameError> {
    let (Some(ffmpeg), Some(ffprobe)) = (find_tool("ffmpeg"), find_tool("ffprobe")) else {
        return Err(FrameError::FfmpegMissing);
    };
    let probe = [
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-show_entries",
        "format=duration",
        "-of",
        "csv=p=0",
    ];
    let mut args: Vec<&std::ffi::OsStr> = probe.iter().map(|a| a.as_ref()).collect();
    args.push(path.as_os_str());
    let duration: f64 = run(&ffprobe, &args)
        .await
        .and_then(|out| String::from_utf8(out).ok()?.trim().parse().ok())
        .filter(|d: &f64| d.is_finite() && *d > 0.0)
        .ok_or(FrameError::Unreadable)?;

    let scale = format!("scale=w='min({FRAME_MAX_WIDTH},iw)':h=-2");
    let mut frames = Vec::new();
    for i in 0..count {
        let at = format!(
            "{:.3}",
            duration * (f64::from(i) + 0.5) / f64::from(VIDEO_FRAMES)
        );
        let head = [
            "-nostdin",
            "-v",
            "error",
            "-threads",
            "1",
            "-filter_threads",
            "1",
            "-protocol_whitelist",
            "file,pipe",
            "-ss",
            &at,
            "-i",
        ];
        let tail = [
            "-frames:v",
            "1",
            "-vf",
            &scale,
            "-f",
            "image2pipe",
            "-vcodec",
            "png",
            "pipe:1",
        ];
        let mut args: Vec<&std::ffi::OsStr> = head.iter().map(|a| a.as_ref()).collect();
        args.push(path.as_os_str());
        args.extend(tail.iter().map(AsRef::<std::ffi::OsStr>::as_ref));
        if let Some(image) = run(&ffmpeg, &args).await.and_then(|png| decode(&png)) {
            frames.push(image);
        }
    }
    if frames.is_empty() {
        Err(FrameError::Unreadable)
    } else {
        Ok(frames)
    }
}

#[cfg(test)]
mod tests {
    use super::find_in;

    #[tokio::test]
    #[ignore = "requires VIDEO_FRAME_SAMPLE and local FFmpeg; no network"]
    async fn two_frames_and_preview_use_the_same_first_sample() {
        let file = std::path::PathBuf::from(std::env::var("VIDEO_FRAME_SAMPLE").unwrap());
        let images = super::video_frames(&file).await.unwrap();
        assert_eq!(images.len(), 2);
        let still = super::video_still(&file).await.unwrap();
        assert_eq!(images[0].to_rgb8(), still.to_rgb8());
        assert!(images.iter().all(|i| i.width() <= 960));
    }

    #[test]
    fn takes_the_first_folder_that_has_the_tool() {
        let bundled = tempfile::tempdir().unwrap();
        let system = tempfile::tempdir().unwrap();
        let file = format!("ffmpeg{}", std::env::consts::EXE_SUFFIX);
        std::fs::write(system.path().join(&file), b"").unwrap();
        let dirs = || [bundled.path().to_owned(), system.path().to_owned()];

        assert_eq!(find_in("ffmpeg", dirs()), Some(system.path().join(&file)));
        std::fs::write(bundled.path().join(&file), b"").unwrap();
        assert_eq!(find_in("ffmpeg", dirs()), Some(bundled.path().join(&file)));
    }
}
