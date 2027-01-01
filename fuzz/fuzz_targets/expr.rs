//! Formulas (`.ltdef` 6.1): any text parses or is refused with a message, and a
//! formula that parses is evaluated, searched and fitted without a panic or a
//! hang (SPEC3 SEC-6).
#![no_main]

use le_core::expr::{Domain, Expr, Formula, Var};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    for var in [Var::X, Var::Y] {
        if let Ok(e) = Expr::parse(&text, var) {
            for v in [0.0, 1.0, -1.0, 0.5, 1e300, f64::MAX, f64::NAN, f64::INFINITY] {
                let _ = e.eval(v);
            }
        }
    }
    // The same text as a map's formula, with and without a way back, on each kind of storage.
    let (shown, stored) = text.split_once('\n').map_or((&*text, None), |(a, b)| (a, Some(b.to_string())));
    let f = Formula::new(shown, stored);
    let _ = f.check();
    for domain in
        [Domain::Int { lo: 0, hi: 255 }, Domain::Int { lo: -32768, hi: 32767 }, Domain::Int { lo: 0, hi: u32::MAX as i64 }, Domain::F32]
    {
        let _ = f.editing(domain);
        let _ = f.stored_for(1.5, domain);
        let _ = f.linear_fit(domain);
    }
    let _ = f.shown(3.0);
    let _ = le_core::maps::eval_formula(&text, 100.0);
    let _ = le_core::maps::scaling_from_formula(&text);
});
