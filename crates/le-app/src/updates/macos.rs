//! Install a verified release disk image without elevating or interrupting a running editor.

use std::ffi::{CString, c_char, c_int, c_uint};
use std::fs::Permissions;
use std::io;
use std::os::unix::{ffi::OsStrExt, fs::PermissionsExt};
use std::path::Path;
use std::process::{Command, Output};

const BUNDLE: &str = "LlandowEditor.app";
const IDENTIFIER: &str = "wales.tuning.llandoweditor";

pub(super) fn install(dmg: &Path, bundle: &Path, version: &str) -> Result<(), String> {
    let parent = bundle.parent().ok_or("Missing application directory")?;
    let team = signing_team(bundle)?;
    verify(bundle, &team, crate::BUILD)?;
    let stage = private_dir().tempdir_in(parent).map_err(|e| format!("Cannot stage an update beside the editor: {e}"))?;
    let candidate = stage.path().join(BUNDLE);
    copy_from_image(dmg, &candidate)?;
    verify(&candidate, &team, version)?;
    if plist(&candidate, "CFBundleExecutable")? != plist(bundle, "CFBundleExecutable")? {
        return Err("The update is for a different editor executable".into());
    }

    // Both directories stay intact through the atomic exchange. On failure the
    // installed copy is untouched. Keep the old copy until final verification.
    exchange(bundle, &candidate).map_err(|e| format!("Cannot replace the editor: {e}"))?;
    if let Err(error) = verify(bundle, &team, version) {
        if let Err(rollback) = exchange(bundle, &candidate) {
            let _ = stage.keep();
            return Err(format!("{error}. Restore failed ({rollback}). The original is at {}", candidate.display()));
        }
        return Err(error);
    }
    Ok(())
}

fn private_dir() -> tempfile::Builder<'static, 'static> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(".llandow-update-").permissions(Permissions::from_mode(0o700));
    builder
}

fn copy_from_image(dmg: &Path, candidate: &Path) -> Result<(), String> {
    let temp = private_dir().tempdir().map_err(|e| e.to_string())?;
    let mount = temp.path().join("image");
    run(Command::new("/usr/bin/hdiutil").args(["attach", "-readonly", "-noautoopen", "-nobrowse", "-mountpoint"]).arg(&mount).arg(dmg))?;
    let source = mount.join(BUNDLE);
    let copied = if source.is_symlink() || !source.is_dir() {
        Err("The disk image does not contain LlandowEditor.app".to_owned())
    } else {
        run(Command::new("/usr/bin/ditto").arg(source).arg(candidate))
    };
    // Detach on both success and failure, before changing the installed app.
    if run(Command::new("/usr/bin/hdiutil").arg("detach").arg(&mount)).is_err()
        && let Err(error) = run(Command::new("/usr/bin/hdiutil").args(["detach", "-force"]).arg(&mount))
    {
        let _ = temp.keep(); // Never recurse into a still-mounted volume during cleanup.
        return Err(format!("Could not detach {}: {error}", mount.display()));
    }
    copied.map(|_| ())
}

fn signing_team(bundle: &Path) -> Result<String, String> {
    let info = run(Command::new("/usr/bin/codesign").args(["--display", "--verbose=4"]).arg(bundle))?;
    String::from_utf8_lossy(&info.stderr)
        .lines()
        .find_map(|line| line.strip_prefix("TeamIdentifier="))
        .filter(|id| id.len() == 10 && id.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()))
        .map(str::to_owned)
        .ok_or_else(|| "The installed editor has no Developer ID team".into())
}

fn verify(bundle: &Path, team: &str, version: &str) -> Result<(), String> {
    if bundle.is_symlink() || !bundle.is_dir() {
        return Err("Expected an application bundle".into());
    }
    let requirement = format!(
        r#"=anchor apple generic and identifier "{IDENTIFIER}" and certificate leaf[subject.OU] = "{team}" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"#
    );
    // Nested helpers have their own identifiers. Apply our identifier to the outer bundle only.
    run(Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict", "--all-architectures"]).arg(bundle))?;
    run(Command::new("/usr/bin/codesign").args(["--verify", "--all-architectures", "-R", &requirement]).arg(bundle))?;
    if plist(bundle, "CFBundleIdentifier")? != IDENTIFIER || plist(bundle, "CFBundleShortVersionString")? != version {
        return Err("The editor bundle identifier or version does not match the release".into());
    }
    Ok(())
}

fn plist(bundle: &Path, key: &str) -> Result<String, String> {
    let result =
        run(Command::new("/usr/libexec/PlistBuddy").arg("-c").arg(format!("Print :{key}")).arg(bundle.join("Contents/Info.plist")))?;
    Ok(String::from_utf8_lossy(&result.stdout).trim().to_owned())
}

fn run(command: &mut Command) -> Result<Output, String> {
    let result = command.output().map_err(|e| format!("Cannot run {}: {e}", command.get_program().to_string_lossy()))?;
    if !result.status.success() {
        return Err(format!("{} failed: {}", command.get_program().to_string_lossy(), String::from_utf8_lossy(&result.stderr).trim()));
    }
    Ok(result)
}

fn exchange(installed: &Path, staged: &Path) -> io::Result<()> {
    const RENAME_SWAP: c_uint = 2;
    unsafe extern "C" {
        fn renamex_np(from: *const c_char, to: *const c_char, flags: c_uint) -> c_int;
    }
    let from = CString::new(installed.as_os_str().as_bytes())?;
    let to = CString::new(staged.as_os_str().as_bytes())?;
    // SAFETY: Both C strings are NUL-terminated and live throughout the system call.
    if unsafe { renamex_np(from.as_ptr(), to.as_ptr(), RENAME_SWAP) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn atomic_bundle_exchange_is_reversible_and_missing_stage_is_harmless() {
    use std::fs;

    let temp = private_dir().tempdir().unwrap();
    let stage = private_dir().tempdir_in(temp.path()).unwrap();
    let original = temp.path().join(BUNDLE);
    let candidate = stage.path().join(BUNDLE);
    fs::create_dir(&original).unwrap();
    fs::write(original.join("old"), []).unwrap();
    assert!(exchange(&original, &candidate).is_err());
    assert!(original.join("old").exists());
    fs::create_dir(&candidate).unwrap();
    fs::write(candidate.join("new"), []).unwrap();
    exchange(&original, &candidate).unwrap();
    assert!(original.join("new").exists() && candidate.join("old").exists());
    exchange(&original, &candidate).unwrap();
    assert!(original.join("old").exists() && candidate.join("new").exists());
}
