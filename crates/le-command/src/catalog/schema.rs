use super::*;

fn offset() -> Value {
    json!({"type":"integer","minimum":0,"default":0,"description":"Skip this many matching results. Use nextOffset from the previous page."})
}
fn limit_schema() -> Value {
    json!({"type":"integer","minimum":1,"maximum":MAX_PAGE,"default":DEFAULT_PAGE})
}

pub fn context_schema() -> Value {
    json!({
        "type":"object","additionalProperties":false,
        "properties":{
            "query":{"type":"string","description":"Case-insensitive text in name, symbol, folder, description, id, role, axes or units."},
            "pack":{"type":"string","description":"Exact pack ID or name."},
            "symbol":{"type":"string","description":"Exact map symbol."},
            "bank":{"type":"string","description":"Exact detector bank identifier."},
            "minConfidence":{"type":"integer","minimum":0,"maximum":100,"description":"Minimum detector confidence. Excludes unknown scores."},
            "role":{"type":"string","description":"Exact role when supplied by the detector."},
            "unit":{"type":"string","description":"Exact displayed output unit."},
            "changed":{"type":"boolean","description":"Whether cells or breakpoints differ from Original."},
            "potential":{"type":"boolean","description":"Whether still awaiting review."},
            "offset":offset(),"limit":limit_schema()
        }
    })
}

pub fn view_schema() -> Value {
    let indices = json!({"type":"array","items":{"type":"integer","minimum":0},"minItems":2,"maxItems":2,
        "description":"Zero-based inclusive index pair [first,last] in displayed order."});
    let number = json!({"type":["number","string"],"description":"Finite number or decimal string."});
    let band = json!({
        "type":"object","required":["unit"],"additionalProperties":false,
        "anyOf":[{"required":["min"]},{"required":["max"]}],
        "properties":{"min":number,"max":number,"unit":{"type":"string","minLength":1}},
        "description":"Inclusive breakpoint interval in the axis unit. Replaces the corresponding index pair."
    });
    json!({
        "type":"object","additionalProperties":false,"required":["context"],
        "if":{"required":["detail"],"properties":{"detail":{"const":"candidates"}}},
        "then":{"required":["offset","storage"],"properties":{
            "map":false,"columns":false,"rows":false,"x":false,"y":false,"sample":false,"limit":false
        }},
        "else":{"required":["map"],"properties":{"storage":false,"signed":false}},
        "properties":{
            "context":{"type":"string","description":"Current context token."},
            "map":{"type":"string","description":"Current map handle from context, e.g. m1."},
            "detail":{"type":"string","enum":["summary","grid","changed","axes","analysis","sample","candidates"],"default":"summary",
                "description":"Summary includes definition and related maps. Grid and changed page cells in displayed row order. Axes pages X then Y. Analysis shows steps and local deviations. Sample interpolates at physical coordinates. Candidates lists existing proposals covering a file offset. For new recognition use Detect maps in the editor. Supply offset and storage without a map. Findings are read-only."},
            "storage":{"type":"string","enum":["u8","u16HiLo","u16LoHi","u32HiLo","u32LoHi"],"description":"Candidates only. Integer storage of counts, axes and values. HiLo means high byte first."},
            "signed":{"type":"boolean","default":false,"description":"Candidates only. Select existing proposals with signed values."},
            "columns":indices,"rows":indices,"x":band,"y":band,
            "sample":{"type":"object","properties":{"x":number,"y":number},"additionalProperties":false,
                "description":"For detail=sample supply a coordinate in displayed units for each non-singleton axis."},
            "offset":{"type":"integer","minimum":0,"description":"For candidates, zero-based file byte position. For paged map reads use nextOffset."},"limit":limit_schema()
        }
    })
}
