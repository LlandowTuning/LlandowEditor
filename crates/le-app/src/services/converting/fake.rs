//! A stand-in account service for WinOLS imports. Nothing leaves the computer.
//!
//! A made-up "project file" is cut into images of the sizes the test asks for,
//! and the native project is built locally, so the editor's own checks and
//! installation run on it unchanged.
use crate::services::hosted_import;
use le_core::project::{Project, VersionProps, fsio};
use le_core::provenance::Conversion;
use le_services::{
    OnlineServices, Services,
    capabilities::Capabilities,
    conversion::Converted,
    feedback,
    identify::Outcome,
    project_import::{Format, Image, NativeProject, NativeSelection, Proposal, Request},
    vin::VinLookup,
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[derive(Default)]
pub(crate) struct WinOlsFake {
    sizes: Vec<usize>,
    /// The bytes of every file the service was given.
    pub(crate) sent: Mutex<Vec<Vec<u8>>>,
    /// Where the last native project was built, to damage it in a test.
    pub(crate) built: Mutex<Option<PathBuf>>,
    /// Refuse a file that starts with this.
    pub(crate) refuse: Mutex<Option<&'static [u8]>>,
    /// Stop offering the conversion once this many files have arrived.
    pub(crate) leave_after: Mutex<Option<usize>>,
}

impl WinOlsFake {
    pub(crate) fn new(sizes: &[usize]) -> Self {
        Self { sizes: sizes.to_vec(), ..Default::default() }
    }

    pub(crate) fn shared(self) -> (Arc<Self>, Services) {
        let fake = Arc::new(self);
        let services: Services = fake.clone();
        (fake, services)
    }

    pub(crate) fn count(&self) -> usize {
        self.sent.lock().unwrap().len()
    }

    /// A made-up project file long enough for every image.
    pub(crate) fn file(&self, tag: &str) -> Vec<u8> {
        let mut bytes = tag.as_bytes().to_vec();
        let len = bytes.len() + self.sizes.iter().sum::<usize>();
        bytes.resize(len, 0);
        for (n, byte) in bytes.iter_mut().enumerate().skip(tag.len()) {
            *byte = (n % 251) as u8;
        }
        bytes
    }
}

struct Package {
    dir: tempfile::TempDir,
    root: PathBuf,
}

impl NativeProject for Package {
    fn root(&self) -> &Path {
        let _ = &self.dir;
        &self.root
    }
}

impl OnlineServices for WinOlsFake {
    fn supports_native_project(&self, format: Format) -> bool {
        let gone = self.leave_after.lock().unwrap().is_some_and(|after| self.count() >= after);
        format == Format::Ols && !gone
    }

    fn import_project_file(&self, request: &Request, _: Arc<std::sync::atomic::AtomicBool>) -> Result<Proposal, String> {
        request.check()?;
        let file = &request.inputs[0].bytes;
        self.sent.lock().unwrap().push(file.to_vec());
        if self.refuse.lock().unwrap().is_some_and(|start| file.starts_with(start)) {
            return Err("The service refused this file.".into());
        }
        // The images sit at the end of the file, in order.
        let mut start = file.len() - self.sizes.iter().sum::<usize>();
        let mut images = Vec::new();
        for &size in &self.sizes {
            let bytes = file[start..start + size].to_vec();
            images.push(Image { index: 0, offset: Some(start), sha256: fsio::sha256_hex(&bytes), bytes, layout: None, placements: vec![] });
            start += size;
        }
        Ok(Proposal { element: request.element.clone(), images, ..Default::default() })
    }

    fn native_project(&self, s: &NativeSelection<'_>) -> Result<Box<dyn NativeProject>, String> {
        let text = |e: le_core::project::Error| e.to_string();
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let root = dir.path().join("converted.ltproj");
        let images = &s.proposal.images;
        let mut p = Project::create(&root, "Converted", images[s.original].bytes.clone()).map_err(text)?;
        let base = p.versions().original_version_id.clone();
        for &slot in s.children {
            let props = VersionProps::named(&format!("version {}", slot + 1));
            p.import_with_layout(&base, 0, images[slot].bytes.clone(), props, None, None).map_err(text)?;
        }
        let conversion = Conversion { provider: hosted_import::converter("fake"), element: "Original".into(), notes: vec![] };
        p.keep_converted_bytes(&base, Path::new(s.name), conversion, &s.request.inputs[0].bytes).map_err(text)?;
        p.close();
        *self.built.lock().unwrap() = Some(root.clone());
        Ok(Box::new(Package { dir, root }))
    }

    fn identify(&self, _: &str, _: &[u8]) -> Outcome {
        Outcome::Unavailable { detail: "not in this test".into() }
    }
    fn lookup_vin(&self, _: &str) -> VinLookup {
        VinLookup::Unavailable { detail: "not in this test".into() }
    }
    fn convert(&self, _: le_services::capabilities::Format, _: &str, _: &str, _: u64, _: &[u8]) -> Result<Converted, String> {
        Err("not in this test".into())
    }
    fn cached_capabilities(&self) -> Option<Capabilities> {
        None
    }
    fn translate(&self, _: &str, _: &str, _: &[String]) -> Result<Vec<String>, String> {
        Err("not in this test".into())
    }
    fn send_feedback(&self, _: &feedback::Report) -> feedback::Delivery {
        feedback::Delivery::Later { detail: String::new() }
    }
}
