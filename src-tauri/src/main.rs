#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod link_import;
mod media;
mod projects;
mod subtitles;

use media::{Aspect, ClipRange, Metadata};
use projects::{Library, ProjectState, ProjectSummary, StoredSource};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use subtitles::Cue;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use uuid::Uuid;

const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mov", "webm", "mkv", "avi", "wmv", "mpeg", "mpg", "mts", "m2ts", "ts", "ogv",
    "flv",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum JobKind {
    Import,
    ClipExport,
    Suggestions,
    Other,
}

struct Job {
    kind: JobKind,
    canceled: Arc<AtomicBool>,
}

#[derive(Clone)]
struct LoadedSource {
    path: PathBuf,
    view: SourceView,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SourceView {
    name: String,
    #[serde(flatten)]
    metadata: Metadata,
    preview_path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<String>,
}

#[derive(Default)]
struct Selection {
    reference: Option<StoredSource>,
    loaded: Option<LoadedSource>,
}

#[derive(Default)]
struct Editor {
    selection: Mutex<Selection>,
    job: Mutex<Option<Job>>,
    dirty: AtomicBool,
    closing: AtomicBool,
    allow_close: AtomicBool,
}

type Shared = Arc<Editor>;

struct JobGuard(Shared);

impl Drop for JobGuard {
    fn drop(&mut self) {
        *self.0.job.lock().expect("editor job") = None;
    }
}

async fn run<T: Send + 'static>(
    state: State<'_, Shared>,
    kind: JobKind,
    task: impl FnOnce(Shared, &AtomicBool) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let editor = state.inner().clone();
    let canceled = Arc::new(AtomicBool::new(false));
    {
        let mut job = editor.job.lock().expect("editor job");
        if editor.closing.load(Ordering::Relaxed) || job.is_some() {
            return Err("Wait for the current operation to finish.".into());
        }
        *job = Some(Job {
            kind,
            canceled: canceled.clone(),
        });
    }
    let guard = JobGuard(editor.clone());
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        task(editor, &canceled)
    })
    .await
    .map_err(|_| "The operation could not be completed.".to_string())?
}

fn cancel_job(editor: &Editor, kind: JobKind) {
    if let Some(job) = editor
        .job
        .lock()
        .expect("editor job")
        .as_ref()
        .filter(|job| job.kind == kind)
    {
        job.canceled.store(true, Ordering::Relaxed);
    }
}

fn report<'a>(app: &'a AppHandle, event: &'static str) -> impl Fn(Option<f64>) + 'a {
    move |value| {
        let _ = app.emit(event, value);
    }
}

fn app_data(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_local_data_dir()
        .map_err(|_| "The app’s local data folder is unavailable.".into())
}

fn is_drive_path(path: &Path) -> bool {
    path.is_absolute() && !(cfg!(windows) && path.to_string_lossy().starts_with("\\\\"))
}

fn canonical_video(path: &Path) -> Result<PathBuf, String> {
    if !is_drive_path(path) {
        return Err("Choose a video from a local drive.".into());
    }
    let path = dunce::canonicalize(path)
        .map_err(|_| "The video could not be opened from its current location.")?;
    if !is_drive_path(&path) || !path.is_file() {
        return Err("Choose a regular video file from a local drive.".into());
    }
    Ok(path)
}

fn filename(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Video".into())
}

fn load_source(
    app: &AppHandle,
    stored: &StoredSource,
    root: &Path,
    canceled: &AtomicBool,
) -> Result<LoadedSource, String> {
    let stored_path = stored
        .path(&root.join("media"))
        .ok_or("The saved video path is invalid.")?;
    let path = canonical_video(&stored_path)?;
    if matches!(stored, StoredSource::Managed { .. }) {
        let managed = dunce::canonicalize(root.join("media"))
            .map_err(|_| "The imported media folder is unavailable.")?;
        if !path.starts_with(managed) {
            return Err("The imported video has moved outside the app’s media folder.".into());
        }
    }
    let metadata = media::probe(&path, canceled)?;
    app.asset_protocol_scope()
        .allow_file(&path)
        .map_err(|_| "The app could not open this video for preview.")?;
    let (name, provider) = match stored {
        StoredSource::File { path } => (filename(path), None),
        StoredSource::Managed { name, provider, .. } => (name.clone(), Some(provider.clone())),
    };
    let view = SourceView {
        name,
        metadata,
        preview_path: path.clone(),
        provider,
    };
    Ok(LoadedSource { path, view })
}

fn select(editor: &Editor, reference: Option<StoredSource>, loaded: Option<LoadedSource>) {
    *editor.selection.lock().expect("editor selection") = Selection { reference, loaded };
}

fn current_source(editor: &Editor) -> Result<LoadedSource, String> {
    editor
        .selection
        .lock()
        .expect("editor selection")
        .loaded
        .clone()
        .ok_or_else(|| "Open a video first.".into())
}

fn import_file(
    app: &AppHandle,
    editor: &Editor,
    path: PathBuf,
    canceled: &AtomicBool,
) -> Result<Option<SourceView>, String> {
    let path = canonical_video(&path)?;
    let stored = StoredSource::File { path };
    let loaded = load_source(app, &stored, &app_data(app)?, canceled)?;
    if canceled.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let view = loaded.view.clone();
    select(editor, Some(stored), Some(loaded));
    Ok(Some(view))
}

#[tauri::command]
async fn open_video(
    app: AppHandle,
    state: State<'_, Shared>,
) -> Result<Option<SourceView>, String> {
    run(state, JobKind::Other, move |editor, canceled| {
        let pick = app
            .dialog()
            .file()
            .set_title("Open video")
            .add_filter("Video files", VIDEO_EXTENSIONS)
            .add_filter("All files", &["*"])
            .blocking_pick_file();
        let Some(pick) = pick else {
            return Ok(None);
        };
        import_file(
            &app,
            &editor,
            pick.into_path().map_err(|_| "Choose a local video file.")?,
            canceled,
        )
    })
    .await
}

#[tauri::command]
async fn import_dropped_video(
    app: AppHandle,
    state: State<'_, Shared>,
    path: PathBuf,
) -> Result<Option<SourceView>, String> {
    run(state, JobKind::Other, move |editor, canceled| {
        import_file(&app, &editor, path, canceled)
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum ImportMode {
    Video,
    Live,
}

#[derive(Deserialize)]
struct LinkRequest {
    url: String,
    mode: ImportMode,
    duration: Option<u32>,
    permission: bool,
}

#[tauri::command]
async fn import_url(
    app: AppHandle,
    state: State<'_, Shared>,
    request: LinkRequest,
) -> Result<Option<SourceView>, String> {
    run(state, JobKind::Import, move |editor, canceled| {
        if !request.permission {
            return Err("Confirm that you have permission to import this media.".into());
        }
        let root = app_data(&app)?;
        let media_dir = root.join("media");
        fs::create_dir_all(&media_dir)
            .map_err(|_| "The local media folder could not be created.")?;
        let directory = tempfile::Builder::new()
            .prefix("import-")
            .tempdir_in(&media_dir)
            .map_err(|_| "The local import folder could not be created.")?;
        let live = matches!(request.mode, ImportMode::Live);
        let imported = match link_import::import_link(
            &request.url,
            directory.path(),
            live,
            request.duration.unwrap_or(60),
            canceled,
            &report(&app, "autoclip:import-progress"),
        ) {
            Ok(imported) => imported,
            Err(link_import::LinkImportError::Cancelled) => return Ok(None),
            Err(error) => return Err(error.to_string()),
        };
        let stored = StoredSource::Managed {
            folder: filename(directory.path()),
            filename: filename(&imported.filename),
            name: imported.name,
            provider: imported.provider,
        };
        let loaded = match load_source(&app, &stored, &root, canceled) {
            Ok(loaded) => loaded,
            Err(_) if canceled.load(Ordering::Relaxed) => return Ok(None),
            Err(error) => return Err(error),
        };
        if canceled.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let _ = directory.keep();
        let view = loaded.view.clone();
        select(&editor, Some(stored), Some(loaded));
        Ok(Some(view))
    })
    .await
}

#[tauri::command]
fn cancel_import(state: State<'_, Shared>) {
    cancel_job(state.inner(), JobKind::Import);
}

#[tauri::command]
async fn suggest_clips(
    app: AppHandle,
    state: State<'_, Shared>,
    clip_length: Option<f64>,
) -> Result<Option<Vec<media::Suggestion>>, String> {
    run(state, JobKind::Suggestions, move |editor, canceled| {
        let source = current_source(&editor)?;
        let length = clip_length.unwrap_or(30.0);
        if !length.is_finite() || !(1.0..=120.0).contains(&length) {
            return Err("Choose a suggestion length from 1 to 120 seconds.".into());
        }
        let result = media::suggest(
            &source.path,
            &source.view.metadata,
            length,
            canceled,
            &report(&app, "autoclip:suggestion-progress"),
        );
        if canceled.load(Ordering::Relaxed) {
            Ok(None)
        } else {
            result.map(Some)
        }
    })
    .await
}

#[tauri::command]
fn cancel_suggestions(state: State<'_, Shared>) {
    cancel_job(state.inner(), JobKind::Suggestions);
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectRequest {
    name: String,
    #[serde(default)]
    state: ProjectState,
    #[serde(default)]
    start_fresh: bool,
}

#[derive(Deserialize)]
struct SaveProjectRequest {
    id: Uuid,
    name: Option<String>,
    state: ProjectState,
}

fn project_snapshot(
    editor: &Editor,
    state: ProjectState,
) -> Result<(ProjectState, Option<StoredSource>), String> {
    let selection = editor.selection.lock().expect("editor selection");
    let duration = selection
        .loaded
        .as_ref()
        .map(|source| source.view.metadata.duration);
    Ok((state.validate(duration)?, selection.reference.clone()))
}

#[tauri::command]
async fn create_project(
    app: AppHandle,
    state: State<'_, Shared>,
    request: ProjectRequest,
) -> Result<ProjectSummary, String> {
    run(state, JobKind::Other, move |editor, _| {
        let library = Library::open(&app_data(&app)?)?;
        if request.start_fresh {
            let summary = library.create(&request.name, ProjectState::default(), None)?;
            select(&editor, None, None);
            Ok(summary)
        } else {
            let (state, reference) = project_snapshot(&editor, request.state)?;
            library.create(&request.name, state, reference)
        }
    })
    .await
}

#[tauri::command]
async fn save_project(
    app: AppHandle,
    state: State<'_, Shared>,
    request: SaveProjectRequest,
) -> Result<ProjectSummary, String> {
    run(state, JobKind::Other, move |editor, _| {
        let library = Library::open(&app_data(&app)?)?;
        let (state, reference) = project_snapshot(&editor, request.state)?;
        library.save(request.id, request.name.as_deref(), state, reference)
    })
    .await
}

#[tauri::command]
async fn list_projects(
    app: AppHandle,
    state: State<'_, Shared>,
) -> Result<Vec<ProjectSummary>, String> {
    run(state, JobKind::Other, move |_, _| {
        Library::open(&app_data(&app)?)?.list()
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OpenedProject {
    #[serde(flatten)]
    summary: ProjectSummary,
    state: ProjectState,
    source: Option<SourceView>,
    source_missing: bool,
}

#[tauri::command]
async fn open_project(
    app: AppHandle,
    state: State<'_, Shared>,
    id: Uuid,
) -> Result<OpenedProject, String> {
    run(state, JobKind::Other, move |editor, canceled| {
        let root = app_data(&app)?;
        let project = Library::open(&root)?.load(id)?;
        let loaded = match project.source.as_ref() {
            Some(stored)
                if stored
                    .path(&root.join("media"))
                    .is_some_and(|path| path.is_file()) =>
            {
                Some(load_source(&app, stored, &root, canceled)?)
            }
            _ => None,
        };
        let view = loaded.as_ref().map(|source| source.view.clone());
        let source_missing = project.source.is_some() && loaded.is_none();
        select(&editor, project.source, loaded);
        Ok(OpenedProject {
            summary: project.summary,
            state: project.state,
            source: view,
            source_missing,
        })
    })
    .await
}

#[tauri::command]
fn set_project_dirty(state: State<'_, Shared>, dirty: bool) {
    state.dirty.store(dirty, Ordering::Relaxed);
}

#[tauri::command]
async fn import_subtitles(
    app: AppHandle,
    state: State<'_, Shared>,
) -> Result<Option<Vec<Cue>>, String> {
    run(state, JobKind::Other, move |editor, _| {
        let source = current_source(&editor)?;
        let pick = app
            .dialog()
            .file()
            .set_title("Import subtitles")
            .add_filter("Subtitle files", &["srt", "vtt"])
            .blocking_pick_file();
        let Some(pick) = pick else {
            return Ok(None);
        };
        let path = pick
            .into_path()
            .map_err(|_| "Choose a local subtitle file.")?;
        let format = path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !["srt", "vtt"].contains(&format.as_str()) {
            return Err("Choose an SRT or WebVTT subtitle file.".into());
        }
        let file = File::open(&path).map_err(|_| "The subtitle file could not be opened.")?;
        let mut bytes = Vec::new();
        file.take(subtitles::MAX_SUBTITLE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "The subtitle file could not be read.")?;
        let text = subtitles::decode_subtitle_bytes(&bytes)?;
        subtitles::parse_subtitles(&text, &format, Some(source.view.metadata.duration)).map(Some)
    })
    .await
}

#[derive(Deserialize)]
struct EstimateRequest {
    text: String,
    start: f64,
    end: f64,
}

#[tauri::command]
async fn estimate_subtitles(
    app: AppHandle,
    state: State<'_, Shared>,
    request: EstimateRequest,
) -> Result<Vec<Cue>, String> {
    run(state, JobKind::Other, move |editor, canceled| {
        let source = current_source(&editor)?;
        let range = ClipRange {
            start: request.start,
            end: request.end,
            aspect: Aspect::Original,
        };
        range.validate(source.view.metadata.duration)?;
        subtitles::auto_time_subtitles(
            &source.path,
            &request.text,
            range.start,
            range.end,
            source.view.metadata.has_audio,
            canceled,
            &report(&app, "autoclip:subtitle-progress"),
        )
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportRequest {
    start: f64,
    end: f64,
    #[serde(default)]
    aspect: Aspect,
    #[serde(default)]
    cues: Vec<Cue>,
    #[serde(default)]
    burn_subtitles: bool,
}

#[derive(Serialize)]
struct Exported {
    name: String,
}

fn output_path(
    app: &AppHandle,
    source: &LoadedSource,
    extension: &str,
) -> Result<Option<PathBuf>, String> {
    let name: String = source
        .path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .take(100)
        .collect();
    let title = if extension == "mp4" {
        "Export clip"
    } else {
        "Export subtitle file"
    };
    let mut dialog = app
        .dialog()
        .file()
        .set_title(title)
        .add_filter(title, &[extension])
        .set_file_name(format!("{name}-clip.{extension}"));
    if let Ok(videos) = app.path().video_dir() {
        dialog = dialog.set_directory(videos);
    }
    let Some(pick) = dialog.blocking_save_file() else {
        return Ok(None);
    };
    let path = pick
        .into_path()
        .map_err(|_| "Choose a local destination.")?;
    if !is_drive_path(&path)
        || !path
            .extension()
            .is_some_and(|value| value.eq_ignore_ascii_case(extension))
    {
        return Err(format!(
            "Save the export on a local drive using the .{extension} extension."
        ));
    }
    if let Ok(info) = fs::symlink_metadata(&path) {
        if !info.is_file() {
            return Err("Choose a regular file for the export.".into());
        }
        if dunce::canonicalize(&path).is_ok_and(|target| target == source.path) {
            return Err("Choose a different filename to preserve the source video.".into());
        }
    }
    Ok(Some(path))
}

#[tauri::command]
async fn export_subtitles(
    app: AppHandle,
    state: State<'_, Shared>,
    request: ExportRequest,
) -> Result<Option<Exported>, String> {
    run(state, JobKind::Other, move |editor, canceled| {
        let source = current_source(&editor)?;
        let range = ClipRange {
            start: request.start,
            end: request.end,
            aspect: Aspect::Original,
        };
        range.validate(source.view.metadata.duration)?;
        let srt = subtitles::serialize_srt(&request.cues, Some((range.start, range.end)))?;
        if srt.trim().is_empty() {
            return Err("There are no subtitles in the selected clip.".into());
        }
        let Some(destination) = output_path(&app, &source, "srt")? else {
            return Ok(None);
        };
        if canceled.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let parent = destination
            .parent()
            .ok_or("Choose a folder for the exported subtitles.")?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)
            .map_err(|_| "The subtitle file could not be created.")?;
        temp.write_all(srt.as_bytes())
            .map_err(|_| "The subtitle file could not be written.")?;
        temp.persist(&destination)
            .map_err(|_| "The subtitle file could not be saved.")?;
        Ok(Some(Exported {
            name: filename(&destination),
        }))
    })
    .await
}

#[tauri::command]
async fn export_clip(
    app: AppHandle,
    state: State<'_, Shared>,
    request: ExportRequest,
) -> Result<Option<Exported>, String> {
    run(state, JobKind::ClipExport, move |editor, canceled| {
        let source = current_source(&editor)?;
        let range = ClipRange {
            start: request.start,
            end: request.end,
            aspect: request.aspect,
        };
        range.validate(source.view.metadata.duration)?;
        let Some(destination) = output_path(&app, &source, "mp4")? else {
            return Ok(None);
        };
        let parent = destination
            .parent()
            .ok_or("Choose a folder for the exported clip.")?;
        let temp = tempfile::Builder::new()
            .prefix(".autoclipper-")
            .tempdir_in(parent)
            .map_err(|_| "The export folder could not be written to.")?;
        let output = temp.path().join("clip.mp4");
        let caption_directory = if request.burn_subtitles {
            let resolution = match range.aspect {
                Aspect::Original => (720.0 * f64::from(source.view.metadata.width)
                    / f64::from(source.view.metadata.height))
                .round()
                .clamp(100.0, 4000.0) as u32,
                Aspect::Vertical => 405,
                Aspect::Square => 720,
            };
            let ass = subtitles::build_ass(&request.cues, range.start, range.end, resolution)?;
            if let Some(ass) = ass {
                fs::write(temp.path().join("captions.ass"), ass)
                    .map_err(|_| "The export subtitles could not be prepared.")?;
                Some(temp.path())
            } else {
                None
            }
        } else {
            None
        };
        let encoded = media::export(
            &source.path,
            &output,
            &range,
            caption_directory,
            canceled,
            &report(&app, "autoclip:export-progress"),
        );
        if canceled.load(Ordering::Relaxed) {
            return Ok(None);
        }
        encoded?;
        fs::rename(&output, &destination).map_err(|_| {
            "The export could not be saved. Check the folder permissions and free space."
        })?;
        let _ = app.emit("autoclip:export-progress", 1.0);
        Ok(Some(Exported {
            name: filename(&destination),
        }))
    })
    .await
}

#[tauri::command]
fn cancel_export(state: State<'_, Shared>) {
    cancel_job(state.inner(), JobKind::ClipExport);
}

#[derive(Serialize)]
struct Policy {
    title: &'static str,
    body: &'static str,
}

#[tauri::command]
fn read_policy(kind: &str) -> Result<Policy, String> {
    match kind {
        "privacy" => Ok(Policy {
            title: "Privacy policy",
            body: include_str!("../../policies/privacy.txt"),
        }),
        "terms" => Ok(Policy {
            title: "Terms of use",
            body: include_str!("../../policies/terms.txt"),
        }),
        _ => Err("This policy is unavailable.".into()),
    }
}

fn request_close(window: &tauri::Window, editor: Shared) {
    if let Some(job) = editor.job.lock().expect("editor job").as_ref() {
        job.canceled.store(true, Ordering::Relaxed);
    }
    let window = window.clone();
    tauri::async_runtime::spawn_blocking(move || {
        while editor.job.lock().expect("editor job").is_some() {
            std::thread::sleep(Duration::from_millis(40));
        }
        editor.allow_close.store(true, Ordering::Relaxed);
        let _ = window.close();
    });
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Shared::default())
        .on_window_event(|window, event| {
            let tauri::WindowEvent::CloseRequested { api, .. } = event else {
                return;
            };
            let editor = window.state::<Shared>().inner().clone();
            if editor.allow_close.load(Ordering::Relaxed) {
                return;
            }
            api.prevent_close();
            if editor.closing.swap(true, Ordering::Relaxed) {
                return;
            }
            if editor.dirty.load(Ordering::Relaxed) {
                let window = window.clone();
                window
                    .clone()
                    .dialog()
                    .message("Close AutoClipper and discard the edits since your last save?")
                    .title("Unsaved project edits")
                    .buttons(MessageDialogButtons::YesNo)
                    .show(move |confirmed| {
                        if confirmed {
                            request_close(&window, editor);
                        } else {
                            editor.closing.store(false, Ordering::Relaxed);
                        }
                    });
            } else {
                request_close(window, editor);
            }
        })
        .invoke_handler(tauri::generate_handler![
            open_video,
            import_dropped_video,
            import_url,
            cancel_import,
            suggest_clips,
            cancel_suggestions,
            list_projects,
            create_project,
            open_project,
            save_project,
            set_project_dirty,
            import_subtitles,
            estimate_subtitles,
            export_subtitles,
            export_clip,
            cancel_export,
            read_policy
        ])
        .run(tauri::generate_context!())
        .expect("AutoClipper could not start");
}
