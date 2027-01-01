use super::*;

fn x(src: &str, v: f64) -> f64 {
    Expr::parse(src, Var::X).unwrap_or_else(|e| panic!("{src}: {e}")).eval(v)
}

fn bad(src: &str) -> String {
    Expr::parse(src, Var::X).expect_err(src)
}

fn fails(src: &str) -> bool {
    Expr::parse(src, Var::X).is_err()
}

#[test]
fn precedence_and_associativity() {
    assert_eq!(x("1 + 2 * 3", 0.0), 7.0);
    assert_eq!(x("(1 + 2) * 3", 0.0), 9.0);
    assert_eq!(x("10 - 4 - 3", 0.0), 3.0, "left to right");
    assert_eq!(x("100 / 10 / 5", 0.0), 2.0);
    assert_eq!(x("2 ^ 3 ^ 2", 0.0), 512.0, "^ is right-associative");
    assert_eq!(x("(2 ^ 3) ^ 2", 0.0), 64.0);
    assert_eq!(x("-2 ^ 2", 0.0), -4.0, "unary minus is looser than ^");
    assert_eq!(x("(-2) ^ 2", 0.0), 4.0);
    assert_eq!(x("2 ^ -1", 0.0), 0.5, "an exponent may carry a sign");
    assert_eq!(x("2 ^ -x ^ 2", 2.0), 2f64.powf(-4.0));
    assert_eq!(x("--x", 3.0), 3.0);
    assert_eq!(x("2 * -x", 3.0), -6.0);
    assert_eq!(x("2 - -x", 3.0), 5.0);
    assert_eq!(x("-x * 2", 3.0), -6.0);
    assert_eq!(x("2 * 3 ^ 2", 0.0), 18.0, "^ binds tighter than *");
    assert_eq!(x("x * x * 0.0001 - 40", 1000.0), 60.0);
}

#[test]
fn numbers_whitespace_and_exponents() {
    assert_eq!(x("0.5", 0.0), 0.5);
    assert_eq!(x(".5", 0.0), 0.5);
    assert_eq!(x("5.", 0.0), 5.0);
    assert_eq!(x("1e3", 0.0), 1000.0);
    assert_eq!(x("1E3", 0.0), 1000.0);
    assert_eq!(x("2.5e-2", 0.0), 0.025);
    assert_eq!(x("2e+2", 0.0), 200.0);
    assert_eq!(x("  1 \t+\n 2\r\n", 0.0), 3.0);
    assert_eq!(x("x", 7.5), 7.5);
    assert_eq!(x("(x)", 7.5), 7.5);
    assert_eq!(Expr::parse("y * 2", Var::Y).unwrap().eval(4.0), 8.0);
}

#[test]
fn every_function() {
    assert_eq!(x("abs(-3)", 0.0), 3.0);
    assert_eq!(x("min(2, 3)", 0.0), 2.0);
    assert_eq!(x("max(2, 3)", 0.0), 3.0);
    assert_eq!(x("sqrt(16)", 0.0), 4.0);
    assert!((x("exp(1)", 0.0) - std::f64::consts::E).abs() < 1e-12);
    assert!((x("ln(exp(2))", 0.0) - 2.0).abs() < 1e-12);
    assert!((x("log10(1000)", 0.0) - 3.0).abs() < 1e-12);
    assert_eq!(x("pow(2, 10)", 0.0), 1024.0);
    assert_eq!(x("round(2.5)", 0.0), 3.0, "halves go away from zero");
    assert_eq!(x("round(-2.5)", 0.0), -3.0);
    assert_eq!(x("round(2.4)", 0.0), 2.0);
    assert_eq!(x("floor(-1.5)", 0.0), -2.0);
    assert_eq!(x("ceil(1.2)", 0.0), 2.0);
    assert_eq!(x("max(min(x, 10), 0)", 12.0), 10.0);
    assert_eq!(x("sqrt( abs ( x ) )", -9.0), 3.0, "spaces around the bracket");
    assert!(x("min(1/0 - 1/0, 2)", 0.0).is_nan(), "a NaN is not hidden by min");
    assert!(x("max(sqrt(-1), 2)", 0.0).is_nan());
}

#[test]
fn errors_say_what_is_wrong() {
    assert!(bad("").contains("type a formula"));
    assert!(bad("   ").contains("type a formula"));
    assert!(bad("x +").contains("ends too soon"));
    assert!(bad("y").contains("written in x"), "{}", bad("y"));
    assert!(bad("z").contains("\"z\" is not known"));
    assert!(bad("pi * x").contains("\"pi\" is not known"));
    assert!(bad("sin(x)").contains("not a function"));
    assert!(bad("abs(1, 2)").contains("takes 1 argument"));
    assert!(fails("abs()"));
    assert!(bad("min(1)").contains("takes 2 arguments"));
    assert!(bad("pow(1, 2, 3)").contains("takes 2 arguments"));
    assert!(bad("(1 + 2").contains("not closed"));
    assert!(bad("1 + 2)").contains("not expected"));
    assert!(bad("((1)").contains("not closed"));
    assert!(bad("1 2").contains("not expected"));
    assert!(bad("2x").contains("not expected"), "no implicit multiplication");
    assert!(bad("x = 1").contains("\"=\""));
    assert!(bad("\"a\"").contains("not understood"));
    assert!(bad("1,5").contains("not expected"), "no decimal comma");
    assert!(bad("1e").contains("exponent"));
    assert!(bad("1e+").contains("exponent"));
    assert!(bad(".").contains("digits"));
    assert!(fails("1..2"));
    assert!(fails("1.2.3"));
    assert!(bad("1e999").contains("too large"));
    assert!(bad("+x").contains("not understood"), "no unary plus");
    assert!(fails("x ** 2"));
    assert!(bad("é").contains("\"é\""), "{}", bad("é"));
    assert!(bad("x(2)").contains("not a function"));
    assert!(fails("abs x"));
    assert!(fails("x;"));
    assert!(fails("1 +* 2"));
    assert!(bad("1 × 2").contains("×"), "the typed forms are for `typed`");
    assert_eq!(typed("x × 2 ÷ 4 − 1"), "x * 2 / 4 - 1");
    assert_eq!(x(&typed("x × 2 ÷ 4 − 1"), 8.0), 3.0);
}

#[test]
fn length_and_depth_are_bounded() {
    let long = "1+".repeat(MAX_LEN) + "1";
    assert!(bad(&long).contains("bytes long"));
    let ok = "1+".repeat(MAX_LEN / 2 - 1) + "1";
    assert_eq!(x(&ok, 0.0), (MAX_LEN / 2) as f64, "a long but allowed formula");
    let deep = "(".repeat(MAX_DEPTH + 1) + "1" + &")".repeat(MAX_DEPTH + 1);
    assert!(bad(&deep).contains("deep"), "{}", bad(&deep));
    let fine = "(".repeat(MAX_DEPTH) + "1" + &")".repeat(MAX_DEPTH);
    assert_eq!(x(&fine, 0.0), 1.0);
    assert!(bad(&"-".repeat(MAX_DEPTH + 1)).contains("deep"));
    assert!(bad(&format!("{}1", "2^".repeat(MAX_DEPTH + 1))).contains("deep"));
    assert!(bad(&format!("{}1{}", "abs(".repeat(MAX_DEPTH + 1), ")".repeat(MAX_DEPTH + 1))).contains("deep"));
    // The most the length allows, in the shapes that nest or chain.
    for src in ["-".repeat(MAX_LEN), "(".repeat(MAX_LEN), "1+".repeat(MAX_LEN / 2), "x*".repeat(MAX_LEN / 2), "2^".repeat(MAX_LEN / 2)] {
        let _ = Expr::parse(&src, Var::X);
    }
    let chain = "x+".repeat(MAX_LEN / 2 - 1) + "x";
    assert_eq!(x(&chain, 1.0), (MAX_LEN / 2) as f64);
}

#[test]
fn a_result_that_is_not_finite_is_not_a_number() {
    assert!(x("1 / 0", 0.0).is_infinite());
    assert!(x("sqrt(-1)", 0.0).is_nan());
    assert!(x("ln(0)", 0.0).is_infinite());
    assert!(x("(-8) ^ 0.5", 0.0).is_nan());
    assert!(x("exp(1000)", 0.0).is_infinite());
    let f = Formula::new("100 / x", None);
    assert!(f.shown(0.0).is_nan(), "the cell is an error, not inf");
    assert_eq!(f.shown(4.0), 25.0);
    let f = Formula::new("sqrt(x)", None);
    assert!(f.shown(-1.0).is_nan());
}

/// A small deterministic generator, so the property tests need no crate.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

#[test]
fn random_text_never_panics() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let alphabet: Vec<char> = "0123456789.eE+-*/^(),xy abs min max sqrt exp ln log10 pow round floor ceil\t\n_×é€\u{0}".chars().collect();
    for round in 0..20_000 {
        let len = (rng.next() % 80) as usize;
        let s: String = if round % 3 == 0 {
            // Any bytes at all, kept as far as they are text.
            let bytes: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
            String::from_utf8_lossy(&bytes).into_owned()
        } else {
            (0..len).map(|_| alphabet[(rng.next() % alphabet.len() as u64) as usize]).collect()
        };
        for var in [Var::X, Var::Y] {
            if let Ok(e) = Expr::parse(&s, var) {
                for v in [0.0, -1.0, 1e300, f64::NAN, f64::INFINITY] {
                    let _ = e.eval(v);
                }
            }
        }
        let f = Formula::new(s.clone(), Some(s));
        let _ = f.check();
        let _ = f.shown(3.0);
    }
}

#[test]
fn a_formula_is_parsed_once_and_compares_by_its_text() {
    let a = Formula::new("x * 2", None);
    let b = a.clone();
    assert_eq!(a.shown(2.0), 4.0);
    assert_eq!(b.shown(3.0), 6.0);
    assert_eq!(a, b);
    assert_ne!(a, Formula::new("x * 2", Some("y / 2".into())));
    assert!(Formula::new("x +", None).check().is_err());
    assert!(Formula::new("x", Some("x".into())).check().is_err(), "the inverse is a formula of y");
    let j = serde_json::to_value(Formula::new("x * 2", Some("y / 2".into()))).unwrap();
    assert_eq!(j, serde_json::json!({ "toShown": "x * 2", "toStored": "y / 2" }));
    let j = serde_json::to_value(Formula::new("x * 2", None)).unwrap();
    assert_eq!(j, serde_json::json!({ "toShown": "x * 2" }));
    let back: Formula = serde_json::from_str(r#"{ "toShown": "x", "extra": 1 }"#).unwrap();
    assert_eq!(back, Formula::new("x", None));
}

const U8: Domain = Domain::Int { lo: 0, hi: 255 };
const I8: Domain = Domain::Int { lo: -128, hi: 127 };
const U16: Domain = Domain::Int { lo: 0, hi: 65_535 };
const U32: Domain = Domain::Int { lo: 0, hi: 4_294_967_295 };

#[test]
fn editing_is_decided_from_the_formula_and_the_storage() {
    let f = Formula::new("x * x * 0.0001 - 40", None);
    assert_eq!(f.editing(U8), Editing::Search { rising: true });
    assert_eq!(f.editing(U16), Editing::Search { rising: true });
    assert_eq!(f.editing(U32), Editing::Search { rising: true });
    // The same square over a signed range turns at 0: not steady.
    let Editing::ReadOnly(why) = f.editing(I8) else { panic!("{:?}", f.editing(I8)) };
    assert!(why.contains("steadily") && why.contains("to stored"), "{why}");
    // With the way back given it is editable whatever the shape.
    let g = Formula::new("x * x * 0.0001 - 40", Some("sqrt((y + 40) / 0.0001)".into()));
    assert_eq!(g.editing(I8), Editing::Inverse);
    // Falling.
    assert_eq!(Formula::new("1000 - x * 2", None).editing(U8), Editing::Search { rising: false });
    // A plateau is not steady.
    assert!(matches!(Formula::new("floor(x / 2)", None).editing(U8), Editing::ReadOnly(_)));
    // No number at some stored value.
    let Editing::ReadOnly(why) = Formula::new("100 / x", None).editing(U8) else { panic!() };
    assert!(why.contains("no number"), "{why}");
    assert_eq!(Formula::new("100 / (x + 1)", None).editing(U8), Editing::Search { rising: false });
    // A formula that does not read, or an inverse that does not.
    assert!(matches!(Formula::new("x +", None).editing(U8), Editing::ReadOnly(_)));
    assert!(matches!(Formula::new("x", Some("y +".into())).editing(U8), Editing::ReadOnly(_)));
    // A one-number domain (a one-bit field has two) is trivially steady.
    assert_eq!(Formula::new("x * 5", None).editing(Domain::Int { lo: 0, hi: 1 }), Editing::Search { rising: true });
    assert!(Editing::Search { rising: true }.is_editable() && !Editing::ReadOnly("x".into()).is_editable());
}

#[test]
fn steadiness_of_a_wide_range_is_judged_by_a_sample() {
    // 2^32 numbers cannot all be tried; a few thousand are, with both ends and the turning places.
    let f = Formula::new("x * 0.001", None);
    assert_eq!(f.editing(U32), Editing::Search { rising: true });
    assert!(Domain::Int { lo: 0, hi: u32::MAX as i64 }.sample().len() < 5000);
    // A turn at 0 on a signed 32-bit range is caught.
    let i32d = Domain::Int { lo: i32::MIN as i64, hi: i32::MAX as i64 };
    assert!(matches!(Formula::new("abs(x)", None).editing(i32d), Editing::ReadOnly(_)));
    // Floats: sampled over the bit patterns and the decades.
    assert_eq!(Formula::new("x * 2 + 1", None).editing(Domain::F32), Editing::Search { rising: true });
    assert!(matches!(Formula::new("x * x", None).editing(Domain::F32), Editing::ReadOnly(_)));
    assert!(matches!(Formula::new("sqrt(x)", None).editing(Domain::F32), Editing::ReadOnly(_)), "no number below 0");
    assert!(Domain::F32.sample().len() < 5000);
}

#[test]
fn a_typed_value_finds_its_stored_number_by_search() {
    // Rising, unsigned, 8-bit.
    let f = Formula::new("x * x * 0.0001 - 40", None);
    for stored in [0.0, 1.0, 17.0, 128.0, 254.0, 255.0] {
        let y = f.shown(stored);
        assert_eq!(f.stored_for(y, U8), Ok((stored, false)), "{stored}");
    }
    // Between two: the nearer.
    let (a, b) = (f.shown(100.0), f.shown(101.0));
    assert_eq!(f.stored_for(a + (b - a) * 0.4, U8).unwrap().0, 100.0);
    assert_eq!(f.stored_for(a + (b - a) * 0.6, U8).unwrap().0, 101.0);
    // Out of reach holds the end and says so.
    assert_eq!(f.stored_for(-1e6, U8), Ok((0.0, true)));
    assert_eq!(f.stored_for(1e6, U8), Ok((255.0, true)));
    // Exactly at an end is not "out".
    assert_eq!(f.stored_for(f.shown(255.0), U8), Ok((255.0, false)));
    // Falling, signed.
    let g = Formula::new("50 - x * 0.5", None);
    assert_eq!(g.editing(I8), Editing::Search { rising: false });
    for stored in [-128.0, -1.0, 0.0, 99.0, 127.0] {
        assert_eq!(g.stored_for(g.shown(stored), I8), Ok((stored, false)), "{stored}");
    }
    assert_eq!(g.stored_for(1e6, I8), Ok((-128.0, true)));
    assert_eq!(g.stored_for(-1e6, I8), Ok((127.0, true)));
    // 16-bit, and a 32-bit range found in 32 steps.
    let h = Formula::new("ln(x + 1)", None);
    assert_eq!(h.stored_for(h.shown(40_000.0), U16), Ok((40_000.0, false)));
    assert_eq!(h.stored_for(h.shown(4_000_000_000.0), U32), Ok((4_000_000_000.0, false)));
    // A tie goes to the even number.
    let t = Formula::new("x * 2", None);
    assert_eq!(t.stored_for(5.0, U8), Ok((2.0, false)));
    assert_eq!(t.stored_for(7.0, U8), Ok((4.0, false)));
    // Not a number, or no way back.
    assert!(f.stored_for(f64::NAN, U8).is_err());
    assert!(f.stored_for(f64::INFINITY, U8).is_err());
    let Err(why) = f.stored_for(1.0, I8) else { panic!() };
    assert!(why.contains("steadily"), "{why}");
}

#[test]
fn floats_are_searched_on_the_float() {
    let f = Formula::new("x * 3 - 2", None);
    for stored in [0.0f32, 1.5, -7.25, 123456.0, -0.001] {
        let y = f.shown(f64::from(stored));
        let (n, clamped) = f.stored_for(y, Domain::F32).unwrap();
        assert!(!clamped);
        // The nearest float to the answer: shown again it is within one float step.
        assert!((f.shown(n) - y).abs() <= (f64::from(stored).abs() * 3.0 + 2.0) * 2f64.powi(-22), "{stored}: {n}");
    }
    assert!(f.stored_for(1e300, Domain::F32).unwrap().1);
    assert_eq!(f.stored_for(1e300, Domain::F32).unwrap().0, f64::from(f32::MAX));
    assert_eq!(f.stored_for(-1e300, Domain::F32).unwrap().0, f64::from(-f32::MAX));
    // The keys order floats as numbers.
    assert!(key_of(-1.0) < key_of(-0.5) && key_of(-0.5) < key_of(0.0) && key_of(0.0) < key_of(0.5));
    for v in [0.0f32, 1.0, -1.0, f32::MAX, -f32::MAX, 1e-30] {
        assert_eq!(from_key(key_of(v)).to_bits(), v.to_bits());
    }
    // Falling over floats.
    let g = Formula::new("10 - x", None);
    assert_eq!(g.editing(Domain::F32), Editing::Search { rising: false });
    let (n, _) = g.stored_for(2.5, Domain::F32).unwrap();
    assert!((n - 7.5).abs() < 1e-5, "{n}");
}

#[test]
fn an_explicit_inverse_is_used_as_it_is() {
    let f = Formula::new("x * x * 0.0001 - 40", Some("sqrt((y + 40) / 0.0001)".into()));
    let (n, clamped) = f.stored_for(f.shown(200.0), U8).unwrap();
    assert!(!clamped && (n - 200.0).abs() < 1e-9, "{n}");
    // Outside what the formula has a number for: an error, not a clamp.
    let Err(e) = f.stored_for(-100.0, U8) else { panic!() };
    assert!(e.contains("gives no number"), "{e}");
    let g = Formula::new("x + 1", Some("y - 1".into()));
    assert_eq!(g.stored_for(11.0, U8), Ok((10.0, false)));
    assert_eq!(g.stored_for(1000.0, U8), Ok((999.0, false)), "rounding and clamping to the cell is the caller's");
}

#[test]
fn the_linear_fit_is_the_nearest_line() {
    let f = Formula::new("x * 0.5 + 3", None);
    assert_eq!(f.linear_fit(U8), Some((0.5, 3.0)));
    let f = Formula::new("x * x * 0.0001 - 40", None);
    let (a, b) = f.linear_fit(U8).unwrap();
    // The line through a rising square: a slope between its ends' slopes, the right sign.
    assert!(a > 0.0 && a < 0.1, "{a}");
    assert!(b < -40.0, "{b}");
    assert_eq!(Formula::new("5", None).linear_fit(U8), None, "no slope");
    assert_eq!(Formula::new("1 / 0", None).linear_fit(U8), None);
    assert!(Formula::new("x * 2", None).linear_fit(Domain::F32).is_some());
    assert_eq!(Formula::new("x * 2", None).linear_fit(Domain::Int { lo: 3, hi: 3 }), None, "one number says nothing");
}
