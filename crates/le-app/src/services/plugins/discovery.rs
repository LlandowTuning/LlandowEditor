//! Folder enumeration, package reads and hashing are all blocking operations.
//! Only a complete, current scan can supply modules for background validation.

use super::*;
use std::sync::atomic::Ordering;

type Scan = Result<(Vec<Found>, Option<String>), String>;

pub(super) struct Discovery {
    result: Background<Scan>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Discovery {
    pub(super) fn start(folder: PathBuf, repaint: Option<egui::Context>, defaults: connections::Defaults) -> Self {
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let result = Background::start(repaint, "plugin-discovery", move || {
            let problem = defaults.install(&folder).err();
            std::fs::create_dir_all(&folder)
                .and_then(|_| le_ext::trust::discover_while(&folder, || !stop.load(Ordering::Relaxed)))
                .map(|plugins| (plugins, problem))
                .map_err(|e| format!("Could not read plugins in {}: {e}", folder.display()))
        });
        Self { result, cancelled }
    }

    pub(super) fn poll(&self) -> Option<Scan> {
        self.result.answer("Plugin discovery stopped before the folder was read.")
    }
}
