# AutoClipper

AutoClipper is a free, MIT-licensed desktop editor with a Rust backend and a Tauri interface. Trim recordings, find loud moments, add subtitles, and export clips as original-aspect, vertical 9:16, or square MP4s.

## Install on Windows

Run the Windows x64 setup executable from the release. Setup can download Microsoft Edge WebView2 if Windows doesn't already have it. Install FFmpeg and FFprobe with `libx264` and `libass`, which the Windows Essentials build includes. Open a new terminal and check `ffmpeg -version` and `ffprobe -version`, then restart the app. [Tauri Windows installer](https://v2.tauri.app/distribute/windows-installer/) · [Windows Essentials build](https://www.gyan.dev/ffmpeg/builds/#release-builds)

```powershell
winget install "FFmpeg (Essentials Build)"
```

For platform pages, install the current official `yt-dlp.exe` and put it on your `PATH`. Direct media-file links and direct live manifests use FFmpeg. Some YouTube links also need a supported JavaScript runtime such as Deno. [yt-dlp releases](https://github.com/yt-dlp/yt-dlp/releases) · [YouTube runtime setup](https://github.com/yt-dlp/yt-dlp/wiki/EJS)

Optional executable overrides are `AUTOCLIPPER_FFMPEG`, `AUTOCLIPPER_FFPROBE`, and `AUTOCLIPPER_YTDLP`. Set each to the full path of the corresponding executable in the environment that launches the app.

## Import and clip

1. Open a local recording or choose **Import link**. Choose **Video** for an on-demand video or replay, or **Live** to capture 15, 30, 60, 120, or 300 seconds of an active stream. Direct HLS and DASH manifests use Live mode. Choose a downloadable file URL for a direct on-demand import.
2. Set in and out points on the timeline or apply an audio-peak suggestion. The app can preview formats supported by your system's WebView, such as H.264 MP4. Other formats may still be editable and exportable.
3. Choose an output aspect ratio and export the selected interval. Vertical and square exports use a centered crop.

Platform-link import uses public yt-dlp extractors for services including YouTube, Twitch, Kick, TikTok, Instagram, Facebook, X, Vimeo, Dailymotion, Rumble, Bilibili, Reddit, and Bluesky. Availability varies by link, geography, current extractor support, and what the service permits. Use a link only when you have the necessary rights and the source permits the download or recording. If a platform offers an official file download for your material, you can open that file locally. [yt-dlp supported sites](https://github.com/yt-dlp/yt-dlp/blob/master/supportedsites.md) · [YouTube terms](https://www.youtube.com/t/terms) · [Twitch terms](https://legal.twitch.com/en/legal/terms-of-service/)

## Save a project

Use **Projects** to start a blank project or reopen one. Save to keep the source, trim points, aspect ratio, and subtitles. A local project references the original file. If it moves, open the project and relink to that video. Link imports are copied into the app's local media folder so projects can reopen them offline.

On Windows, project records and downloaded copies are under `%LOCALAPPDATA%\org.autoclipper.desktop`. Back up the project records and their source files together. Nothing in that folder is part of the source repository or installer.

## Add subtitles

- Write and time cues by hand or import a UTF-8 or BOM-marked UTF-16 SRT or WebVTT file.
- Paste an existing transcript to estimate timing within the selected clip. The app uses pauses in the audio when available, with text pacing as a fallback. Review the suggested timings and adjust them in the editor. This feature uses no AI and cannot transcribe speech.
- Save a separate SRT with timestamps relative to the clip, or turn on **Burn into MP4** before export.

## Develop and package

Install stable Rust, Node.js, the Windows C++ build tools, and WebView2. Install FFmpeg and FFprobe to exercise the media tests, which generate their own footage. [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)

```sh
npm ci
npm start
npm test
npm run package
```

The package command builds an unsigned Windows x64 installer under `src-tauri/target/release/bundle/nsis/` and includes the [Rust dependency notices](notices/THIRD_PARTY_NOTICES.txt). FFmpeg, FFprobe, and yt-dlp are separate dependencies with their own licenses. [FFmpeg licensing](https://ffmpeg.org/legal.html) · [yt-dlp licensing](https://github.com/yt-dlp/yt-dlp#license)

## Policies

[Privacy policy](policies/privacy.txt) · [Terms of use](policies/terms.txt) · [MIT License](LICENSE)
