//! Automatic binary identification on import (SPEC3 §7.1, ONL-1…4; gateway
//! routes `POST /identifications` and `POST /inputs`).
//!
//! Automatic identification sends a fingerprint, length and element ID.
//! Only the separately approved combined identification and map lookup can
//! submit image bytes for retention. It follows a signed input grant and
//! binds returned groups to the original image and memory.
//!
//! Identification is never needed to create or edit a project: an unknown
//! ECU, a missing service or a lost connection all leave the import working.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::provide::{Identified, Identifier, IdentifyInput, ProviderInfo, Ready};

/// What the service says the ECU is. Fields it could not establish are `None`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Identity {
    /// ECU maker, e.g. Bosch.
    pub maker: Option<String>,
    /// Family, e.g. ME7.
    pub family: Option<String>,
    /// Model or variant, e.g. ME7.0.
    pub model: Option<String>,
    /// Hardware part number.
    pub hardware: Option<String>,
    /// Software number.
    pub software: Option<String>,
    pub calibration: Option<String>,
    /// The vehicle maker's part number for the ECU.
    pub vehicle_number: Option<String>,
    pub processor: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Matched {
        identity: Identity,
        raw: Value,
    },
    Ambiguous {
        candidates: Vec<Identity>,
        raw: Value,
    },
    Unknown {
        raw: Value,
    },
    /// No usable answer: no connection, the service is not there or failed.
    /// Not evidence about the ECU. `detail` is for the user.
    Unavailable {
        detail: String,
    },
}

impl Outcome {
    /// Read back an answer saved earlier (`identity.json` `result`). The
    /// fingerprint was checked when it arrived, so it is not checked again.
    /// `None` for anything that is not a matched, ambiguous or unknown answer.
    pub fn from_saved(raw: &Value) -> Option<Outcome> {
        match raw.get("status").and_then(Value::as_str)? {
            "matched" => {
                serde_json::from_value(raw["identity"].clone()).ok().map(|identity| Outcome::Matched { identity, raw: raw.clone() })
            }
            "ambiguous" => {
                serde_json::from_value(raw["candidates"].clone()).ok().map(|candidates| Outcome::Ambiguous { candidates, raw: raw.clone() })
            }
            "unknown" => Some(Outcome::Unknown { raw: raw.clone() }),
            _ => None,
        }
    }

    /// The processor the service named: the matched one, or the one every
    /// ambiguous candidate agrees on.
    pub fn processor(&self) -> Option<&str> {
        fn clean(p: &Option<String>) -> Option<&str> {
            p.as_deref().map(str::trim).filter(|p| !p.is_empty())
        }
        match self {
            Outcome::Matched { identity, .. } => clean(&identity.processor),
            Outcome::Ambiguous { candidates, .. } => {
                let first = clean(&candidates.first()?.processor)?;
                candidates.iter().all(|c| clean(&c.processor).is_some_and(|p| p.eq_ignore_ascii_case(first))).then_some(first)
            }
            _ => None,
        }
    }
}

// ---- local identifiers --------------------------------------------------------------------

/// What the identifiers of the registry said about one file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LocalIdentification {
    /// The answer with the highest confidence (the first registered wins a
    /// tie), and who gave it.
    pub best: Option<(ProviderInfo, Identified)>,
    /// Why an identifier gave no answer: it failed, or it recognised the file
    /// and said nothing about it. Not-ready providers are named by the caller.
    pub problems: Vec<String>,
    /// How many identifiers were asked.
    pub asked: usize,
}

/// Ask every ready identifier in turn, in the order they were registered, and
/// keep the answer with the highest confidence. Blocks while the identifiers
/// answer: call it off the UI thread. An identifier that fails is noted and
/// the rest are still asked; an identifier that does not know the file
/// (`Ok(None)`) is not an answer.
pub fn identify_locally(ready: &Ready<dyn Identifier>, file_name: Option<&str>, bytes: &[u8]) -> LocalIdentification {
    let mut out = LocalIdentification::default();
    for (info, identifier) in &ready.ready {
        out.asked += 1;
        match identifier.identify(&IdentifyInput { file_name, bytes }) {
            Ok(Some(answer)) if answer.says_anything() => {
                if out.best.as_ref().is_none_or(|(_, b)| answer.confidence > b.confidence) {
                    out.best = Some((info.clone(), answer));
                }
            }
            Ok(Some(_)) => out.problems.push(format!("{} recognised the file but gave no details.", info.name)),
            Ok(None) => {}
            Err(why) => out.problems.push(why),
        }
    }
    out
}

/// A local identifier's answer in the form identification answers are kept in
/// (`identity.json`): a matched identity, and beside it who said so, how sure
/// it was and what it noted. The provider is recorded as a project file
/// records every provider.
pub fn local_outcome(provider: &ProviderInfo, answer: &Identified) -> Outcome {
    let clean = |t: &Option<String>| t.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
    let identity = Identity {
        maker: clean(&answer.maker),
        model: clean(&answer.model),
        hardware: clean(&answer.hardware),
        software: clean(&answer.software),
        processor: clean(&answer.processor),
        ..Identity::default()
    };
    let raw = serde_json::json!({
        "status": "matched",
        "identity": identity,
        "local": {
            "provider": provider.record(),
            "confidence": answer.confidence,
            "byteOrder": answer.byte_order,
            "notes": answer.notes,
        },
    });
    Outcome::Matched { identity, raw }
}

impl Outcome {
    /// The provider that gave this answer, when a local identifier did: the
    /// online service's answers carry none.
    pub fn local_provider(&self) -> Option<le_core::provenance::ProviderRecord> {
        let raw = match self {
            Outcome::Matched { raw, .. } | Outcome::Ambiguous { raw, .. } | Outcome::Unknown { raw } => raw,
            Outcome::Unavailable { .. } => return None,
        };
        serde_json::from_value(raw.get("local")?.get("provider")?.clone()).ok()
    }

    /// The notes a local identifier gave with its answer.
    pub fn local_notes(&self) -> Vec<String> {
        let raw = match self {
            Outcome::Matched { raw, .. } | Outcome::Ambiguous { raw, .. } | Outcome::Unknown { raw } => raw,
            Outcome::Unavailable { .. } => return Vec::new(),
        };
        raw.get("local")
            .and_then(|l| l.get("notes"))
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|n| n.as_str().map(str::to_string)).collect())
            .unwrap_or_default()
    }
}

/// What a processor name says about the data in its flash (SPEC3 ADR-4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuHint {
    /// The family the name belongs to, e.g. `TriCore`.
    pub family: &'static str,
    /// Bits in a data pointer.
    pub pointer_bits: u8,
    /// Motorola (high byte first) when true, Intel when false.
    pub big_endian: bool,
}

/// The CPU family for a processor name as the service gives it (`TC1796`,
/// `C167`, `MPC5554`, `SH7058`, `RH850` …). `None` when the name is not one
/// this build knows: the name is still shown, but no byte order is assumed.
pub fn cpu_hint(processor: &str) -> Option<CpuHint> {
    let p: String = processor.trim().to_ascii_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    // Infineon order codes start SAK-, SAF- or SAB- before the part (SAK-TC1796, SAK-C167CR).
    let p = ["SAK", "SAF", "SAB"].iter().find_map(|x| p.strip_prefix(x)).unwrap_or(&p).to_string();
    let starts = |prefixes: &[&str]| prefixes.iter().any(|x| p.starts_with(x));
    let hint = |family, pointer_bits, big_endian| Some(CpuHint { family, pointer_bits, big_endian });
    if starts(&["TRICORE", "TC1", "TC2", "TC3"]) {
        hint("TriCore", 32, false)
    } else if starts(&["ST10", "C16", "XC16", "XC2"]) {
        hint("C166 / ST10", 16, false)
    } else if starts(&["RH850", "V850", "UPD70F", "R7F"]) {
        hint("V850 / RH850", 32, false)
    } else if starts(&["MPC5", "SPC5", "PPC", "POWERPC", "E200"]) {
        hint("Power Architecture (MPC5xx / SPC5)", 32, true)
    } else if starts(&["SH7", "SH2", "SH4", "SUPERH"]) {
        hint("SuperH", 32, true)
    } else if starts(&["MC683", "M683", "68K", "MC680", "CPU32"]) {
        hint("68k / CPU32", 32, true)
    } else if starts(&["HC12", "HCS12", "S12", "MC9S12", "HC11", "MC68HC"]) {
        hint("68HC11 / HC12", 16, true)
    } else if starts(&["ARM", "CORTEX", "S32K", "STM32"]) {
        hint("ARM", 32, false)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn processor_names_give_a_byte_order() {
        assert_eq!(cpu_hint("TC1796").map(|h| (h.big_endian, h.pointer_bits)), Some((false, 32)));
        assert_eq!(cpu_hint(" c167cr ").map(|h| h.family), Some("C166 / ST10"));
        assert_eq!(cpu_hint("SAK-C167CR-LM").map(|h| h.family), Some("C166 / ST10"));
        assert_eq!(cpu_hint("SAK-TC1796").map(|h| h.family), Some("TriCore"));
        assert!(cpu_hint("MPC5554").unwrap().big_endian);
        assert!(cpu_hint("SH7058").unwrap().big_endian);
        assert!(!cpu_hint("RH850/F1L").unwrap().big_endian);
        assert_eq!(cpu_hint("Z80"), None);
        assert_eq!(cpu_hint(""), None);
    }

    fn answer(maker: &str, confidence: f32) -> Identified {
        Identified {
            maker: Some(maker.into()),
            model: Some("M".into()),
            processor: Some("TC1796".into()),
            byte_order: Some("little".into()),
            software: None,
            hardware: None,
            confidence,
            notes: vec![format!("{maker} says hello")],
        }
    }

    fn provider(id: &str) -> crate::ProviderInfo {
        crate::ProviderInfo { id: id.into(), name: id.into(), version: "2".into(), source: crate::ProviderSource::Extension, contract: 1 }
    }

    fn registry(list: Vec<(&str, Result<Option<Identified>, String>)>) -> crate::ServiceRegistry {
        let mut r = crate::ServiceRegistry::new();
        for (id, a) in list {
            r.add_identifier(provider(id), std::sync::Arc::new(crate::testing::FakeIdentifier::answering(a))).unwrap();
        }
        r
    }

    #[test]
    fn the_highest_confidence_wins_a_tie_goes_to_the_first_registered_and_none_is_not_an_answer() {
        let r = registry(vec![
            ("a", Ok(Some(answer("A", 0.5)))),
            ("b", Ok(None)),
            ("c", Ok(Some(answer("C", 0.8)))),
            ("d", Ok(Some(answer("D", 0.8)))),
        ]);
        let found = identify_locally(&r.ready_identifiers(), Some("x.bin"), b"bytes");
        let (who, said) = found.best.unwrap();
        assert_eq!((who.id.as_str(), said.maker.as_deref()), ("c", Some("C")));
        assert_eq!(found.asked, 4);
        assert!(found.problems.is_empty());
    }

    #[test]
    fn a_failing_identifier_is_noted_and_the_others_are_still_asked() {
        let r = registry(vec![
            ("bad", Err("ran out of time".into())),
            ("empty", Ok(Some(Identified { confidence: 1.0, ..Default::default() }))),
            ("good", Ok(Some(answer("G", 0.1)))),
        ]);
        let found = identify_locally(&r.ready_identifiers(), None, b"bytes");
        assert_eq!(found.best.as_ref().map(|(i, _)| i.id.as_str()), Some("good"));
        assert_eq!(found.problems.len(), 2, "{:?}", found.problems);
        assert!(found.problems.iter().any(|p| p.contains("ran out of time")));
        assert!(found.problems.iter().any(|p| p.contains("empty recognised the file but gave no details")));
    }

    #[test]
    fn a_provider_that_is_not_ready_is_never_asked() {
        let mut r = registry(vec![("late", Ok(Some(answer("L", 1.0))))]);
        r.set_state("late", crate::ProviderState::NeedsSignIn { message: "sign in".into() });
        let ready = r.ready_identifiers();
        let found = identify_locally(&ready, None, b"bytes");
        assert!(found.best.is_none() && found.asked == 0);
        assert_eq!(ready.skipped_messages(), ["late needs you to sign in: sign in"]);
    }

    #[test]
    fn a_local_answer_is_kept_as_matched_and_says_who_gave_it() {
        let outcome = local_outcome(&provider("c"), &answer("C", 0.8));
        let Outcome::Matched { identity, raw } = &outcome else { panic!("{outcome:?}") };
        assert_eq!(identity.maker.as_deref(), Some("C"));
        assert_eq!(raw["local"]["provider"]["id"], "c");
        assert_eq!(raw["local"]["byteOrder"], "little");
        let record = outcome.local_provider().unwrap();
        assert_eq!((record.source.as_str(), record.version.as_str(), record.contract), ("extension", "2", 1));
        assert_eq!(outcome.local_notes(), ["C says hello"]);
        // The online service's answers carry no provider.
        assert!(Outcome::Unknown { raw: json!({ "status": "unknown" }) }.local_provider().is_none());
        // And a saved local answer reads back as matched.
        assert!(matches!(Outcome::from_saved(raw), Some(Outcome::Matched { .. })));
    }

    #[test]
    fn a_saved_answer_reads_back_with_its_processor() {
        let raw = json!({ "status":"matched", "identity":{ "maker":"Bosch", "processor":"TC1766" } });
        let o = Outcome::from_saved(&raw).unwrap();
        assert_eq!(o.processor(), Some("TC1766"));
        let amb =
            json!({ "status":"ambiguous", "candidates":[{ "model":"A", "processor":"TC1796" }, { "model":"B", "processor":"tc1796" }] });
        assert_eq!(Outcome::from_saved(&amb).unwrap().processor(), Some("TC1796"));
        let split = json!({ "status":"ambiguous", "candidates":[{ "model":"A", "processor":"TC1796" }, { "model":"B" }] });
        assert_eq!(Outcome::from_saved(&split).unwrap().processor(), None);
        assert!(Outcome::from_saved(&json!({ "status":"input_required" })).is_none());
    }
}
