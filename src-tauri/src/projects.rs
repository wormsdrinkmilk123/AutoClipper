use crate::media::Aspect;
use crate::subtitles::{normalize_cues, Cue};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const MAX_PROJECT_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProjectState {
    pub start: f64,
    pub end: f64,
    pub aspect: Aspect,
    pub cues: Vec<Cue>,
    pub burn_subtitles: bool,
}

impl ProjectState {
    pub fn validate(mut self, duration: Option<f64>) -> Result<Self, String> {
        if !self.start.is_finite()
            || !self.end.is_finite()
            || self.start < 0.0
            || self.end < self.start
            || duration.is_some_and(|duration| self.end > duration + 0.000_001)
        {
            return Err("The project contains an invalid trim range.".into());
        }
        self.cues = normalize_cues(&self.cues, duration)?;
        Ok(self)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum StoredSource {
    File {
        path: PathBuf,
    },
    Managed {
        folder: String,
        filename: String,
        name: String,
        provider: String,
    },
}

impl StoredSource {
    pub fn path(&self, media_dir: &Path) -> Option<PathBuf> {
        match self {
            Self::File { path } if path.is_absolute() => Some(path.clone()),
            Self::Managed {
                folder, filename, ..
            } if simple_name(folder) && folder.starts_with("import-") && simple_name(filename) => {
                Some(media_dir.join(folder).join(filename))
            }
            _ => None,
        }
    }
}

fn simple_name(name: &str) -> bool {
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(Component::Normal(_)))
        && components.next().is_none()
        && !name.contains(['/', '\\', ':'])
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub id: Uuid,
    pub name: String,
    pub updated_at: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    #[serde(flatten)]
    pub summary: ProjectSummary,
    pub state: ProjectState,
    pub source: Option<StoredSource>,
}

fn current_time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn project_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err("Enter a project name between 1 and 80 characters.".into());
    }
    Ok(name.into())
}

pub struct Library {
    directory: PathBuf,
}

impl Library {
    pub fn open(root: &Path) -> Result<Self, String> {
        let directory = root.join("projects");
        fs::create_dir_all(&directory)
            .map_err(|_| "The local project folder could not be opened.")?;
        Ok(Self { directory })
    }

    fn path(&self, id: Uuid) -> PathBuf {
        self.directory.join(format!("{id}.json"))
    }

    pub fn list(&self) -> Result<Vec<ProjectSummary>, String> {
        let entries =
            fs::read_dir(&self.directory).map_err(|_| "The local projects could not be listed.")?;
        let mut list = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|value| value.to_str()) != Some("json") {
                continue;
            }
            if let Some(id) = path
                .file_stem()
                .and_then(|value| value.to_str())
                .and_then(|value| Uuid::parse_str(value).ok())
            {
                if let Ok(project) = self.load(id) {
                    list.push(project.summary);
                }
            }
        }
        list.sort_by(|left, right| {
            right
                .updated_at
                .cmp(&left.updated_at)
                .then(left.name.cmp(&right.name))
        });
        Ok(list)
    }

    pub fn load(&self, id: Uuid) -> Result<Project, String> {
        let path = self.path(id);
        if !fs::symlink_metadata(&path).is_ok_and(|info| info.is_file()) {
            return Err("The saved project could not be found.".into());
        }
        let file = File::open(path).map_err(|_| "The saved project could not be opened.")?;
        let mut buffer = Vec::new();
        file.take(MAX_PROJECT_BYTES + 1)
            .read_to_end(&mut buffer)
            .map_err(|_| "The saved project could not be read.")?;
        if buffer.len() as u64 > MAX_PROJECT_BYTES {
            return Err("The saved project is too large to open.".into());
        }
        let project: Project =
            serde_json::from_slice(&buffer).map_err(|_| "The saved project is unreadable.")?;
        if project.version != 1 || project.summary.id != id {
            return Err("This saved project uses an unsupported format.".into());
        }
        Ok(project)
    }

    pub fn create(
        &self,
        name: &str,
        state: ProjectState,
        source: Option<StoredSource>,
    ) -> Result<ProjectSummary, String> {
        let project = Project {
            version: 1,
            summary: ProjectSummary {
                id: Uuid::new_v4(),
                name: project_name(name)?,
                updated_at: current_time(),
            },
            state,
            source,
        };
        self.write(&project, true)?;
        Ok(project.summary)
    }

    pub fn save(
        &self,
        id: Uuid,
        name: Option<&str>,
        state: ProjectState,
        source: Option<StoredSource>,
    ) -> Result<ProjectSummary, String> {
        let mut project = self.load(id)?;
        if let Some(name) = name {
            project.summary.name = project_name(name)?;
        }
        project.summary.updated_at = current_time();
        project.state = state;
        project.source = source;
        self.write(&project, false)?;
        Ok(project.summary)
    }

    fn write(&self, project: &Project, create: bool) -> Result<(), String> {
        let buffer = serde_json::to_vec_pretty(project)
            .map_err(|_| "The project data could not be prepared.")?;
        if buffer.len() as u64 > MAX_PROJECT_BYTES {
            return Err("The project is too large to save.".into());
        }
        let mut temp = tempfile::NamedTempFile::new_in(&self.directory)
            .map_err(|_| "The project could not be saved locally.")?;
        temp.write_all(&buffer)
            .and_then(|_| temp.as_file().sync_all())
            .map_err(|_| "The project could not be written to disk.")?;
        let path = self.path(project.summary.id);
        let saved = if create {
            temp.persist_noclobber(path)
        } else {
            temp.persist(path)
        };
        saved.map_err(|_| "The project could not be saved locally.")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_round_trip_subtitles_trim_and_managed_sources() {
        let root = tempfile::tempdir().unwrap();
        let library = Library::open(root.path()).unwrap();
        let source = StoredSource::Managed {
            folder: "import-example".into(),
            filename: "video.mp4".into(),
            name: "Clip".into(),
            provider: "Example".into(),
        };
        let state = ProjectState {
            start: 1.0,
            end: 4.0,
            aspect: Aspect::Square,
            cues: vec![Cue {
                start: 1.5,
                end: 2.3,
                text: "Hello".into(),
            }],
            burn_subtitles: true,
        };
        let project = library
            .create("A new clip", state.clone(), Some(source.clone()))
            .unwrap();
        assert_eq!(library.list().unwrap(), [project.clone()]);
        drop(library);
        let library = Library::open(root.path()).unwrap();
        let restored = library.load(project.id).unwrap();
        assert_eq!(restored.state, state);
        assert_eq!(restored.source, Some(source));
        assert_eq!(
            library
                .save(project.id, Some("Renamed"), state, None)
                .unwrap()
                .name,
            "Renamed"
        );
        assert!(library.load(project.id).unwrap().source.is_none());
    }

    #[test]
    fn managed_paths_stay_in_media_folder() {
        let stored = StoredSource::Managed {
            folder: "import-example".into(),
            filename: "../private.mp4".into(),
            name: "Clip".into(),
            provider: "Example".into(),
        };
        assert!(stored.path(Path::new("media")).is_none());
    }
}
