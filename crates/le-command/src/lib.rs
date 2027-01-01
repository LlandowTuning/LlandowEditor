//! Typed commands against one open editor image. No path arguments, sockets or credentials.
//! The host alone owns the journal, history and the approval switch.
mod catalog;
mod draft;
mod ops;
mod schema;

use le_core::{
    Image,
    edit::Proposal,
    maps::{MapDef, Origin},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub use schema::tools;

#[derive(Clone, Debug)]
pub struct Entry {
    pub pack: String,
    pub pack_name: String,
    pub origin: Origin,
    pub map: MapDef,
}

pub struct Workspace<'a> {
    /// Only the attached project's existing version IDs can supply comparison data.
    pub history: Option<&'a le_core::project::Project>,
    pub project: &'a str,
    pub version: &'a str,
    pub element: &'a str,
    pub image: &'a Image,
    pub maps: &'a [Entry],
    pub writable: bool,
    pub selection: Option<Value>,
}

impl Workspace<'_> {
    fn saved(&self, id: &str) -> Result<Image, String> {
        let project = self.history.ok_or("Saved versions are unavailable in this workspace")?;
        let element = project.manifest().elements.iter().position(|e| e.element_id == self.element).ok_or("Unknown element")?;
        let bytes = project.version_bytes(id, element).map_err(|_| "Unable to read that saved version in this project")?;
        Image::with_baseline(self.image.baseline().to_vec(), bytes.to_vec()).ok_or_else(|| "Version length mismatch".into())
    }
}

pub fn handle(index: usize) -> String {
    format!("m{}", index + 1)
}

pub fn resolve(ws: &Workspace<'_>, name: &str) -> Result<usize, String> {
    name.strip_prefix('m')
        .and_then(|s| s.parse::<usize>().ok())
        .and_then(|n| n.checked_sub(1))
        .filter(|&i| i < ws.maps.len() && handle(i) == name)
        .ok_or_else(|| "Unknown map handle. Use context to select a map in the current project.".to_string())
}

pub fn blocked(map: &MapDef) -> Option<String> {
    if map.potential {
        return Some("Unverified candidate. Check the interpretation and confirm it in the editor first.".into());
    }
    if map.evidence.as_ref().is_some_and(|e| e.conflict) {
        return Some("Conflicting detector evidence. Resolve the definition in the editor first.".into());
    }
    map.locked()
}

fn hash(data: &[u8]) -> String {
    le_core::project::fsio::sha256_hex(data)
}

// An image revision alone cannot catch replacement, table changes or active pack reorder.
fn fingerprint(ws: &Workspace<'_>) -> String {
    let mut hash = Sha256::new();
    let mut feed = |value: Vec<u8>| {
        hash.update(value.len().to_le_bytes());
        hash.update(value)
    };
    feed(
        serde_json::to_vec(&(
            ws.project,
            ws.version,
            ws.element,
            ws.image.revision(),
            ws.writable,
            &ws.selection,
            ws.history.and_then(|p| p.versions_fingerprint()),
        ))
        .unwrap(),
    );
    let mut tables = std::collections::HashSet::new();
    for entry in ws.maps {
        let m = &entry.map;
        feed(serde_json::to_vec(&(&entry.pack, &entry.pack_name, entry.origin, m)).unwrap());
        if let Some(table) = m.table.0.as_deref()
            && tables.insert((&entry.pack, &table.id))
        {
            feed(serde_json::to_vec(table).unwrap());
        }
    }
    hash.update(ws.image.baseline());
    hash.update(ws.image.data());
    format!("{:x}", hash.finalize())
}

#[derive(Debug)]
pub enum Outcome {
    Reply(Value),
    /// Host must use its normal undo/journal admission, verify the image hash,
    /// then call Session::committed. A failed commit needs a fresh preview.
    Commit {
        proposal: Proposal,
        receipt: Value,
    },
}

#[derive(Default)]
pub struct Session {
    draft: Option<draft::Draft>,
    receipts: VecDeque<Value>,
}

impl Session {
    pub fn review(&self) -> Option<&Value> {
        self.draft.as_ref().map(|d| &d.summary)
    }
    pub fn changes(&self) -> &[Value] {
        self.draft.as_ref().map_or(&[], |d| d.changes.as_slice())
    }
    /// The desktop calls this only after a local review. It is not an MCP tool.
    pub fn approve(&mut self, token: &str) -> bool {
        let Some(d) = &mut self.draft else { return false };
        if d.summary["token"] != token || d.expired() {
            return false;
        }
        d.summary["approved"] = json!(true);
        true
    }
    pub fn discard(&mut self) {
        self.draft = None
    }
    /// Bind readback to the admitted image, never to a speculative revision.
    pub fn committed(&mut self, ws: &Workspace<'_>, receipt: &mut Value) {
        receipt["context"] = json!(fingerprint(ws));
        receipt["revision"] = json!(ws.image.revision());
        if self.receipts.len() >= 16 {
            self.receipts.pop_front();
        }
        self.receipts.push_back(receipt.clone());
    }
    pub fn call(&mut self, ws: &Workspace<'_>, tool: &str, args: &Value) -> Result<Outcome, String> {
        let fields = args.as_object().ok_or("Expected an object of tool arguments")?;
        if tool == "apply" {
            let token = args["token"].as_str().ok_or("Supply the reviewed token")?;
            if let Some(r) = self.receipts.iter().find(|r| r["token"] == token) {
                let mut r = r.clone();
                r["replayed"] = json!(true);
                return Ok(Outcome::Reply(r));
            }
        }
        let ctx = fingerprint(ws);
        if self.draft.as_ref().is_some_and(|d| d.expired() || d.summary["context"] != ctx) {
            self.discard();
        }
        if (matches!(tool, "view" | "preview") || fields.contains_key("context")) && args["context"] != ctx {
            return Err("Missing or stale context. Refresh context and resolve the map handles again.".into());
        }
        if tool == "context" {
            let mut args = args.clone();
            args.as_object_mut().unwrap().remove("context");
            let offset = args
                .as_object_mut()
                .unwrap()
                .remove("versionOffset")
                .unwrap_or(json!(0))
                .as_u64()
                .ok_or("Use a version offset of zero or more")? as usize;
            let mut info = catalog::context(ws, &args)?;
            if let Some(project) = ws.history {
                let list = project.versions();
                let rows: Vec<_> = list
                    .versions
                    .iter()
                    .rev()
                    .skip(offset)
                    .take(12)
                    .map(|v| json!({"id":v.version_id,"name":v.name,"original":v.version_id==list.original_version_id}))
                    .collect();
                let end = offset + rows.len();
                info["versions"] = json!(rows);
                info["originalVersion"] = json!(list.original_version_id);
                info["nextVersionOffset"] = json!((end < list.versions.len()).then_some(end));
            }
            info["context"] = json!(ctx);
            info["draft"] = self.review().map(|r| json!({"token":r["token"],"approved":r["approved"]})).unwrap_or_default();
            return Ok(Outcome::Reply(info));
        }
        if tool == "view" {
            let mut args = args.clone();
            args.as_object_mut().unwrap().remove("context");
            if let Some(id) = args.as_object_mut().unwrap().remove("version") {
                let saved = ws.saved(id.as_str().ok_or("Supply a saved version ID")?)?;
                let past = Workspace { image: &saved, selection: None, writable: false, ..*ws };
                let mut reply = catalog::view(&past, &args)?;
                reply["readVersion"] = id;
                reply["readVersionSha256"] = json!(hash(saved.data()));
                return Ok(Outcome::Reply(reply));
            }
            return catalog::view(ws, &args).map(Outcome::Reply);
        }
        if !ws.writable {
            return Err("Read-only project connection. Enable agent drafts locally in the editor.".into());
        }
        if tool == "preview" {
            let mut request = args.clone();
            request.as_object_mut().unwrap().remove("context");
            return self.preview(ws, &ctx, request);
        }
        let d = self
            .draft
            .as_ref()
            .ok_or("No current preview. It may have expired or the image, definition, access or selection changed. Preview again.")?;
        if args["token"] != d.summary["token"] {
            return Err("The preview was replaced. Review the current draft.".into());
        }
        match tool {
            "changeset" => {
                let action = args.get("action").map_or(Some("show"), Value::as_str).ok_or("Expected an action")?;
                let allowed = match action {
                    "show" => vec!["offset", "limit"],
                    "discard" => vec![],
                    "remove" => vec!["index"],
                    "append" => vec!["steps"],
                    _ => return Err("Use show, remove, append or discard".into()),
                };
                if fields.keys().any(|k| !matches!(k.as_str(), "context" | "action" | "token") && !allowed.contains(&k.as_str())) {
                    return Err("Unsupported field for changeset action".into());
                }
                let mut request = d.request.clone();
                let steps = request["steps"].as_array_mut().unwrap();
                match action {
                    "show" => {
                        let offset = args.get("offset").map_or(Some(0), Value::as_u64).ok_or("Use an unsigned offset")? as usize;
                        let limit = args
                            .get("limit")
                            .map_or(Some(50), Value::as_u64)
                            .filter(|n| (1..=256).contains(n))
                            .ok_or("Use limit 1 to 256")? as usize;
                        if offset > d.changes.len() {
                            return Err("Offset outside the change list".into());
                        }
                        let end = (offset + limit).min(d.changes.len());
                        let mut result = d.summary.clone();
                        result["changes"] = json!(&d.changes[offset..end]);
                        result["offset"] = json!(offset);
                        result["nextOffset"] = json!((end < d.changes.len()).then_some(end));
                        return Ok(Outcome::Reply(result));
                    }
                    "discard" => {
                        self.discard();
                        return Ok(Outcome::Reply(json!({"discarded":true})));
                    }
                    "remove" => {
                        let i = args["index"].as_u64().filter(|&i| i < steps.len() as u64).ok_or("Unknown step index")?;
                        steps.remove(i as usize);
                        if steps.is_empty() {
                            self.discard();
                            return Ok(Outcome::Reply(json!({"discarded":true})));
                        }
                    }
                    _ => steps.extend(args["steps"].as_array().filter(|s| !s.is_empty()).ok_or("Supply steps to append")?.iter().cloned()),
                }
                self.preview(ws, &ctx, request)
            }
            "apply" => {
                if fields.keys().any(|k| k != "context" && k != "token") {
                    return Err("Apply accepts the reviewed token and optional context only.".into());
                }
                if d.summary["approved"] != true {
                    return Err(
                        "Awaiting local approval in the editor. Review the pending changes there, then retry the same token.".into()
                    );
                }
                let d = self.draft.take().unwrap();
                Ok(Outcome::Commit {
                    proposal: d.proposal,
                    receipt: json!({"token":d.summary["token"], "project":ws.project,"version":ws.version,"sha256":d.summary["sha256"],"changedCells":d.summary["changedCells"],"changedBytes":d.summary["changedBytes"],"maps":d.summary["maps"],"state":"working","checksum":"not checked","replayed":false}),
                })
            }
            _ => Err("Unknown tool".into()),
        }
    }
    fn preview(&mut self, ws: &Workspace<'_>, ctx: &str, request: Value) -> Result<Outcome, String> {
        let d = draft::plan(ws, ctx, request)?;
        let reply = d.summary.clone();
        self.draft = (!d.proposal.is_empty()).then_some(d);
        Ok(Outcome::Reply(reply))
    }
}

#[cfg(test)]
mod tests;
