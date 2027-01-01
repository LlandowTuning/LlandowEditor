//! Portable project recordings. Decode and compress away from the UI thread,
//! then give the project writer the exact bytes and tested identity reviewed.
mod binary;
mod ui;
use le_core::project::{
    Project,
    attachments::{Attachment, LogInfo},
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
pub(crate) use ui::{Panel, list};

pub(crate) struct Request {
    pub root: PathBuf,
    version: Option<String>,
    element: Option<String>,
    input: Input,
}

enum Input {
    File(PathBuf),
    // Existing, unconverted linked file with project-confined companions.
    Legacy(Attachment),
    Reassign(Attachment),
    Analyse(Attachment),
}

impl Request {
    pub fn file(root: &Path, version: Option<&str>, element: Option<&str>, path: PathBuf) -> Self {
        Self { root: root.to_owned(), version: version.map(str::to_owned), element: element.map(str::to_owned), input: Input::File(path) }
    }
    pub fn pick(root: &Path, version: Option<&str>, element: Option<&str>) -> Option<Self> {
        let path = rfd::FileDialog::new()
            .set_title("Add recording to project")
            .add_filter("Recordings", super::drop_in::LOG_EXTENSIONS)
            .pick_file()?;
        Some(Self::file(root, version, element, path))
    }
    pub fn existing(root: &Path, a: &Attachment, edit: bool) -> Self {
        let input = if !a.is_project_log() {
            Input::Legacy(a.clone())
        } else if edit {
            Input::Reassign(a.clone())
        } else {
            Input::Analyse(a.clone())
        };
        Self { root: root.to_owned(), version: a.version_id.clone(), element: a.log.as_ref().map(|r| r.element_id.clone()), input }
    }
    fn prepare(self) -> Result<Ready, String> {
        let p = Project::open_read_only(&self.root).map_err(|e| e.to_string())?;
        let mut warnings = Vec::new();
        let mut source = None;
        let change = match self.input {
            Input::Analyse(a) => {
                let path = p.verified_log_path(&a).map_err(|e| format!("Cannot verify the recording and tested binary. {e}"))?;
                let label = label(&p, &a)?;
                return Ok(Ready::Open(Verified { recording: LinkedRecording::new(&p, a), path, label }));
            }
            Input::Reassign(a) => {
                p.read_log(&a).map_err(|e| e.to_string())?;
                if let Err(e) = p.verify_log_target(&a) {
                    warnings.push(format!("Previously tested binary could not be verified. {e}"));
                }
                Change::Reassign(a)
            }
            input => {
                let (path, sidecars) = match input {
                    Input::File(path) => {
                        source = Some(path.clone());
                        (path, None)
                    }
                    Input::Legacy(a) => {
                        let all = p.attachments().map_err(|e| e.to_string())?;
                        if !all.contains(&a) {
                            return Err("The source attachment changed. Refresh the project.".into());
                        }
                        let (path, files) = super::versions::log_bundle(&p, &all, &a)?;
                        warnings.push("The existing attachment will remain available under Linked files.".into());
                        (path, Some(files))
                    }
                    _ => unreachable!(),
                };
                let log = le_analyser::read_default(&path, sidecars.as_deref()).map_err(|e| {
                    format!("{e}\nFor a custom layout, open the recording in Analyser, save a native log and add that file.")
                })?;
                let bytes = le_telemetry::native::encode(&log)?;
                let info = LogInfo {
                    original_name: path.file_name().ok_or("Missing log name")?.to_string_lossy().into_owned(),
                    format: log.format.clone(),
                    duration_ms: (log.duration() * 1000.).round() as u64,
                    channels: log.channels.len(),
                    start_utc_ms: log.start_utc.map(|t| (t * 1000.).round() as i64),
                };
                warnings.extend(log.warnings);
                Change::New(info, bytes)
            }
        };
        let target = BinaryTarget::new(&p, self.version, self.element);
        let review = Review {
            root: self.root,
            project_id: p.manifest().project_id.clone(),
            project_name: p.manifest().name.clone(),
            target,
            change: Arc::new(change),
            retry: Retry::Ready,
            source,
            warnings,
            open: true,
        };
        Ok(Ready::Review(review))
    }
}

fn label(p: &Project, a: &Attachment) -> Result<String, String> {
    let log = a.log.as_ref().ok_or("Missing recording data")?;
    let v = p.version(a.version_id.as_deref().ok_or("Missing version")?).ok_or("Version unavailable")?;
    let el = p.manifest().elements.iter().find(|e| e.element_id == log.element_id).ok_or("Unknown memory")?;
    Ok(format!("{} · {} · {} · {}", p.manifest().name, v.name, el.name, short(&log.binary_sha256)))
}

fn short(sha: &str) -> &str {
    sha.get(..12).unwrap_or(sha)
}
struct Choice {
    id: String,
    name: String,
    elements: Vec<Memory>,
}
struct Memory {
    length: u64,
    id: String,
    name: String,
    sha: String,
}
struct Review {
    root: PathBuf,
    project_id: String,
    project_name: String,
    target: BinaryTarget,
    // A queued save shares the prepared recording with this review.
    change: Arc<Change>,
    retry: Retry,
    source: Option<PathBuf>,
    warnings: Vec<String>,
    open: bool,
}

enum Retry {
    Ready,
    Checking(crate::app::background::Background<Result<(String, BinaryTarget), String>>),
    Unavailable(String),
    Changed,
}

enum Ready {
    Review(Review),
    Open(Verified),
}

/// The attachment row identifies the recording and its reviewed version,
/// memory and tested binary. Live edits to the working copy do not change it.
pub(crate) struct LinkedRecording {
    root: PathBuf,
    project_id: String,
    attachment: Attachment,
}

impl LinkedRecording {
    pub(crate) fn new(p: &Project, attachment: Attachment) -> Self {
        Self { root: p.root().to_owned(), project_id: p.manifest().project_id.clone(), attachment }
    }

    fn same_project(&self, p: &Project) -> bool {
        self.project_id == p.manifest().project_id && crate::app::session::same_path(&self.root, p.root())
    }

    pub(crate) fn registered(&self, p: &Project) -> bool {
        self.same_project(p) && p.attachments().is_ok_and(|rows| rows.contains(&self.attachment))
    }

    pub(crate) fn matches_document(&self, p: &Project) -> bool {
        self.project_id == p.manifest().project_id
            && self.attachment.version_id.as_ref() == Some(&p.versions().working_base_version_id)
            && self.attachment.log.as_ref().is_some_and(|log| log.element_id == p.active_element().element_id)
    }

    pub(crate) fn sha256(&self) -> &str {
        &self.attachment.sha256
    }
}

struct Verified {
    recording: LinkedRecording,
    path: PathBuf,
    label: String,
}

impl Verified {
    fn matches_editor(&self, p: &Project, image: &[u8]) -> bool {
        self.recording.same_project(p)
            && self.recording.matches_document(p)
            && self.recording.attachment.log.as_ref().is_some_and(|log| le_core::project::fsio::sha256_hex(image) == log.binary_sha256)
    }

    fn standalone(&self) -> Result<(), String> {
        let mut exe = std::env::current_exe().map_err(|e| e.to_string())?;
        exe.set_file_name(format!("llandowanalyser{}", std::env::consts::EXE_SUFFIX));
        let mut cmd = std::process::Command::new(&exe);
        cmd.arg("--project-log").arg(&self.path).arg(self.recording.sha256()).arg(&self.label);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let mut child = cmd.spawn().map_err(|e| format!("Could not start {}. {e}", exe.display()))?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

pub(crate) struct BinaryTarget {
    choices: Vec<Choice>,
    check: Option<binary::Check>,
    version: Option<String>,
    element: Option<String>,
}

impl BinaryTarget {
    pub(crate) fn new(p: &Project, version: Option<String>, element: Option<String>) -> Self {
        let choices = p
            .versions()
            .versions
            .iter()
            .map(|v| {
                let elements = p
                    .manifest()
                    .elements
                    .iter()
                    .filter_map(|m| {
                        let saved = v.elements.get(&m.element_id)?;
                        Some(Memory { id: m.element_id.clone(), name: m.name.clone(), sha: saved.sha256.clone(), length: saved.length })
                    })
                    .collect();
                Choice { id: v.version_id.clone(), name: v.name.clone(), elements }
            })
            .collect::<Vec<_>>();
        let version = version.or_else(|| (choices.len() == 1).then(|| choices[0].id.clone()));

        let mut target = Self { version, element, choices, check: None };
        target.normalize();
        target
    }
    pub(crate) fn confirmed(&self) -> Option<(String, String, String)> {
        self.can_associate().then_some(())?;
        Some((self.version.clone()?, self.element.clone()?, self.memory()?.sha.clone()))
    }
    fn selected(&self) -> Option<&Choice> {
        self.choices.iter().find(|v| Some(&v.id) == self.version.as_ref())
    }
    fn memory(&self) -> Option<&Memory> {
        self.selected()?.elements.iter().find(|e| Some(&e.id) == self.element.as_ref())
    }
    fn normalize(&mut self) {
        if self.selected().is_none() {
            self.version = None;
        }
        if self.memory().is_none() {
            self.element = self.selected().and_then(|v| (v.elements.len() == 1).then(|| v.elements[0].id.clone()));
        }
    }
}
impl Review {
    fn accept(&self) -> Result<Write, String> {
        if self.retry.blocked() {
            return Err("Refresh the saved versions before trying again.".into());
        }
        let (version, element, sha) = self.target.confirmed().ok_or("Choose a saved version and memory matching the tested binary.")?;
        Ok(Write {
            root: self.root.clone(),
            project_id: self.project_id.clone(),
            version,
            element,
            sha,
            change: Arc::clone(&self.change),
            open: self.open,
        })
    }
}

impl Retry {
    fn blocked(&self) -> bool {
        matches!(self, Self::Checking(_) | Self::Unavailable(_))
    }

    /// Refresh from storage without reopening the source recording. Keep
    /// the exact selection only if the saved bytes still support it.
    fn refresh(root: &Path, project_id: &str, previous: (String, String, String), matched: bool) -> Result<(String, BinaryTarget), String> {
        let p = Project::open_read_only(root).map_err(|e| e.to_string())?;
        if p.manifest().project_id != project_id {
            return Err("A different project is now at this location.".into());
        }
        let (version, element, sha) = &previous;
        let mut target = BinaryTarget::new(&p, Some(version.clone()), Some(element.clone()));
        if matched {
            // Keep the optional file check, including when the set of matches changed.
            let count = target.choices.iter().flat_map(|v| &v.elements).filter(|m| &m.sha == sha).count();
            target.check = Some(binary::Check::Found { sha: sha.clone(), count });
        }
        if target.confirmed().as_ref() != Some(&previous) {
            // normalize can suggest the sole remaining memory. Never substitute it.
            target.version = None;
            target.element = None;
        } else {
            let index = p.manifest().elements.iter().position(|e| &e.element_id == element).ok_or("Tested memory unavailable.")?;
            p.rebuild_version(version, index).map_err(|e| format!("Cannot verify the tested binary. {e}"))?;
        }
        Ok((p.manifest().name.clone(), target))
    }
}

#[derive(Debug, PartialEq)]
enum Change {
    New(LogInfo, Vec<u8>),
    Reassign(Attachment),
}

#[derive(Debug, PartialEq)]
pub(crate) struct Write {
    pub root: PathBuf,
    project_id: String,
    version: String,
    element: String,
    sha: String,
    change: Arc<Change>,
    pub open: bool,
}

impl Write {
    pub(crate) fn save(&self, p: &mut Project) -> Result<Attachment, String> {
        if p.manifest().project_id != self.project_id || !crate::app::session::same_path(p.root(), &self.root) {
            return Err("The selected project changed. Reopen the log review.".into());
        }
        if !p.is_writable() {
            return Err("The project is read-only. Open it for writing to save the recording.".into());
        }
        match self.change.as_ref() {
            Change::New(info, bytes) => p.attach_log_checked(&self.version, &self.element, &self.sha, info.clone(), bytes),
            Change::Reassign(a) => p.reassign_log_checked(a, &self.version, &self.element, &self.sha),
        }
        .map_err(|e| e.to_string())
    }
    pub(crate) fn save_closed(&self) -> Result<Attachment, String> {
        let mut p = Project::open(&self.root).map_err(|e| e.to_string())?;
        self.save(&mut p)
    }
}
#[cfg(test)]
mod tests;
