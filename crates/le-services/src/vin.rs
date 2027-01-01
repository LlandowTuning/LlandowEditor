//! VIN lookup through the online service.
//!
//! The gateway passes the VIN to a VIN decoder (the broad decode with
//! manufacturer data, not a number-plate lookup) and returns
//! what it found. Until the gateway offers the route it answers 404, which
//! reads as "not offered yet": the editor carries on with what it has.

use serde::Deserialize;

/// What the decoder said about a vehicle. Empty strings when not known.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VinVehicle {
    pub vin: String,
    pub manufacturer: String,
    pub make: String,
    pub model: String,
    pub model_series: String,
    pub model_code: String,
    pub model_year: Option<i32>,
    pub vehicle_type: String,
    /// The decoder's own status, e.g. "Decoded", "Partial", "Unsupported".
    pub status: String,
    pub make_confidence: String,
    pub model_confidence: String,
    pub warnings: Vec<String>,
}

impl VinVehicle {
    /// Anything worth filling in.
    pub fn is_empty(&self) -> bool {
        self.make.trim().is_empty()
            && self.model.trim().is_empty()
            && self.model_series.trim().is_empty()
            && self.model_year.is_none()
            && self.vehicle_type.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VinLookup {
    /// The decoder answered with something to show.
    Found(VinVehicle),
    /// The decoder answered but knows nothing useful about this VIN.
    Unknown { status: String },
    /// No answer: no session, the route is not offered, or the decoder is down.
    Unavailable { detail: String },
}

/// The editor's check for a VIN before sending it: 17 characters, no I, O or Q.
pub fn valid_vin(vin: &str) -> bool {
    vin.len() == 17 && vin.bytes().all(|b| (b.is_ascii_uppercase() && !matches!(b, b'I' | b'O' | b'Q')) || b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_vins_are_sent() {
        assert!(valid_vin("WVWZZZAUZFW000001"));
        assert!(!valid_vin("WVWZZZAUZFW00000O"));
        assert!(!valid_vin("AB12CDE"));
    }
}
