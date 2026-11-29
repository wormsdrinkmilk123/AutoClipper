use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::ffi::OsString;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::thread;
use std::time::Duration;

#[derive(Debug, PartialEq, Eq)]
pub enum ToolError {
    Cancelled,
    Missing,
    Failed,
}

pub fn command(binary: &str) -> Command {
    let executable = std::env::var_os(format!("AUTOCLIPPER_{}", binary.to_ascii_uppercase()))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| OsString::from(binary));
    let mut command = Command::new(executable);
    command.env_remove("FFREPORT");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    command
}

enum PipeMessage {
    Output(bool, Vec<u8>),
    Failed,
}

fn drain_pipe(
    mut pipe: impl Read + Send + 'static,
    is_stderr: bool,
    sender: SyncSender<PipeMessage>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut buffer = [0; 32 * 1024];
        loop {
            match pipe.read(&mut buffer) {
                Ok(0) => break,
                Ok(length) => {
                    if sender
                        .send(PipeMessage::Output(is_stderr, buffer[..length].to_vec()))
                        .is_err()
                    {
                        break;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => {
                    let _ = sender.send(PipeMessage::Failed);
                    break;
                }
            }
        }
    })
}

pub fn run_tool(
    binary: &str,
    args: &[OsString],
    cwd: Option<&Path>,
    cancel: &AtomicBool,
    on_stdout: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    on_stderr: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), ToolError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(ToolError::Cancelled);
    }
    let mut command = command(binary);
    if let Some(directory) = cwd {
        command.current_dir(directory);
    }
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| {
            if err.kind() == io::ErrorKind::NotFound {
                ToolError::Missing
            } else {
                ToolError::Failed
            }
        })?;
    let (sender, receiver) = mpsc::sync_channel(8);
    let stdout = drain_pipe(
        child.stdout.take().expect("piped stdout"),
        false,
        sender.clone(),
    );
    let stderr = drain_pipe(child.stderr.take().expect("piped stderr"), true, sender);
    let tick = Duration::from_millis(40);

    let result = loop {
        if cancel.load(Ordering::Relaxed) {
            break Err(ToolError::Cancelled);
        }
        match receiver.recv_timeout(tick) {
            Ok(PipeMessage::Output(is_stderr, data)) => {
                let consumed = if is_stderr {
                    on_stderr(&data)
                } else {
                    on_stdout(&data)
                };
                if consumed.is_err() {
                    break Err(ToolError::Failed);
                }
            }
            Ok(PipeMessage::Failed) => break Err(ToolError::Failed),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => match child.try_wait() {
                Ok(Some(status)) if status.success() => break Ok(()),
                Ok(None) => thread::sleep(tick),
                _ => break Err(ToolError::Failed),
            },
        }
    };
    if result.is_err() {
        let _ = child.kill();
    }
    drop(receiver);
    let _ = child.wait();
    let _ = stdout.join();
    let _ = stderr.join();
    result
}

pub fn local_input_args(path: &Path) -> Vec<OsString> {
    let mut args = arguments(&[
        "-protocol_whitelist",
        "file",
        "-format_whitelist",
        "mov,matroska,avi,mpegts,mpeg,flv,ogg,asf",
        "-i",
    ]);
    args.push(path.as_os_str().to_owned());
    args
}

fn arguments(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

fn tool_message(error: ToolError, binary: &str, fallback: &str) -> String {
    match error {
        ToolError::Cancelled => "Operation canceled.".to_owned(),
        ToolError::Missing => {
            format!("Install FFmpeg and ensure {binary} is available on your PATH.")
        }
        ToolError::Failed => fallback.to_owned(),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub has_audio: bool,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Aspect {
    #[default]
    Original,
    Vertical,
    Square,
}

pub fn probe(path: &Path, cancel: &AtomicBool) -> Result<Metadata, String> {
    let mut args = arguments(&[
        "-v", "error", "-max_streams", "128", "-show_entries",
        "format=duration:stream=codec_type,width,height,duration:stream_disposition=attached_pic,timed_thumbnails:stream_side_data=rotation:stream_tags=rotate",
        "-of", "json",
    ]);
    args.extend(local_input_args(path));
    let mut bytes = Vec::new();
    run_tool(
        "ffprobe",
        &args,
        None,
        cancel,
        &mut |chunk| {
            if bytes.len() + chunk.len() > 256 * 1024 {
                return Err("Too much stream metadata.".into());
            }
            bytes.extend_from_slice(chunk);
            Ok(())
        },
        &mut |_| Ok(()),
    )
    .map_err(|error| {
        tool_message(
            error,
            "ffprobe",
            "This video could not be read. Choose a supported, complete video file.",
        )
    })?;

    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| "The video's stream information could not be read.")?;
    let streams = value["streams"]
        .as_array()
        .ok_or("This file contains no readable streams.")?;
    let video = streams
        .iter()
        .find(|stream| {
            stream["codec_type"] == "video"
                && stream["disposition"]["attached_pic"] != 1
                && stream["disposition"]["timed_thumbnails"] != 1
        })
        .ok_or("This file contains no readable video stream.")?;
    let dimension = |key: &str| {
        video[key]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|&n| n > 0)
    };
    let width = dimension("width").ok_or("The video width could not be read.")?;
    let height = dimension("height").ok_or("The video height could not be read.")?;
    let duration = [&value["format"]["duration"], &video["duration"]]
        .into_iter()
        .filter_map(|value| value.as_f64().or_else(|| value.as_str()?.parse().ok()))
        .find(|duration| duration.is_finite() && *duration > 0.0)
        .ok_or("The video duration could not be determined.")?;
    let rotation = video["side_data_list"]
        .as_array()
        .and_then(|list| list.iter().find_map(|side| side["rotation"].as_f64()))
        .or_else(|| video["tags"]["rotate"].as_str()?.parse().ok())
        .unwrap_or(0.0);
    let turns = (rotation / 90.0).round();
    let rotated = (rotation - turns * 90.0).abs() < 1.0 && turns.rem_euclid(2.0) == 1.0;
    let (width, height) = if rotated {
        (height, width)
    } else {
        (width, height)
    };
    Ok(Metadata {
        duration,
        width,
        height,
        has_audio: streams.iter().any(|stream| stream["codec_type"] == "audio"),
    })
}

pub struct ClipRange {
    pub start: f64,
    pub end: f64,
    pub aspect: Aspect,
}

impl ClipRange {
    pub fn validate(&self, duration: f64) -> Result<(), String> {
        if !self.start.is_finite()
            || !self.end.is_finite()
            || self.start < 0.0
            || self.end - self.start < 0.001
            || self.end > duration + 0.000_001
        {
            return Err("Choose an in point and an out point within the source video.".into());
        }
        Ok(())
    }
}

fn video_filter(aspect: Aspect) -> String {
    let height = match aspect {
        Aspect::Original => return "scale='ceil(iw/2)*2':'ceil(ih/2)*2'".into(),
        Aspect::Vertical => 1920,
        Aspect::Square => 1080,
    };
    format!("crop='max(1,min(iw,ih*1080/({height}*sar)))':'max(1,min(ih,iw*sar*{height}/1080))':exact=1,scale=1080:{height},setsar=1")
}

pub fn export(
    path: &Path,
    destination: &Path,
    range: &ClipRange,
    caption_directory: Option<&Path>,
    cancel: &AtomicBool,
    progress: &dyn Fn(Option<f64>),
) -> Result<(), String> {
    let seconds = range.end - range.start;
    let start = format!("{:.6}", range.start);
    let length = format!("{seconds:.6}");
    let mut filter = video_filter(range.aspect);
    if caption_directory.is_some() {
        filter.push_str(",ass=filename=captions.ass");
    }
    let mut args = arguments(&[
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-n",
        "-progress",
        "pipe:1",
        "-ss",
        &start,
    ]);
    args.extend(local_input_args(path));
    args.extend(arguments(&[
        "-t",
        &length,
        "-map",
        "0:V:0",
        "-map",
        "0:a:0?",
        "-vf",
        &filter,
        "-c:v",
        "libx264",
        "-preset",
        "fast",
        "-crf",
        "20",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-b:a",
        "160k",
        "-map_metadata",
        "-1",
        "-map_metadata:s",
        "-1",
        "-map_chapters",
        "-1",
        "-movflags",
        "+faststart",
        "-f",
        "mp4",
    ]));
    args.push(destination.as_os_str().to_owned());
    let mut line_buffer = String::new();
    let mut last_progress = 0.0;
    let mut frames = 0_u64;
    let mut errors = String::new();
    let result = run_tool(
        "ffmpeg",
        &args,
        caption_directory,
        cancel,
        &mut |chunk| {
            line_buffer.push_str(&String::from_utf8_lossy(chunk));
            while let Some(end) = line_buffer.find('\n') {
                let line = line_buffer[..end].trim();
                if let Some(value) = line
                    .strip_prefix("frame=")
                    .and_then(|value| value.trim().parse::<u64>().ok())
                {
                    frames = frames.max(value);
                }
                if let Some(value) = line
                    .strip_prefix("out_time_us=")
                    .and_then(|value| value.parse::<f64>().ok())
                {
                    let fraction = (value / 1_000_000.0 / seconds).clamp(0.0, 0.99);
                    if fraction > last_progress {
                        last_progress = fraction;
                        progress(Some(fraction));
                    }
                }
                line_buffer.drain(..=end);
            }
            if line_buffer.len() > 4096 {
                line_buffer.clear();
            }
            Ok(())
        },
        &mut |chunk| {
            errors.push_str(&String::from_utf8_lossy(chunk));
            if errors.len() > 8192 {
                errors.clear();
            }
            Ok(())
        },
    );
    let message = if errors.contains("Unknown encoder 'libx264'") {
        "Install an FFmpeg build with the libx264 H.264 encoder."
    } else if caption_directory.is_some() && errors.contains("No such filter: 'ass'") {
        "Install an FFmpeg build with libass to burn subtitles into the clip."
    } else {
        "The clip could not be exported. Check the video file and available disk space."
    };
    result.map_err(|error| tool_message(error, "ffmpeg", message))?;
    if frames == 0 {
        return Err("No video frames could be exported in the selected range.".into());
    }
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct Suggestion {
    pub start: f64,
    pub end: f64,
    pub peak: f64,
    pub score: f64,
}

pub fn suggest(
    path: &Path,
    info: &Metadata,
    clip_length: f64,
    cancel: &AtomicBool,
    progress: &dyn Fn(Option<f64>),
) -> Result<Vec<Suggestion>, String> {
    if !info.has_audio {
        return Ok(Vec::new());
    }
    let mut args = arguments(&["-hide_banner", "-loglevel", "error", "-nostdin"]);
    args.extend(local_input_args(path));
    args.extend(arguments(&[
        "-map",
        "0:a:0",
        "-vn",
        "-t",
        &format!("{:.6}", info.duration),
        "-ac",
        "2",
        "-af",
        "aresample=8000:async=1:first_pts=0",
        "-f",
        "s16le",
        "pipe:1",
    ]));
    const WINDOW_SAMPLES: usize = 8000;
    let mut levels: Vec<f64> = Vec::new();
    let mut energy = 0.0;
    let mut samples = 0;
    let mut remainder = None;
    let mut last_progress = 0.0;
    run_tool(
        "ffmpeg",
        &args,
        None,
        cancel,
        &mut |chunk| {
            for &byte in chunk {
                if let Some(first) = remainder.take() {
                    let value = f64::from(i16::from_le_bytes([first, byte])) / 32768.0;
                    energy += value * value;
                    samples += 1;
                    if samples == WINDOW_SAMPLES {
                        levels.push((energy / samples as f64).sqrt());
                        samples = 0;
                        energy = 0.0;
                    }
                } else {
                    remainder = Some(byte);
                }
            }
            let fraction = (levels.len() as f64 * 0.5 / info.duration).min(0.99);
            if fraction > last_progress + 0.01 {
                last_progress = fraction;
                progress(Some(fraction));
            }
            Ok(())
        },
        &mut |_| Ok(()),
    )
    .map_err(|error| {
        tool_message(
            error,
            "ffmpeg",
            "The audio track could not be analyzed. You can still create a clip manually.",
        )
    })?;
    if samples > 0 {
        levels.push((energy / samples as f64).sqrt());
    }
    Ok(select_peaks(&levels, info.duration, clip_length))
}

fn select_peaks(levels: &[f64], duration: f64, clip_length: f64) -> Vec<Suggestion> {
    if levels.is_empty() {
        return Vec::new();
    }
    let mut sorted = levels.to_vec();
    sorted.sort_by(f64::total_cmp);
    let threshold = (sorted[(sorted.len() - 1) * 3 / 10] * 1.3).max(10_f64.powf(-45.0 / 20.0));
    let mut candidates: Vec<_> = levels
        .iter()
        .copied()
        .enumerate()
        .filter(|&(_, level)| level >= threshold)
        .collect();
    candidates.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let length = duration.min(clip_length);
    let mut suggestions: Vec<Suggestion> = Vec::new();
    for (index, level) in candidates {
        let peak = ((index as f64 + 0.5) * 0.5).min(duration);
        let start = (peak - length / 2.0).clamp(0.0, duration - length);
        let end = (start + length).min(duration);
        if suggestions
            .iter()
            .any(|clip| start < clip.end && end > clip.start)
        {
            continue;
        }
        suggestions.push(Suggestion {
            start,
            end,
            peak,
            score: (200.0 * level.log10()).round() / 10.0,
        });
        if suggestions.len() == 5 {
            break;
        }
    }
    suggestions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_rank_distinct_moments() {
        let hits = select_peaks(&[0.0, 0.3, 0.29, 0.0, 0.0, 0.8, 0.0, 0.0], 4.0, 1.0);
        assert_eq!(hits.len(), 2);
        assert!(hits[0].score > hits[1].score);
        assert!(hits[1].end <= hits[0].start);
        assert!(select_peaks(&[0.0; 8], 4.0, 1.0).is_empty());
    }

    #[test]
    fn ffmpeg_exports_all_aspects_and_rejects_unsafe_playlists() {
        if !["ffmpeg", "ffprobe"].into_iter().all(|binary| {
            command(binary)
                .arg("-version")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        }) {
            eprintln!("Install FFmpeg and FFprobe to run the media integration checks.");
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("two peaks & spaces.mp4");
        assert!(command("ffmpeg")
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=24:duration=4",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=4",
                "-c:v",
                "libx264",
                "-c:a",
                "aac"
            ])
            .arg(&source)
            .status()
            .unwrap()
            .success());
        let cancel = AtomicBool::new(false);
        let metadata = probe(&source, &cancel).unwrap();
        assert_eq!(
            (metadata.width, metadata.height, metadata.has_audio),
            (320, 180, true)
        );
        for (index, (aspect, width, height)) in [
            (Aspect::Original, 320, 180),
            (Aspect::Vertical, 1080, 1920),
            (Aspect::Square, 1080, 1080),
        ]
        .into_iter()
        .enumerate()
        {
            let result = temp.path().join(format!("clip{index}.mp4"));
            export(
                &source,
                &result,
                &ClipRange {
                    start: 0.75,
                    end: 2.5,
                    aspect,
                },
                None,
                &cancel,
                &|_| {},
            )
            .unwrap();
            let clip = probe(&result, &cancel).unwrap();
            assert_eq!((clip.width, clip.height), (width, height));
            assert!((clip.duration - 1.75).abs() < 0.07);
        }
        let playlist = temp.path().join("playlist.mp4");
        std::fs::write(
            &playlist,
            "ffconcat version 1.0\nfile 'two peaks & spaces.mp4'\n",
        )
        .unwrap();
        assert!(probe(&playlist, &cancel).is_err());
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(probe(&source, &cancel).unwrap_err(), "Operation canceled.");
    }
}
