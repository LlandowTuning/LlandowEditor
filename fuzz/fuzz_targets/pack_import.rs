//! Definition file (`.ltdef`) import and WinOLS CSV import: any input is read or
//! refused with a message, never a panic (SPEC3 SEC-6).
#![no_main]

use le_core::ltdef;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = ltdef::looks_like(data);
    let _ = ltdef::parse(data);
    let _ = ltdef::read(data, &[], None);
    // Against a project's file, with and without its bytes (the target's checks).
    let here = [ltdef::ElementInfo { element_id: "e1".into(), name: "Flash".into(), length: 4096, sha256: String::new() }];
    let _ = ltdef::read(data, &here, None);
    if let Ok(read) = ltdef::read(data, &here, Some(&[0x5A; 4096])) {
        // What comes through is valid for the file it landed on, and a pack's name is a safe file name.
        for m in &read.imported.pack.maps {
            assert!(m.validate(4096).is_ok());
        }
        for p in &read.imported.pack.patches {
            assert!(p.validate(4096).is_ok());
        }
        let name = ltdef::file_name(&read.imported.pack.name);
        assert!(le_core::project::check_file_name(&name).is_ok());
    }
});
