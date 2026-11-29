use serde_json::Value;
use std::{
    env, fmt, fs,
    io::{self, BufRead, BufReader, Read},
    net::{Ipv4Addr, Ipv6Addr},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use url::{Host, Url};

const VIDEO_FORMATS: &str = "mov,matroska,webm,avi,asf,mpeg,ogg,mpegts,flv";
const STREAM_FORMATS: &str = "hls,dash,mpegts,mov,matroska,webm,flv,aac,mp3,ogg";
const NETWORK_PROTOCOLS: &str = "http,https,tcp,tls,crypto";
const VIDEO_SELECTION: &str = "bv*[vcodec^=avc1][height<=1080]+ba[acodec^=mp4a]/b[vcodec^=avc1][height<=1080]/bv*[height<=1080]+ba/b[height<=1080]/b/bv";
const LIVE_SELECTION: &str = "b[vcodec^=avc1][height<=1080]/b[height<=1080]/b/bv";
const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;
const LINK_TIMEOUT: Duration = Duration::from_secs(90 * 60);

#[derive(Debug)]
pub struct ImportedLink {
    pub filename: PathBuf,
    pub name: String,
    pub provider: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LinkImportError {
    Cancelled,
    Failed(String),
}

impl fmt::Display for LinkImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("Link import canceled."),
            Self::Failed(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for LinkImportError {}

fn failure(message: &str) -> LinkImportError {
    LinkImportError::Failed(message.into())
}

#[derive(Debug, PartialEq, Eq)]
enum LinkKind {
    Platform(&'static str),
    Video(&'static str),
    Manifest,
}

const PLATFORMS: &[(&str, &[&str])] = &[
    (
        "YouTube",
        &["youtube.com", "youtu.be", "youtube-nocookie.com"],
    ),
    ("Twitch", &["twitch.tv"]),
    ("Kick", &["kick.com"]),
    ("TikTok", &["tiktok.com"]),
    ("Instagram", &["instagram.com", "instagr.am"]),
    ("Facebook", &["facebook.com", "fb.watch", "fb.com"]),
    ("X", &["x.com", "twitter.com"]),
    ("Vimeo", &["vimeo.com"]),
    ("Dailymotion", &["dailymotion.com", "dai.ly"]),
    ("Rumble", &["rumble.com"]),
    ("Bilibili", &["bilibili.com", "bilibili.tv", "b23.tv"]),
    ("Reddit", &["reddit.com", "redd.it"]),
    ("Bluesky", &["bsky.app"]),
];

fn public_ipv4(address: Ipv4Addr) -> bool {
    let [first, second, _, _] = address.octets();
    !address.is_private()
        && !address.is_loopback()
        && !address.is_link_local()
        && !address.is_multicast()
        && !address.is_broadcast()
        && !address.is_documentation()
        && first != 0
        && first < 240
        && !(first == 100 && (64..=127).contains(&second))
        && !(first == 198 && (18..=19).contains(&second))
}

fn public_ipv6(address: Ipv6Addr) -> bool {
    if let Some(mapped) = address.to_ipv4_mapped() {
        return public_ipv4(mapped);
    }
    // Public unicast addresses are allocated from 2000::/3.
    let segments = address.segments();
    segments[0] & 0xe000 == 0x2000 && !(segments[0] == 0x2001 && segments[1] == 0x0db8)
}

fn public_http_url(raw: &str) -> Result<Url, LinkImportError> {
    let raw = raw.trim();
    if raw.len() > 16_384 || raw.chars().any(char::is_control) {
        return Err(failure("Paste a valid public video or stream link."));
    }
    let mut url =
        Url::parse(raw).map_err(|_| failure("Paste a valid public video or stream link."))?;
    let public_host = match url.host() {
        Some(Host::Domain(host)) => {
            let host = host.trim_end_matches('.');
            host.contains('.')
                && ![".localhost", ".local", ".internal", ".lan", ".home.arpa"]
                    .iter()
                    .any(|suffix| host.ends_with(suffix))
        }
        Some(Host::Ipv4(address)) => public_ipv4(address),
        Some(Host::Ipv6(address)) => public_ipv6(address),
        None => false,
    };
    if !matches!(url.scheme(), "http" | "https")
        || !public_host
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(failure(
            "Use a public HTTP or HTTPS link without sign-in details.",
        ));
    }
    url.set_fragment(None);
    Ok(url)
}

fn classify(url: &Url) -> Result<LinkKind, LinkImportError> {
    let source_path = url.path().to_ascii_lowercase();
    if let Some((_, extension)) = source_path.rsplit_once('.') {
        match extension {
            "m3u8" | "mpd" => return Ok(LinkKind::Manifest),
            "mp4" | "m4v" | "mov" => return Ok(LinkKind::Video("mp4")),
            "webm" => return Ok(LinkKind::Video("webm")),
            "mkv" | "avi" | "wmv" | "mpeg" | "mpg" | "mts" | "m2ts" | "ts" | "ogv" | "flv" => {
                return Ok(LinkKind::Video("mkv"))
            }
            _ => {}
        }
    }

    let host = url.host_str().unwrap_or_default().trim_end_matches('.');
    for (provider, domains) in PLATFORMS {
        if domains.iter().any(|&domain| {
            host == domain
                || host
                    .strip_suffix(domain)
                    .is_some_and(|prefix| prefix.ends_with('.'))
        }) {
            return Ok(LinkKind::Platform(provider));
        }
    }

    Err(failure(
        "Use an individual link from a supported platform, a direct video file, or an HLS or DASH stream.",
    ))
}

fn no_console(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    #[cfg(not(windows))]
    let _ = command;
}

fn stop_process(child: &mut Child) {
    #[cfg(windows)]
    if let Some(system_root) = env::var_os("SystemRoot") {
        let mut kill = Command::new(PathBuf::from(system_root).join("System32/taskkill.exe"));
        no_console(&mut kill);
        let _ = kill
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(unix)]
    {
        let _ = Command::new("/bin/kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn run_process(
    mut command: Command,
    missing_tool: &str,
    process_failure: &str,
    timeout: Duration,
    cancelled: &AtomicBool,
    on_line: &mut dyn FnMut(&str),
) -> Result<(), LinkImportError> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(LinkImportError::Cancelled);
    }

    no_console(&mut command);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env_remove("FFREPORT")
        .spawn()
        .map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                failure(missing_tool)
            } else {
                failure(process_failure)
            }
        })?;
    let stdout = child.stdout.take().expect("stdout is piped");
    let (sender, receiver) = mpsc::sync_channel(16);

    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut line = Vec::new();
            let mut limited = (&mut reader).take((MAX_LINE_BYTES + 1) as u64);
            match limited.read_until(b'\n', &mut line) {
                Ok(0) => break,
                Ok(size) if size <= MAX_LINE_BYTES => {
                    if sender.send(Ok(line)).is_err() {
                        break;
                    }
                }
                _ => {
                    let _ = sender.send(Err(()));
                    break;
                }
            }
        }
    });

    let started = Instant::now();
    let mut exited: Option<(ExitStatus, Instant)> = None;
    loop {
        if cancelled.load(Ordering::Relaxed) {
            stop_process(&mut child);
            return Err(LinkImportError::Cancelled);
        }
        if started.elapsed() >= timeout {
            stop_process(&mut child);
            return Err(failure(
                "The source did not finish in time. Try a shorter recording or a different link.",
            ));
        }
        if exited.is_none() {
            match child.try_wait() {
                Ok(Some(status)) => exited = Some((status, Instant::now())),
                Ok(None) => {}
                Err(_) => {
                    stop_process(&mut child);
                    return Err(failure(process_failure));
                }
            }
        }

        match receiver.recv_timeout(Duration::from_millis(50)) {
            Ok(Ok(bytes)) => on_line(String::from_utf8_lossy(&bytes).trim_end()),
            Ok(Err(())) => {
                stop_process(&mut child);
                return Err(failure("The source returned unreadable data."));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if exited.is_some() {
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if exited.is_some_and(|(_, ended)| ended.elapsed() >= Duration::from_secs(1)) {
                    break;
                }
            }
        }
    }

    if exited.is_some_and(|(status, _)| status.success()) {
        Ok(())
    } else {
        Err(failure(process_failure))
    }
}

fn tool(configured_name: &str, default_name: &str) -> Command {
    Command::new(env::var_os(configured_name).unwrap_or_else(|| default_name.into()))
}

fn downloader(directory: &Path) -> Command {
    let mut command = tool("AUTOCLIPPER_YTDLP", "yt-dlp");
    command.current_dir(directory).args([
        "--ignore-config",
        "--no-plugin-dirs",
        "--no-cache-dir",
        "--no-cookies",
        "--no-cookies-from-browser",
        "--use-extractors",
        "default,-generic",
        "--no-mark-watched",
        "--no-playlist",
        "--playlist-items",
        "1",
        "--js-runtimes",
        "node",
        "--no-remote-components",
        "--socket-timeout",
        "15",
        "--retries",
        "2",
        "--fragment-retries",
        "2",
        "--abort-on-error",
        "--abort-on-unavailable-fragments",
        "--no-mtime",
    ]);
    if let Some(ffmpeg) = env::var_os("AUTOCLIPPER_FFMPEG") {
        command.arg("--ffmpeg-location").arg(ffmpeg);
    }
    command
}

const YTDLP_MISSING: &str =
    "Install yt-dlp to import a platform link. Put yt-dlp on your PATH and restart AutoClipper.";
const PLATFORM_FAILED: &str = "This link could not be read. Check that it is a public individual video or stream, and that yt-dlp is up to date.";

fn platform_metadata(
    url: &Url,
    directory: &Path,
    live: bool,
    cancelled: &AtomicBool,
) -> Result<Value, LinkImportError> {
    let mut command = downloader(directory);
    command.args([
        "--dump-single-json",
        "--skip-download",
        "-f",
        if live {
            LIVE_SELECTION
        } else {
            VIDEO_SELECTION
        },
        "--",
        url.as_str(),
    ]);
    let mut metadata = None;
    run_process(
        command,
        YTDLP_MISSING,
        PLATFORM_FAILED,
        Duration::from_secs(45),
        cancelled,
        &mut |line| {
            if line.starts_with('{') {
                metadata = serde_json::from_str::<Value>(line).ok();
            }
        },
    )?;
    let metadata = metadata.ok_or_else(|| failure(PLATFORM_FAILED))?;
    if metadata.get("entries").is_some() {
        return Err(failure("Paste a link to one video or stream."));
    }
    Ok(metadata)
}

fn platform_live(metadata: &Value) -> Result<bool, LinkImportError> {
    match metadata.get("live_status").and_then(Value::as_str) {
        Some("is_live") => Ok(true),
        Some("is_upcoming") => Err(failure("The stream has not started yet.")),
        Some("post_live") => Err(failure(
            "The stream ended and its replay is still processing.",
        )),
        _ => Ok(metadata.get("is_live").and_then(Value::as_bool) == Some(true)),
    }
}

fn request_headers(metadata: &Value) -> String {
    let mut headers = String::new();
    if let Some(available) = metadata.get("http_headers").and_then(Value::as_object) {
        for (key, value) in available {
            let allowed = [
                "Accept",
                "Accept-Language",
                "Origin",
                "Referer",
                "User-Agent",
            ];
            let Some(value) = value.as_str() else {
                continue;
            };
            if allowed.iter().any(|name| key.eq_ignore_ascii_case(name))
                && value.len() <= 4096
                && !value.chars().any(char::is_control)
            {
                headers.push_str(key);
                headers.push_str(": ");
                headers.push_str(value);
                headers.push_str("\r\n");
            }
        }
    }
    headers
}

fn check_completed_file(filename: PathBuf) -> Result<PathBuf, LinkImportError> {
    let exists = fs::symlink_metadata(&filename).is_ok_and(|file| file.is_file() && file.len() > 0);
    if exists {
        Ok(filename)
    } else {
        Err(failure("The source did not produce a complete video file."))
    }
}

fn capture_url(
    url: &Url,
    directory: &Path,
    extension: &str,
    duration: Option<u32>,
    headers: &str,
    cancelled: &AtomicBool,
    on_progress: &dyn Fn(Option<f64>),
) -> Result<PathBuf, LinkImportError> {
    let filename = directory.join(format!("source.{extension}"));
    let mut command = tool("AUTOCLIPPER_FFMPEG", "ffmpeg");
    command.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-n",
        "-progress",
        "pipe:1",
        "-rw_timeout",
        "15000000",
        "-protocol_whitelist",
        NETWORK_PROTOCOLS,
        "-format_whitelist",
        if duration.is_some() {
            STREAM_FORMATS
        } else {
            VIDEO_FORMATS
        },
    ]);
    if url.scheme() == "https" {
        command.args(["-tls_verify", "1"]);
    }
    if !headers.is_empty() {
        command.args(["-headers", headers]);
    }
    command.args(["-i", url.as_str()]);
    if let Some(seconds) = duration {
        command.args(["-t", &seconds.to_string()]);
    }
    command.args([
        "-map",
        "0:V:0",
        "-map",
        "0:a:0?",
        "-c",
        "copy",
        "-map_metadata",
        "-1",
        "-map_metadata:s",
        "-1",
        "-map_chapters",
        "-1",
    ]);
    if extension == "mp4" {
        command.args(["-movflags", "+faststart"]);
    }
    command.arg(&filename);

    let timeout = duration.map_or(LINK_TIMEOUT, |seconds| {
        Duration::from_secs(u64::from(seconds) + 45)
    });
    run_process(
        command,
        "Install FFmpeg and make sure ffmpeg is on your PATH.",
        "The video could not be copied. Check that the link is public and still available.",
        timeout,
        cancelled,
        &mut |line| {
            if let Some(seconds) = duration {
                if let Some(elapsed) = line
                    .strip_prefix("out_time_us=")
                    .and_then(|s| s.parse::<f64>().ok())
                {
                    on_progress(Some(
                        (elapsed / (f64::from(seconds) * 1_000_000.0)).clamp(0.0, 0.99),
                    ));
                }
            }
        },
    )?;
    check_completed_file(filename)
}

fn download_video(
    url: &Url,
    directory: &Path,
    cancelled: &AtomicBool,
    on_progress: &dyn Fn(Option<f64>),
) -> Result<PathBuf, LinkImportError> {
    let mut command = downloader(directory);
    command.args([
        "--match-filter",
        "!is_live & !is_upcoming",
        "-f",
        VIDEO_SELECTION,
        "--merge-output-format",
        "mp4/mkv",
        "--max-filesize",
        "8G",
        "--no-overwrites",
        "--newline",
        "--progress",
        "--progress-template",
        "download:clip-progress:%(progress._percent_str)s",
        "-o",
        "source.%(ext)s",
        "--",
        url.as_str(),
    ]);
    let mut progress = 0.0_f64;
    run_process(
        command,
        YTDLP_MISSING,
        "The platform did not provide a downloadable public video. Check the link, yt-dlp, and available disk space.",
        LINK_TIMEOUT,
        cancelled,
        &mut |line| {
            if let Some(percent) = line.strip_prefix("clip-progress:").and_then(|value| {
                value.trim().strip_suffix('%')?.trim().parse::<f64>().ok()
            }) {
                let fraction = (percent / 100.0).clamp(0.0, 0.99);
                if fraction > progress {
                    progress = fraction;
                    on_progress(Some(fraction));
                }
            }
        },
    )?;

    // A unique working directory and fixed output stem keep source names out of filesystem paths.
    for extension in [
        "mp4", "webm", "mkv", "mov", "m4v", "avi", "flv", "ts", "ogg", "ogv",
    ] {
        let candidate = directory.join(format!("source.{extension}"));
        if let Ok(filename) = check_completed_file(candidate) {
            return Ok(filename);
        }
    }
    Err(failure(
        "The video was unavailable or exceeds the link import size limit.",
    ))
}

fn display_title(raw: Option<&str>, fallback: &str) -> String {
    let title: String = raw
        .unwrap_or_default()
        .chars()
        .filter(|character| !character.is_control())
        .take(160)
        .collect();
    if title.trim().is_empty() {
        fallback.into()
    } else {
        title.trim().into()
    }
}

/// `directory` is a unique job directory. The caller owns cleanup of unsuccessful jobs.
pub fn import_link(
    raw_url: &str,
    directory: &Path,
    live: bool,
    live_seconds: u32,
    cancelled: &AtomicBool,
    on_progress: &dyn Fn(Option<f64>),
) -> Result<ImportedLink, LinkImportError> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(LinkImportError::Cancelled);
    }
    let url = public_http_url(raw_url)?;
    let kind = classify(&url)?;
    if live && !(10..=300).contains(&live_seconds) {
        return Err(failure(
            "Choose a stream recording length from 10 to 300 seconds.",
        ));
    }
    on_progress(None);

    let (filename, name, provider) = match kind {
        LinkKind::Video(extension) => {
            if live {
                return Err(failure("Choose Video for a direct media file."));
            }
            let filename =
                capture_url(&url, directory, extension, None, "", cancelled, on_progress)?;
            let name = display_title(
                url.path_segments().and_then(Iterator::last),
                "Imported video",
            );
            (filename, name, "Direct link")
        }
        LinkKind::Manifest => {
            if !live {
                return Err(failure(
                    "Choose Live and a recording length for HLS or DASH links.",
                ));
            }
            let filename = capture_url(
                &url,
                directory,
                "mp4",
                Some(live_seconds),
                "",
                cancelled,
                on_progress,
            )?;
            (filename, "Stream recording".into(), "Direct stream")
        }
        LinkKind::Platform(provider) => {
            let metadata = platform_metadata(&url, directory, live, cancelled)?;
            let is_live = platform_live(&metadata)?;
            if is_live != live {
                let message = if is_live {
                    "This stream is live. Choose Live and a recording length."
                } else {
                    "This source is a video or replay. Choose Video."
                };
                return Err(failure(message));
            }
            let title = display_title(
                metadata.get("title").and_then(Value::as_str),
                "Imported video",
            );
            let filename = if live {
                let stream = metadata
                    .get("url")
                    .and_then(Value::as_str)
                    .ok_or_else(|| failure("The platform did not provide a public stream URL."))?;
                let stream_url = public_http_url(stream)?;
                capture_url(
                    &stream_url,
                    directory,
                    "mp4",
                    Some(live_seconds),
                    &request_headers(&metadata),
                    cancelled,
                    on_progress,
                )?
            } else {
                download_video(&url, directory, cancelled, on_progress)?
            };
            (filename, title, provider)
        }
    };

    if cancelled.load(Ordering::Relaxed) {
        return Err(LinkImportError::Cancelled);
    }
    on_progress(Some(1.0));
    Ok(ImportedLink {
        filename,
        name,
        provider: provider.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_platforms_and_direct_media_without_trusting_similar_hosts() {
        for (provider, domains) in PLATFORMS {
            let url = public_http_url(&format!("https://www.{}/video/abc", domains[0])).unwrap();
            assert_eq!(classify(&url).unwrap(), LinkKind::Platform(provider));
        }
        let direct =
            public_http_url("https://media.example.org/video.MP4?temporary=123#fragment").unwrap();
        assert_eq!(classify(&direct).unwrap(), LinkKind::Video("mp4"));
        assert!(direct.fragment().is_none());
        let live = public_http_url("https://media.example.org/hls/index.m3u8").unwrap();
        assert_eq!(classify(&live).unwrap(), LinkKind::Manifest);
        for impostor in [
            "https://notyoutube.com/watch?v=x",
            "https://youtube.com.example.org/watch?v=x",
        ] {
            assert!(classify(&public_http_url(impostor).unwrap()).is_err());
        }
    }

    #[test]
    fn rejects_non_http_private_and_credentialed_links() {
        for bad in [
            "file:///test.mp4",
            "ftp://example.org/video.mp4",
            "https://user:password@example.org/video.mp4",
            "http://127.0.0.1/video.mp4",
            "http://[::ffff:127.0.0.1]/video.mp4",
            "http://192.168.1.1/video.mp4",
            "http://localhost/video.mp4",
        ] {
            assert!(public_http_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn enforces_live_duration_and_mode_before_network_access() {
        let cancel = AtomicBool::new(false);
        let dir = Path::new(".");
        let progress = |_: Option<f64>| {};
        assert!(matches!(
            import_link("https://example.org/live.m3u8", dir, false, 60, &cancel, &progress),
            Err(LinkImportError::Failed(message)) if message.contains("Choose Live")
        ));
        assert!(matches!(
            import_link("https://example.org/live.m3u8", dir, true, 301, &cancel, &progress),
            Err(LinkImportError::Failed(message)) if message.contains("10 to 300 seconds")
        ));
        cancel.store(true, Ordering::Relaxed);
        assert!(matches!(
            import_link(
                "https://example.org/live.m3u8",
                dir,
                true,
                60,
                &cancel,
                &progress
            ),
            Err(LinkImportError::Cancelled)
        ));
    }

    #[test]
    fn forwards_only_expected_playback_headers_and_checks_live_status() {
        let metadata = serde_json::json!({
            "live_status": "is_live",
            "http_headers": {
                "Referer": "https://example.org/video",
                "Authorization": "not forwarded",
                "Cookie": "not forwarded",
                "User-Agent": "nested\r\nHeader: bad"
            }
        });
        assert!(platform_live(&metadata).unwrap());
        assert_eq!(
            request_headers(&metadata),
            "Referer: https://example.org/video\r\n"
        );
        assert!(!platform_live(&serde_json::json!({"live_status": "was_live"})).unwrap());
        assert!(platform_live(&serde_json::json!({"live_status": "is_upcoming"})).is_err());
    }
}
