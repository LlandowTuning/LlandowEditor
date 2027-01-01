//! Engineering units shared by map display, definition changes, telemetry and transfer.
//! Scale and offset describe the conversion into the family’s canonical units.

pub fn unit(u: &str) -> Option<(&'static str, f64, f64)> {
    Some(match norm(u).as_str() {
        "raw" => ("raw", 1., 0.),
        "°" | "deg" | "degree" | "degrees" => ("angle", 1., 0.),
        "rpm" | "1/min" | "min-1" | "r/min" | "rev/min" => ("speed", 1., 0.),
        "kpa" => ("p", 1., 0.),
        "bar" => ("p", 100., 0.),
        "mbar" | "hpa" => ("p", 0.1, 0.),
        "pa" => ("p", 0.001, 0.),
        "psi" => ("p", 6.894757293, 0.),
        "°c" | "c" | "degc" | "celsius" => ("temp", 1., 0.),
        "°f" | "f" | "degf" | "fahrenheit" => ("temp", 5. / 9., -32. * 5. / 9.),
        "k" | "kelvin" => ("temp", 1., -273.15),
        "δ°c" | "δc" | "δk" => ("difference", 1., 0.),
        "δ°f" | "δf" => ("difference", 5. / 9., 0.),
        "nm" | "n·m" | "n*m" => ("torque", 1., 0.),
        "mg/stroke" | "mg/str" => ("stroke", 1., 0.),
        "mg/cycle" => ("cycle", 1., 0.),
        "mg" => ("mass", 1., 0.),
        "g" => ("mass", 1000., 0.),
        "lambda" | "λ" => ("lambda", 1., 0.),
        "v" => ("voltage", 1., 0.),
        "kg/h" => ("flow", 1., 0.),
        "g/s" => ("flow", 3.6, 0.),
        "mph" => ("v", 1.609344, 0.),
        "m/s" => ("v", 3.6, 0.),
        "km/h" | "kph" => ("v", 1., 0.),
        "ms" => ("t", 0.001, 0.),
        "s" => ("t", 1., 0.),
        "%" => ("percent", 1., 0.),
        "fraction" | "ratio" | "dimensionlessratio" => ("percent", 100., 0.),
        _ => return None,
    })
}

pub fn norm(v: &str) -> String {
    v.trim().to_lowercase().replace(' ', "")
}

pub fn conversion(from: &str, to: &str) -> Option<(f64, f64)> {
    let (a, b) = (norm(from), norm(to));
    if a.is_empty() || b.is_empty() {
        return None;
    }
    if a == b {
        return Some((1., 0.));
    }
    let (af, as_, ao) = unit(&a)?;
    let (bf, bs, bo) = unit(&b)?;
    (af == bf).then_some((as_ / bs, (ao - bo) / bs))
}

pub fn choices(label: &str) -> &'static [&'static str] {
    match unit(label).map(|x| x.0) {
        Some("p") => &["bar", "kPa", "PSI", "mbar", "hPa", "Pa"],
        Some("temp") => &["°C", "°F", "K"],
        Some("difference") => &["Δ°C", "Δ°F", "ΔK"],
        Some("v") => &["km/h", "mph", "m/s"],
        Some("flow") => &["kg/h", "g/s"],
        Some("t") => &["ms", "s"],
        Some("mass") => &["mg", "g"],
        Some("percent") => &["%", "fraction"],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn common_families_respect_dimensions_and_offsets() {
        assert_eq!(conversion("m/s", "km/h"), Some((3.6, 0.)));
        assert_eq!(conversion("RPM", "m/s"), None);
        assert_eq!(conversion("°C", "Δ°C"), None);
        assert_eq!(conversion("mg/str", "mg/cycle"), None);
        assert_eq!(conversion("psig", "psia"), None);
        for a in ["kPa", "°C", "Δ°F", "g", "m/s", "g/s", "ms", "fraction"] {
            for b in choices(a) {
                let (x, y) = conversion(a, b).unwrap();
                let (z, w) = conversion(b, a).unwrap();
                assert!(((10. * x + y) * z + w - 10.).abs() < 1e-10);
            }
        }
    }
}
