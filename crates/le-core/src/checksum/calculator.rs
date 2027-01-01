//! The checksum calculator: what each built-in algorithm gives over a range,
//! and where the file already holds that result.
//!
//! It only helps to define a [`Block`](super::Block). Nothing here verifies or
//! corrects one, and nothing is written (CHK-4).

use std::borrow::Cow;
use std::ops::Range;

use memchr::memmem;

use super::{Algorithm, Complement, Order};

/// An algorithm to try.
#[derive(Clone, Debug, PartialEq)]
pub struct Method {
    /// A sum or a CRC, as is: the search tries the complements itself.
    pub algorithm: Algorithm,
    /// The value is stored with its inverted copy after it (multipoint
    /// tables). Only the whole pair is searched for.
    pub with_complement: bool,
}

/// One place that holds a result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub offset: usize,
    /// The byte order that matched. High byte first when both do.
    pub order: Order,
    /// What was done to the result before it was stored.
    pub complement: Complement,
    /// Some of its bytes are among the bytes the result was worked out from.
    pub in_range: bool,
}

/// What one method gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub value: u32,
    /// Bytes the value takes, without an inverted copy.
    pub width: usize,
    /// The result is made only of 00 and FF bytes, so it was not searched for.
    pub too_common: bool,
    /// The first places: those next to the range, then the others in file order.
    pub places: Vec<Place>,
    /// There are more places than `places` lists.
    pub more: bool,
}

/// Work out every method over `ranges` of `image`, in the order given, and
/// look for each result. At most `limit` places are listed per method. The
/// inner error says why one method does not fit the range.
pub fn calculate(image: &[u8], ranges: &[Range<usize>], methods: &[Method], limit: usize) -> Result<Vec<Result<Outcome, String>>, String> {
    let data = covered(image, ranges)?;
    Ok(methods.iter().map(|m| outcome(image, ranges, &data, m, limit)).collect())
}

/// The bytes of `ranges`, one after the other.
fn covered<'a>(image: &'a [u8], ranges: &[Range<usize>]) -> Result<Cow<'a, [u8]>, String> {
    let mut parts = Vec::with_capacity(ranges.len());
    let mut total = 0usize;
    for r in ranges {
        let part = image.get(r.clone()).ok_or("The range is reversed or outside the memory.")?;
        total = total.saturating_add(part.len());
        // Also keeps a long list of overlapping ranges from asking for any amount of memory.
        if total > image.len() {
            return Err("The ranges overlap and cover more bytes than the memory holds.".into());
        }
        parts.push(part);
    }
    match parts.as_slice() {
        _ if total == 0 => Err("The range is empty.".into()),
        [one] => Ok(Cow::Borrowed(one)),
        many => Ok(Cow::Owned(many.concat())),
    }
}

fn outcome(image: &[u8], ranges: &[Range<usize>], data: &[u8], method: &Method, limit: usize) -> Result<Outcome, String> {
    let value = match &method.algorithm {
        Algorithm::Sum(s) => s.compute(data)?,
        Algorithm::Crc(c) => c.compute(data)?,
        Algorithm::Routine { .. } => return Err("not a built-in algorithm".into()),
    };
    let width = method.algorithm.value_bytes().ok_or("not a built-in algorithm")?;
    let mut out = Outcome { value, width, too_common: common(&Order::Big.write(value, width)), places: Vec::new(), more: false };
    if out.too_common {
        return Ok(out);
    }
    let mut found: Vec<(bool, Place)> = Vec::new();
    for (pattern, order, complement) in patterns(value, width, method.with_complement) {
        let mut add = |offset: usize| {
            let span = offset..offset + pattern.len();
            let place = Place { offset, order, complement, in_range: ranges.iter().any(|r| r.start < span.end && span.start < r.end) };
            let apart = !ranges.iter().any(|r| r.end == span.start || span.end == r.start);
            if !found.iter().any(|(_, p)| p.offset == offset) {
                found.push((apart, place));
            }
        };
        // The likeliest place, which a short result could push off the end of the list.
        for r in ranges {
            for at in [Some(r.end), r.start.checked_sub(pattern.len())].into_iter().flatten() {
                if image.get(at..).is_some_and(|rest| rest.starts_with(&pattern)) {
                    add(at);
                }
            }
        }
        let finder = memmem::Finder::new(&pattern);
        let mut from = 0;
        // One more than is listed, to know that there are more.
        for _ in 0..=limit {
            let Some(at) = finder.find(&image[from..]).map(|at| from + at) else { break };
            add(at);
            from = at + 1;
        }
    }
    found.sort_by_key(|(apart, p)| (*apart, p.offset));
    out.more = found.len() > limit;
    out.places = found.into_iter().take(limit).map(|(_, p)| p).collect();
    Ok(out)
}

/// Bytes that are found all over a file whatever they mean.
fn common(bytes: &[u8]) -> bool {
    bytes.iter().all(|b| matches!(b, 0x00 | 0xFF))
}

/// The byte strings to look for, each once, with the first form that gives it.
fn patterns(value: u32, width: usize, with_complement: bool) -> Vec<(Vec<u8>, Order, Complement)> {
    let forms: &[(Complement, u32)] = if with_complement {
        &[(Complement::None, value)]
    } else {
        &[(Complement::None, value), (Complement::Ones, !value), (Complement::Twos, value.wrapping_neg())]
    };
    let mut out: Vec<(Vec<u8>, Order, Complement)> = Vec::new();
    for &(complement, stored) in forms {
        for order in [Order::Big, Order::Little] {
            let mut bytes = order.write(stored, width);
            // A negated 0001 is FFFF, as common as the results that are not searched for.
            if common(&bytes) {
                continue;
            }
            if with_complement {
                bytes.extend(order.write(!stored, width));
            }
            if !out.iter().any(|(b, ..)| *b == bytes) {
                out.push((bytes, order, complement));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::{CRC_PRESETS, SumSpec};
    use super::*;

    const DATA: Range<usize> = 0x40..0x48;

    fn sum(word: u8, bits: u8) -> Method {
        Method { algorithm: Algorithm::Sum(SumSpec::new(word, bits, Complement::None, Order::Big)), with_complement: false }
    }

    /// "12345678" at 0x40 in a file that is otherwise 0xEE.
    fn image() -> Vec<u8> {
        let mut b = vec![0xEE; 0x200];
        b[DATA].copy_from_slice(b"12345678");
        b
    }

    fn one(image: &[u8], ranges: &[Range<usize>], method: Method, limit: usize) -> Outcome {
        calculate(image, ranges, &[method], limit).unwrap().remove(0).unwrap()
    }

    fn place(offset: usize, order: Order, complement: Complement) -> Place {
        Place { offset, order, complement, in_range: false }
    }

    #[test]
    fn a_stored_sum_is_found_in_each_order_and_form() {
        // The 16-bit HiLo words of "12345678" add up to D0D4.
        let forms = [(Complement::None, 0xD0D4u16), (Complement::Ones, 0x2F2B), (Complement::Twos, 0x2F2C)];
        for (complement, stored) in forms {
            for (order, bytes) in [(Order::Big, stored.to_be_bytes()), (Order::Little, stored.to_le_bytes())] {
                let mut img = image();
                img[0x123..0x125].copy_from_slice(&bytes);
                let o = one(&img, &[DATA], sum(2, 16), 4);
                assert_eq!((o.value, o.width, o.too_common, o.more), (0xD0D4, 2, false, false));
                assert_eq!(o.places, [place(0x123, order, complement)], "{complement:?} {order:?}");
            }
        }
    }

    #[test]
    fn every_crc_is_found_where_it_is_stored() {
        for (name, spec, _) in CRC_PRESETS {
            let mut img = image();
            let value = spec.compute(&img[DATA]).unwrap();
            let bytes = Order::Little.write(value, spec.bytes());
            img[0x1F0..0x1F0 + bytes.len()].copy_from_slice(&bytes);
            let o = one(&img, &[DATA], Method { algorithm: Algorithm::Crc(*spec), with_complement: false }, 4);
            assert_eq!((o.value, o.places), (value, vec![place(0x1F0, Order::Little, Complement::None)]), "{name}");
        }
    }

    #[test]
    fn a_place_inside_the_range_is_marked() {
        let mut img = image();
        // FF + 01 + 25: the range holds its own 16-bit sum of bytes, 0125.
        img[0x80..0x90].fill(0);
        img[0x80] = 0xFF;
        img[0x84..0x86].copy_from_slice(&[0x01, 0x25]);
        let o = one(&img, std::slice::from_ref(&(0x80..0x90)), sum(1, 16), 4);
        assert_eq!(o.value, 0x0125);
        assert_eq!(o.places, [Place { in_range: true, ..place(0x84, Order::Big, Complement::None) }]);
        // Half inside counts too.
        let mut img = image();
        img[0x47..0x49].copy_from_slice(&[0x01, 0x6D]);
        let sum_now: u32 = img[DATA].iter().map(|&b| b as u32).sum();
        assert_eq!(sum_now, 0x16D);
        let o = one(&img, &[DATA], sum(1, 16), 4);
        assert_eq!(o.places, [Place { in_range: true, ..place(0x47, Order::Big, Complement::None) }]);
    }

    #[test]
    fn results_of_00_and_ff_bytes_are_not_searched_for() {
        let mut img = vec![0u8; 0x100];
        assert!(one(&img, &[DATA], sum(1, 16), 4).too_common);
        img[0x40] = 0xFF;
        let o = one(&img, &[DATA], sum(1, 16), 4);
        assert_eq!((o.value, o.too_common, o.places.len(), o.more), (0x00FF, true, 0, false));
        // 0001 is searched for, its negative FFFF is not.
        img[0x40] = 1;
        img[0x80..0x90].fill(0xFF);
        let o = one(&img, &[DATA], sum(1, 16), 50);
        assert!(!o.too_common);
        assert!(!o.places.is_empty() && o.places.iter().all(|p| p.complement != Complement::Twos), "{:?}", o.places);
    }

    #[test]
    fn places_next_to_the_range_come_first_and_the_list_is_cut() {
        let mut img = image();
        for at in [0x10, 0x20, 0x30, 0x48, 0x100] {
            img[at..at + 2].copy_from_slice(&[0xD0, 0xD4]);
        }
        let offsets = |limit| {
            let o = one(&img, &[DATA], sum(2, 16), limit);
            (o.places.iter().map(|p| p.offset).collect::<Vec<_>>(), o.more)
        };
        assert_eq!(offsets(2), (vec![0x48, 0x10], true));
        assert_eq!(offsets(4), (vec![0x48, 0x10, 0x20, 0x30], true));
        assert_eq!(offsets(5), (vec![0x48, 0x10, 0x20, 0x30, 0x100], false));
    }

    #[test]
    fn a_multipoint_result_needs_its_complement_after_it() {
        let method = Method { algorithm: Algorithm::MULTIPOINT, with_complement: true };
        let mut img = image();
        let value = one(&img, &[DATA], method.clone(), 4).value;
        img[0x100..0x104].copy_from_slice(&value.to_le_bytes());
        assert!(one(&img, &[DATA], method.clone(), 4).places.is_empty(), "the value alone is not enough");
        img[0x104..0x108].copy_from_slice(&(!value).to_le_bytes());
        assert_eq!(one(&img, &[DATA], method, 4).places, [place(0x100, Order::Little, Complement::None)]);
    }

    #[test]
    fn ranges_are_joined_in_the_order_given_and_checked() {
        let img = image();
        let crc = Method { algorithm: Algorithm::Crc(CRC_PRESETS[5].1), with_complement: false };
        let whole = one(&img, &[DATA], crc.clone(), 4).value;
        assert_eq!(one(&img, &[0x40..0x43, 0x43..0x48], crc.clone(), 4).value, whole);
        assert_ne!(one(&img, &[0x43..0x48, 0x40..0x43], crc.clone(), 4).value, whole);
        let methods = [sum(2, 16), sum(1, 8)];
        let r = calculate(&img, std::slice::from_ref(&(0x40..0x43)), &methods, 4).unwrap();
        assert!(r[0].as_ref().is_err_and(|e| e.contains("whole number")), "three bytes are not whole words");
        assert!(r[1].is_ok());
        for bad in [vec![], vec![4..4], vec![0..0x201], vec![0..0x200, 0..0x200]] {
            assert!(calculate(&img, &bad, &methods, 4).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_result_at_the_very_end_is_found_and_the_end_is_safe() {
        let mut img = image();
        img[0x1FE..].copy_from_slice(&[0xD4, 0xD0]);
        assert_eq!(one(&img, &[DATA], sum(2, 16), 4).places, [place(0x1FE, Order::Little, Complement::None)]);
        // The range is the whole file: nothing after it to read.
        one(&img, std::slice::from_ref(&(0..0x200)), sum(4, 32), 4);
    }
}
