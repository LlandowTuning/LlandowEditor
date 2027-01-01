//! Read-only discovery among already reviewed or stored proposals.
//! A command or MCP request cannot grant permission to send project bytes.
use super::*;
use le_core::DataMode;

pub(super) const MAX_FINDS: usize = 8;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    #[serde(rename = "detail")]
    _detail: String,
    offset: usize,
    storage: DataMode,
    #[serde(default)]
    signed: bool,
}

pub(super) fn scan(ws: &Workspace<'_>, args: &Value) -> Result<Value, String> {
    let request: Request = serde_json::from_value(args.clone()).map_err(|e| format!("Invalid candidate search: {e}"))?;
    if request.storage.is_float() {
        return Err("Header search requires integer storage.".into());
    }
    if request.offset >= ws.image.len() {
        return Err("The candidate position lies outside the current element.".into());
    }
    let mut hits = ws.maps.iter().enumerate().filter(|(_, entry)| {
        let m = &entry.map;
        m.element_id == ws.element
            && m.potential
            && m.storage == request.storage
            && m.signed == request.signed
            && m.extent().contains(&request.offset)
    });
    let candidates = hits
        .by_ref()
        .take(MAX_FINDS)
        .map(|(i, entry)| {
            let m = &entry.map;
            json!({"handle":handle(i),"valueOffset":m.address,"rows":m.rows,"columns":m.columns,
            "potential":true,"canEdit":false,"conflict":m.evidence.as_ref().is_some_and(|e|e.conflict)})
        })
        .collect::<Vec<_>>();
    Ok(json!({
        "method":"storedProposals","element":ws.element,"storage":request.storage,"signed":request.signed,
        "coverage":{"scope":"existing potential maps only","offset":request.offset,
            "candidateLimit":MAX_FINDS,"truncated":hits.next().is_some(),"wholeImage":false},
        "candidates":candidates,
        "notice":"Run Detect maps in the editor to request additional proposals from an enabled detector."
    }))
}
