use crate::media::{local_input_args, run_tool, ToolError};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

pub const MAX_SUBTITLE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_TRANSCRIPT_LENGTH: usize = 20_000;
const MAX_CUES: usize = 2_000;
const MAX_CUE_LENGTH: usize = 1_000;
const MAX_TIME: f64 = 31_536_000.0;
const MIN_CUE_TIME: f64 = 0.001;
const MAX_AUDIO_SCAN: f64 = 7_200.0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

pub fn decode_subtitle_bytes(input: &[u8]) -> Result<String, String> {
    if input.len() > MAX_SUBTITLE_BYTES {
        return Err("Choose a subtitle file under 2 MB.".into());
    }
    let utf16 = if let Some(data) = input.strip_prefix(&[0xff, 0xfe]) {
        Some((data, u16::from_le_bytes as fn([u8; 2]) -> u16))
    } else {
        input
            .strip_prefix(&[0xfe, 0xff])
            .map(|data| (data, u16::from_be_bytes as fn([u8; 2]) -> u16))
    };
    if let Some((data, decode_pair)) = utf16 {
        let pairs = data.chunks_exact(2);
        if !pairs.remainder().is_empty() {
            return Err("The UTF-16 subtitle file is incomplete.".into());
        }
        let units: Vec<_> = pairs.map(|pair| decode_pair([pair[0], pair[1]])).collect();
        return String::from_utf16(&units)
            .map_err(|_| "The UTF-16 subtitle file could not be read.".into());
    }
    String::from_utf8(input.to_owned())
        .map_err(|_| "Save the subtitle file as UTF-8 or UTF-16 and try again.".into())
}

fn valid_time(time: f64) -> bool {
    (0.0..=MAX_TIME).contains(&time)
}

fn plain_text(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace(['\r', '\u{2028}', '\u{2029}'], "\n")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            line.chars()
                .filter(|ch| !ch.is_control() || *ch == '\t')
                .collect::<String>()
        })
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn normalize_cues(cues: &[Cue], duration: Option<f64>) -> Result<Vec<Cue>, String> {
    if cues.len() > MAX_CUES {
        return Err(format!(
            "A project can have up to {MAX_CUES} subtitle cues."
        ));
    }
    let max = duration.unwrap_or(MAX_TIME);
    if !valid_time(max) || max <= 0.0 {
        return Err("The video duration is invalid.".into());
    }

    let mut normalized = Vec::with_capacity(cues.len());
    let mut bytes = 0;
    for cue in cues {
        if !valid_time(cue.start) || !valid_time(cue.end) || cue.end > max + MIN_CUE_TIME {
            return Err("Keep subtitle cue times within the video.".into());
        }
        let end = cue.end.min(max);
        if end - cue.start + 1e-9 < MIN_CUE_TIME {
            return Err("Each subtitle cue must end after it starts.".into());
        }
        if cue.text.len() > MAX_CUE_LENGTH * 4 {
            return Err(format!(
                "Keep each subtitle cue under {MAX_CUE_LENGTH} characters."
            ));
        }
        let text = plain_text(&cue.text);
        if text.is_empty() || text.chars().count() > MAX_CUE_LENGTH {
            return Err(format!(
                "Enter subtitle text of 1 to {MAX_CUE_LENGTH} characters per cue."
            ));
        }
        bytes += text.len();
        if bytes > MAX_SUBTITLE_BYTES {
            return Err("The subtitle track exceeds 2 MB.".into());
        }
        normalized.push(Cue {
            start: cue.start,
            end,
            text,
        });
    }
    normalized.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.end.total_cmp(&b.end)));
    Ok(normalized)
}

fn read_timestamp(input: &str) -> Option<f64> {
    let (clock, fraction) = input.split_once([',', '.'])?;
    if fraction.is_empty() || fraction.len() > 3 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut fields = clock.rsplit(':');
    let two_digits = |s: &str| {
        if s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit()) {
            s.parse::<u32>().ok().filter(|number| *number < 60)
        } else {
            None
        }
    };
    let seconds = two_digits(fields.next()?)?;
    let minutes = two_digits(fields.next()?)?;
    let hours = fields.next().unwrap_or("0");
    if fields.next().is_some() || hours.is_empty() || !hours.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hours = hours.parse::<u32>().ok()?;
    let fraction_of_second = fraction.parse::<f64>().ok()? / 10_f64.powi(fraction.len() as i32);
    let time = f64::from(hours) * 3600.0 + f64::from(minutes * 60 + seconds) + fraction_of_second;
    valid_time(time).then_some(time)
}

fn styling_tag(tag: &str) -> bool {
    let tag = tag.trim_start_matches('/');
    let name = tag
        .split([' ', '\t', '.'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        name.as_str(),
        "b" | "i" | "u" | "s" | "font" | "v" | "c" | "lang" | "ruby" | "rt"
    ) || read_timestamp(tag).is_some()
}

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{a0}'),
        "lrm" => Some('\u{200e}'),
        "rlm" => Some('\u{200f}'),
        _ => {
            let number = entity.strip_prefix('#')?;
            let code = if let Some(hex) = number.strip_prefix(['x', 'X']) {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                number.parse().ok()?
            };
            char::from_u32(code)
        }
    }
}

fn decode_cue_text(text: &str) -> String {
    let mut stripped = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find(['<', '&']) {
        let (prefix, special) = rest.split_at(index);
        stripped.push_str(prefix);
        rest = &special[1..];
        if special.starts_with('<') {
            if let Some(tag_end) = rest
                .find(['<', '>'])
                .filter(|&i| rest.as_bytes()[i] == b'>')
            {
                let tag = &rest[..tag_end];
                if matches!(
                    tag.trim().to_ascii_lowercase().as_str(),
                    "br" | "br/" | "br /"
                ) {
                    stripped.push('\n');
                    rest = &rest[tag_end + 1..];
                    continue;
                }
                if styling_tag(tag) {
                    rest = &rest[tag_end + 1..];
                    continue;
                }
            }
            stripped.push('<');
        } else {
            if let Some(entity_end) = rest
                .find(['&', ';', '<'])
                .filter(|&i| i <= 16 && rest.as_bytes()[i] == b';')
            {
                if let Some(ch) = decode_entity(&rest[..entity_end]) {
                    stripped.push(ch);
                    rest = &rest[entity_end + 1..];
                    continue;
                }
            }
            stripped.push('&');
        }
    }
    stripped.push_str(rest);
    plain_text(&stripped)
}

pub fn parse_subtitles(
    text: &str,
    format: &str,
    duration: Option<f64>,
) -> Result<Vec<Cue>, String> {
    if text.len() > MAX_SUBTITLE_BYTES {
        return Err("Choose a subtitle file under 2 MB.".into());
    }
    let webvtt = match format.to_ascii_lowercase().as_str() {
        "srt" => false,
        "vtt" => true,
        _ => return Err("Choose an SRT or WebVTT subtitle file.".into()),
    };
    let normalized = text
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let lines: Vec<_> = normalized.lines().collect();
    let mut blocks = lines
        .split(|line| line.trim().is_empty())
        .filter(|block| !block.is_empty());
    if webvtt {
        let header = blocks
            .next()
            .and_then(|block| block.first())
            .copied()
            .unwrap_or("");
        if !header
            .strip_prefix("WEBVTT")
            .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with([' ', '\t']))
        {
            return Err("The subtitle file is missing its WEBVTT header.".into());
        }
    }

    let mut cues = Vec::new();
    for block in blocks {
        let title = block[0].trim();
        if webvtt
            && (matches!(title, "NOTE" | "STYLE" | "REGION")
                || title.starts_with("NOTE ")
                || title.starts_with("NOTE\t"))
        {
            continue;
        }
        let timing_index = if title.contains("-->") { 0 } else { 1 };
        let read_timing = || {
            let (left, right) = block.get(timing_index)?.split_once("-->")?;
            let start = read_timestamp(left.trim())?;
            let end = read_timestamp(right.split_whitespace().next()?)?;
            (end >= start + MIN_CUE_TIME - 1e-9).then_some((start, end))
        };
        let (start, end) =
            read_timing().ok_or_else(|| "A subtitle cue has an invalid timestamp.".to_owned())?;
        let cue_text = decode_cue_text(&block[timing_index + 1..].join("\n"));
        if !cue_text.is_empty() {
            cues.push(Cue {
                start,
                end,
                text: cue_text,
            });
        }
    }

    let mut cues = normalize_cues(&cues, None)?;
    if let Some(duration) = duration {
        if !valid_time(duration) || duration <= 0.0 {
            return Err("The video duration is invalid.".into());
        }
        for cue in &mut cues {
            cue.end = cue.end.min(duration);
        }
        cues.retain(|cue| cue.end >= cue.start + MIN_CUE_TIME - 1e-9);
    }
    if cues.is_empty() {
        return Err("There are no subtitle cues within the video.".into());
    }
    Ok(cues)
}

fn clip_cues(cues: &[Cue], range: Option<(f64, f64)>) -> Result<Vec<Cue>, String> {
    let mut cues = normalize_cues(cues, None)?;
    if let Some((start, end)) = range {
        if !valid_time(start) || !valid_time(end) || end <= start {
            return Err("Choose a valid clip range for the subtitles.".into());
        }
        cues.retain_mut(|cue| {
            cue.start = cue.start.max(start) - start;
            cue.end = cue.end.min(end) - start;
            cue.end > cue.start
        });
    }
    Ok(cues)
}

fn srt_timestamp(milliseconds: u64) -> String {
    let hours = milliseconds / 3_600_000;
    let minutes = milliseconds / 60_000 % 60;
    let seconds = milliseconds / 1000 % 60;
    format!(
        "{hours:02}:{minutes:02}:{seconds:02},{:03}",
        milliseconds % 1000
    )
}

pub fn serialize_srt(cues: &[Cue], range: Option<(f64, f64)>) -> Result<String, String> {
    let mut output = String::new();
    for (index, cue) in clip_cues(cues, range)?.into_iter().enumerate() {
        let start = (cue.start * 1000.0).round() as u64;
        let end = ((cue.end * 1000.0).round() as u64).max(start + 1);
        output.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            index + 1,
            srt_timestamp(start),
            srt_timestamp(end),
            cue.text
        ));
    }
    Ok(output)
}

fn ass_timestamp(centiseconds: u64) -> String {
    let hours = centiseconds / 360_000;
    let minutes = centiseconds / 6000 % 60;
    let seconds = centiseconds / 100 % 60;
    format!(
        "{hours}:{minutes:02}:{seconds:02}.{:02}",
        centiseconds % 100
    )
}

pub fn build_ass(
    cues: &[Cue],
    start: f64,
    end: f64,
    play_res_x: u32,
) -> Result<Option<String>, String> {
    let cues = clip_cues(cues, Some((start, end)))?;
    if cues.is_empty() {
        return Ok(None);
    }
    let margin = (play_res_x / 14).max(10);
    let mut output = format!(
        "[Script Info]\nScriptType: v4.00+\nWrapStyle: 0\nScaledBorderAndShadow: yes\nPlayResX: {play_res_x}\nPlayResY: 720\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Caption,Arial,35,&H00FFFFFF,&H00FFFFFF,&H00000000,&H60000000,-1,0,0,0,100,100,0,0,1,2.8,0.8,2,{margin},{margin},34,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    );
    for cue in cues {
        let start = (cue.start * 100.0).round() as u64;
        let end = ((cue.end * 100.0).round() as u64).max(start + 1);
        // Keep user text literal. libass supports escaped braces, while a word
        // joiner prevents an original backslash from forming a formatting command.
        let text = cue
            .text
            .replace('\\', "\\\u{2060}")
            .replace('{', "\\{")
            .replace('}', "\\}")
            .replace('\n', "\\N");
        output.push_str(&format!(
            "Dialogue: 0,{},{},Caption,,0,0,0,,{}\n",
            ass_timestamp(start),
            ass_timestamp(end),
            text
        ));
    }
    Ok(Some(output))
}

fn transcript_phrases(transcript: &str) -> Result<Vec<String>, String> {
    if transcript.len() > MAX_TRANSCRIPT_LENGTH * 4
        || transcript.chars().count() > MAX_TRANSCRIPT_LENGTH
    {
        return Err(format!(
            "Paste up to {MAX_TRANSCRIPT_LENGTH} characters of transcript."
        ));
    }
    let mut phrases = Vec::new();
    for line in plain_text(transcript).lines() {
        let mut phrase = String::new();
        let mut length = 0;
        for word in line.split_whitespace() {
            let word_length = word.chars().count();
            if !phrase.is_empty() && length + 1 + word_length > 66 {
                phrases.push(std::mem::take(&mut phrase));
                length = 0;
            }
            if !phrase.is_empty() {
                phrase.push(' ');
                length += 1;
            }
            phrase.push_str(word);
            length += word_length;
            if length >= 18 && word.ends_with(['.', '!', '?', '…', '。', '！', '？']) {
                phrases.push(std::mem::take(&mut phrase));
                length = 0;
            }
        }
        if !phrase.is_empty() {
            phrases.push(phrase);
        }
    }
    if phrases.is_empty() {
        return Err("Paste a transcript to estimate subtitle timings.".into());
    }
    Ok(phrases)
}

fn pace_phrases(
    phrases: Vec<String>,
    start: f64,
    end: f64,
    active: &[(f64, f64)],
) -> Result<Vec<Cue>, String> {
    let minimum_time = phrases.len() as f64 * 0.2;
    if end - start < minimum_time {
        return Err(
            "The selection is too short for the transcript. Extend it or paste a shorter excerpt."
                .into(),
        );
    }
    let fallback = [(start, end)];
    let active_time: f64 = active.iter().map(|(from, to)| to - from).sum();
    let spans = if active_time < minimum_time {
        &fallback[..]
    } else {
        active
    };
    let mut elapsed_ends = Vec::with_capacity(spans.len());
    let mut elapsed = 0.0;
    for &(from, to) in spans {
        elapsed += to - from;
        elapsed_ends.push(elapsed);
    }
    let locate = |position: f64, after_pause: bool| {
        let nearby = elapsed_ends.partition_point(|&bound| bound < position);
        let at_pause = [nearby.checked_sub(1), Some(nearby)]
            .into_iter()
            .flatten()
            .filter(|&index| index + 1 < spans.len())
            .map(|index| elapsed_ends[index])
            .filter(|bound| (bound - position).abs() <= 0.08)
            .min_by(|a, b| (a - position).abs().total_cmp(&(b - position).abs()));
        let position = at_pause.unwrap_or(position);
        let index = elapsed_ends
            .partition_point(|&bound| {
                if after_pause {
                    bound <= position + 1e-9
                } else {
                    bound < position - 1e-9
                }
            })
            .min(spans.len() - 1);
        let last_end = if index == 0 {
            0.0
        } else {
            elapsed_ends[index - 1]
        };
        let (from, to) = spans[index];
        (from + position - last_end).clamp(from, to)
    };
    let weights: Vec<_> = phrases
        .iter()
        .map(|phrase| phrase.chars().count().max(6) as f64)
        .collect();
    let total_weight: f64 = weights.iter().sum();
    let extra_time = (elapsed - minimum_time).max(0.0);
    let mut time = 0.0;
    let cues: Vec<_> = phrases
        .into_iter()
        .zip(weights)
        .map(|(text, weight)| {
            let start = locate(time, true);
            time += 0.2 + extra_time * weight / total_weight;
            let end = locate(time, false);
            Cue { start, end, text }
        })
        .collect();
    normalize_cues(&cues, Some(end))
}

fn drain_lines(
    buffer: &mut Vec<u8>,
    chunk: &[u8],
    mut on_line: impl FnMut(&str),
) -> Result<(), String> {
    buffer.extend_from_slice(chunk);
    if let Some(last_newline) = buffer.iter().rposition(|&byte| byte == b'\n') {
        for line in buffer[..last_newline].split(|&byte| byte == b'\n') {
            if let Ok(line) = std::str::from_utf8(line) {
                on_line(line.trim());
            }
        }
        buffer.drain(..=last_newline);
    }
    if buffer.len() > 256 * 1024 {
        return Err("FFmpeg returned unreadable subtitle timing data.".into());
    }
    Ok(())
}

pub fn auto_time_subtitles(
    source: &Path,
    transcript: &str,
    start: f64,
    end: f64,
    has_audio: bool,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(Option<f64>),
) -> Result<Vec<Cue>, String> {
    let duration = end - start;
    if !valid_time(start) || !valid_time(end) || duration <= 0.0 {
        return Err("Choose a valid clip range for the transcript.".into());
    }
    let phrases = transcript_phrases(transcript)?;
    if cancel.load(Ordering::Relaxed) {
        return Err("Subtitle timing was canceled.".into());
    }
    if !has_audio {
        let cues = pace_phrases(phrases, start, end, &[])?;
        on_progress(Some(1.0));
        return Ok(cues);
    }
    if !source.is_absolute() {
        return Err("Choose a local video file.".into());
    }
    if duration > MAX_AUDIO_SCAN {
        return Err("Choose up to two hours of video to estimate subtitle timings.".into());
    }

    let mut args: Vec<OsString> = [
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "error",
        "-nostats",
        "-progress",
        "pipe:2",
        "-ss",
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    args.push(format!("{start:.6}").into());
    args.extend(local_input_args(source));
    args.extend(
        ["-map", "0:a:0", "-vn", "-t"]
            .into_iter()
            .map(OsString::from),
    );
    args.push(format!("{duration:.6}").into());
    args.extend([
        "-af",
        "aresample=async=1:first_pts=0,silencedetect=n=-38dB:d=0.32,ametadata=mode=print:file=-",
        "-f", "null", "-",
    ].into_iter().map(OsString::from));

    let mut silences = Vec::new();
    let mut silence_start: Option<f64> = None;
    let mut metadata = Vec::new();
    let mut progress = Vec::new();
    let mut last_progress = 0.0;
    on_progress(None);
    run_tool(
        "ffmpeg",
        &args,
        None,
        cancel,
        &mut |chunk| {
            drain_lines(&mut metadata, chunk, |line| {
                if let Some(time) = line
                    .strip_prefix("lavfi.silence_start=")
                    .and_then(|value| value.parse::<f64>().ok())
                    .filter(|value| value.is_finite())
                {
                    silence_start = Some(time.clamp(0.0, duration));
                }
                if let Some(time) = line
                    .strip_prefix("lavfi.silence_end=")
                    .and_then(|value| value.parse::<f64>().ok())
                    .filter(|value| value.is_finite())
                {
                    if let Some(from) = silence_start.take() {
                        silences.push((from, time.clamp(from, duration)));
                    }
                }
            })
        },
        &mut |chunk| {
            drain_lines(&mut progress, chunk, |line| {
                if let Some(time) = line
                    .strip_prefix("out_time_us=")
                    .and_then(|value| value.parse::<f64>().ok())
                {
                    let fraction = (time / 1_000_000.0 / duration).clamp(0.0, 0.99);
                    if fraction > last_progress {
                        last_progress = fraction;
                        on_progress(Some(fraction));
                    }
                }
            })
        },
    )
    .map_err(|error| match error {
        ToolError::Cancelled => "Subtitle timing was canceled.".to_owned(),
        ToolError::Missing => "Install FFmpeg and make sure ffmpeg is on your PATH.".to_owned(),
        _ => "FFmpeg could not scan this video's audio for subtitle timings.".to_owned(),
    })?;
    if let Some(from) = silence_start {
        silences.push((from, duration));
    }
    let mut active = Vec::new();
    let mut cursor = 0.0;
    for (from, to) in silences {
        if from > cursor {
            active.push((start + cursor, start + from));
        }
        cursor = cursor.max(to);
    }
    if cursor < duration {
        active.push((start + cursor, end));
    }
    let cues = pace_phrases(phrases, start, end, &active)?;
    on_progress(Some(1.0));
    Ok(cues)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{command, export, Aspect, ClipRange};
    use std::cell::Cell;
    use std::process::Stdio;

    fn cue(start: f64, end: f64, text: &str) -> Cue {
        Cue {
            start,
            end,
            text: text.into(),
        }
    }

    #[test]
    fn reads_webvtt_blocks_with_settings_and_plain_unicode() {
        let source = "\u{feff}WEBVTT sample\r\n\r\nNOTE a comment\r\nIgnored.\r\n\r\nSTYLE\r\n::cue {color: red}\r\n\r\nid\r\n00:01.200 --> 00:04.000 line:90%\r\n<v Sam><i>Éire &amp; Malta</i></v>\r\n&lt;3 &#x1F319;\r\n\r\n00:06.000 --> 00:07.000\r\nOutside source.";
        let parsed = parse_subtitles(source, "VTT", Some(3.0)).unwrap();
        assert_eq!(parsed, vec![cue(1.2, 3.0, "Éire & Malta\n<3 🌙")]);
    }

    #[test]
    fn reads_utf16_srt() {
        let srt = "1\r\n00:00:02,100 --> 00:00:04,250\r\n字幕です。";
        let mut utf16le = vec![0xff, 0xfe];
        utf16le.extend(srt.encode_utf16().flat_map(u16::to_le_bytes));
        let decoded = decode_subtitle_bytes(&utf16le).unwrap();
        assert_eq!(
            parse_subtitles(&decoded, "srt", None).unwrap(),
            vec![cue(2.1, 4.25, "字幕です。")]
        );
        assert!(decode_subtitle_bytes(&[0xff, 0xfe, 0x61]).is_err());
    }

    #[test]
    fn trims_and_rebases_sidecar_with_literal_unicode_text() {
        let input = [
            cue(0.0, 2.0, "Before"),
            cue(1.0, 2.75, "First <3\n& sound"),
            cue(3.0, 6.0, "最後"),
            cue(4.0, 7.0, "After"),
        ];
        let sidecar = serialize_srt(&input, Some((2.0, 4.0))).unwrap();
        assert!(sidecar.contains("00:00:00,000 --> 00:00:00,750"));
        assert_eq!(
            parse_subtitles(&sidecar, "srt", None).unwrap(),
            vec![cue(0.0, 0.75, "First <3\n& sound"), cue(1.0, 2.0, "最後")],
        );
    }

    #[test]
    fn rejects_malformed_or_out_of_bounds_cues() {
        assert!(parse_subtitles("1\n00:61:00,000 --> 01:00:00,000\nTest", "srt", None).is_err());
        assert!(parse_subtitles("1\n00:00:01,000 --> 00:00:02,000\nTest", "vtt", None).is_err());
        assert!(normalize_cues(&[cue(f64::NAN, 2.0, "Test")], None).is_err());
        assert!(normalize_cues(&[cue(2.0, 3.0, "Test")], Some(1.0)).is_err());
        assert!(normalize_cues(&[cue(2.0, 2.0, "Test")], None).is_err());
        assert!(normalize_cues(&[cue(1.0, 2.0, "\0\n\t ")], None).is_err());
    }

    #[test]
    fn ass_treats_text_as_literal_and_rebases() {
        let inputs = [cue(1.0, 4.0, "{\\pos(20,20)}\nsecond, line")];
        let content = build_ass(&inputs, 2.5, 5.0, 405).unwrap().unwrap();
        assert!(content.contains("PlayResX: 405"));
        let dialogue = content
            .lines()
            .find(|line| line.starts_with("Dialogue:"))
            .unwrap();
        assert!(dialogue.contains("0:00:00.00,0:00:01.50"));
        assert!(dialogue.ends_with("\\{\\\u{2060}pos(20,20)\\}\\Nsecond, line"));
        assert!(build_ass(&inputs, 4.0, 5.0, 405).unwrap().is_none());
    }

    #[test]
    fn estimates_caption_times_from_pauses_and_preserves_words() {
        let phrases = transcript_phrases("First caption\nOutro caption").unwrap();
        let timed = pace_phrases(phrases, 0.0, 7.0, &[(1.0, 2.98), (4.0, 6.0)]).unwrap();
        assert_eq!(
            timed,
            vec![
                cue(1.0, 2.98, "First caption"),
                cue(4.0, 6.0, "Outro caption")
            ]
        );
    }

    #[test]
    fn estimates_caption_times_by_text_weight_without_audio() {
        let progress = Cell::new(None);
        let cues = auto_time_subtitles(
            Path::new("unused"),
            "Hi this is a longer first caption.\nShort second.",
            3.0,
            9.0,
            false,
            &AtomicBool::new(false),
            &|fraction| progress.set(fraction),
        )
        .unwrap();
        assert_eq!(progress.get(), Some(1.0));
        assert_eq!(cues.len(), 2);
        let first = &cues[0];
        let second = &cues[1];
        assert_eq!(first.start, 3.0);
        assert!((first.end - second.start).abs() < 0.001);
        assert!(first.end - first.start > second.end - second.start);
        assert_eq!(second.end, 9.0);
        assert!(auto_time_subtitles(
            Path::new("unused"),
            "Hello",
            0.0,
            2.0,
            false,
            &AtomicBool::new(true),
            &|_| {},
        )
        .is_err());
    }

    #[test]
    fn ffmpeg_finds_audio_pauses_and_renders_only_the_trimmed_caption_window() {
        if !command("ffmpeg")
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
        {
            eprintln!("Install FFmpeg to run the subtitle integration check.");
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("caption timing & pauses.mp4");
        let status = command("ffmpeg")
            .args([
                "-nostdin", "-loglevel", "error", "-f", "lavfi", "-i",
                "color=c=black:s=320x180:r=24:d=4", "-f", "lavfi", "-i",
                "aevalsrc=exprs='if(between(t,0.5,1.2)+between(t,2.5,3.2),0.7*sin(2*PI*440*t),0)':s=16000:d=4",
                "-c:v", "libx264", "-c:a", "aac",
            ])
            .arg(&source)
            .status()
            .unwrap();
        assert!(status.success());

        let cancel = AtomicBool::new(false);
        let timed = auto_time_subtitles(
            &source,
            "First caption\nOutro caption",
            0.1,
            3.75,
            true,
            &cancel,
            &|_| {},
        )
        .unwrap();
        assert_eq!(timed.len(), 2);
        for (caption, expected) in timed.iter().zip([(0.5, 1.2), (2.5, 3.2)]) {
            assert!((caption.start - expected.0).abs() < 0.1, "{caption:?}");
            assert!((caption.end - expected.1).abs() < 0.1, "{caption:?}");
        }

        let clip = ClipRange {
            start: 1.0,
            end: 3.0,
            aspect: Aspect::Original,
        };
        let ass = build_ass(&[cue(1.4, 2.2, "Éire & Malta")], clip.start, clip.end, 1280)
            .unwrap()
            .unwrap();
        std::fs::write(temp.path().join("captions.ass"), ass).unwrap();
        let rendered = temp.path().join("caption render.mp4");
        export(
            &source,
            &rendered,
            &clip,
            Some(temp.path()),
            &cancel,
            &|_| {},
        )
        .unwrap();

        let brightest_pixel = |time: &str| {
            let frame = command("ffmpeg")
                .args(["-nostdin", "-loglevel", "error", "-ss", time, "-i"])
                .arg(&rendered)
                .args([
                    "-frames:v",
                    "1",
                    "-pix_fmt",
                    "gray",
                    "-f",
                    "rawvideo",
                    "pipe:1",
                ])
                .output()
                .unwrap();
            assert!(frame.status.success());
            assert_eq!(frame.stdout.len(), 320 * 180);
            frame.stdout.into_iter().max().unwrap()
        };
        assert!(brightest_pixel("0.1") < 32);
        assert!(brightest_pixel("0.7") > 150);
        assert!(brightest_pixel("1.5") < 32);
    }
}
