//! Installing a downloaded update: checking that the downloaded binary is valid (PE on Windows,
//! Mach-O / signed `.app` bundle on macOS), deciding where it goes, and swapping it in once the
//! app has exited.
//!
//! - **Windows:** a running `.exe` can't be overwritten, so the new one is staged next to it and a
//!   tiny `cmd` script waits for the process to end, moves the staged file into place and (when
//!   asked) starts the new version.
//! - **macOS:** the zipped `.app` bundle is unpacked and verified next to the running bundle, then
//!   a detached `/bin/sh` script waits for the process to end, atomically swaps the bundle in place
//!   with rollback on failure, cleans up staging, and (when asked) relaunches with `open -n`.

use std::io::Read;
use std::path::{Path, PathBuf};

/// Anything smaller can't be a real RustGuitar build (an error page, a truncated download).
pub const MIN_EXE_BYTES: u64 = 512 * 1024;

/// Checks the start of a file for a PE executable: the `MZ` DOS header whose `e_lfanew`
/// field points at a `PE\0\0` signature, and a plausible size.
pub fn check_pe(head: &[u8], file_len: u64) -> Result<(), String> {
    const NOT_EXE: &str = "The download isn't a Windows program (its header is wrong); nothing was changed.";
    if file_len < MIN_EXE_BYTES {
        return Err(format!("The download is too small to be RustGuitar ({file_len} bytes); nothing was changed."));
    }
    if head.len() < 0x40 || !head.starts_with(b"MZ") {
        return Err(NOT_EXE.into());
    }
    let pe = u32::from_le_bytes([head[0x3C], head[0x3D], head[0x3E], head[0x3F]]) as usize;
    match head.get(pe..pe + 4) {
        Some(sig) if sig == b"PE\0\0" => Ok(()),
        _ => Err(NOT_EXE.into()),
    }
}

/// [`check_pe`] on a file.
pub fn verify_exe(path: &Path) -> Result<(), String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("Couldn't read the download: {e}"))?;
    let len = file.metadata().map_err(|e| format!("Couldn't read the download: {e}"))?.len();
    let mut head = Vec::with_capacity(4096);
    file.by_ref().take(4096).read_to_end(&mut head).map_err(|e| format!("Couldn't read the download: {e}"))?;
    check_pe(&head, len)
}

/// Where the new version goes. A versioned portable build (`RustGuitar-v0.1.1.exe`) in a
/// writable folder becomes `RustGuitar-v0.1.2.exe` beside it and the old file is removed
/// (`true`); anything else (renamed, or a folder we can't write) is replaced in place.
pub fn resolve_target(current_exe: &Path, dir_writable: bool, exe_prefix: &str, asset_name: &str) -> (PathBuf, bool) {
    let asset = Path::new(asset_name).file_name().and_then(|s| s.to_str()).filter(|s| !s.is_empty());
    let current_name = current_exe.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let versioned = !exe_prefix.is_empty() && current_name.to_ascii_lowercase().starts_with(&exe_prefix.to_ascii_lowercase());
    if dir_writable
        && versioned
        && let (Some(dir), Some(asset)) = (current_exe.parent(), asset)
    {
        let target = dir.join(asset);
        let delete_old = target != current_exe;
        return (target, delete_old);
    }
    (current_exe.to_path_buf(), false)
}

/// A verified update waiting for the app to exit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staged {
    /// The downloaded, verified file (`.exe` on Windows, `.app` bundle on macOS).
    pub staging: PathBuf,
    /// Where it will be moved.
    pub target: PathBuf,
    /// The running exe, deleted afterwards when it differs from `target`.
    pub old: Option<PathBuf>,
    /// Temporary staging directory removed after applying (macOS).
    pub cleanup_dir: Option<PathBuf>,
}

/// Checks the start of a file for a 64-bit Mach-O or Universal (Fat) binary magic and a plausible size.
pub fn check_macho(head: &[u8], file_len: u64) -> Result<(), String> {
    const NOT_MACHO: &str = "The download isn't a macOS program (its header is wrong); nothing was changed.";
    if file_len < MIN_EXE_BYTES {
        return Err(format!("The download is too small to be RustGuitar ({file_len} bytes); nothing was changed."));
    }
    if head.len() < 4 {
        return Err(NOT_MACHO.into());
    }
    let magic = [head[0], head[1], head[2], head[3]];
    // Mach-O 64-bit (BE/LE) and Fat/Universal 32/64-bit (BE/LE).
    const MAGICS: &[[u8; 4]] = &[
        [0xFE, 0xED, 0xFA, 0xCF],
        [0xCF, 0xFA, 0xED, 0xFE],
        [0xCA, 0xFE, 0xBA, 0xBE],
        [0xBE, 0xBA, 0xFE, 0xCA],
        [0xCA, 0xFE, 0xBA, 0xBF],
        [0xBF, 0xBA, 0xFE, 0xCA],
    ];
    if MAGICS.contains(&magic) { Ok(()) } else { Err(NOT_MACHO.into()) }
}

/// [`check_macho`] on a file.
pub fn verify_macho(path: &Path) -> Result<(), String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("Couldn't read the downloaded app binary: {e}"))?;
    let len = file.metadata().map_err(|e| format!("Couldn't read the downloaded app binary: {e}"))?.len();
    let mut head = [0u8; 4];
    file.read_exact(&mut head).map_err(|e| format!("Couldn't read the downloaded app binary: {e}"))?;
    check_macho(&head, len)
}

/// Extracts the enclosing `.app` bundle path from `.../Foo.app/Contents/MacOS/<bin>`.
pub fn macos_app_bundle(current_exe: &Path) -> Option<PathBuf> {
    let macos_dir = current_exe.parent()?;
    if macos_dir.file_name()?.to_str()? != "MacOS" {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name()?.to_str()? != "Contents" {
        return None;
    }
    let bundle = contents_dir.parent()?;
    let name = bundle.file_name()?.to_str()?;
    name.ends_with(".app").then(|| bundle.to_path_buf())
}

/// True when macOS Gatekeeper launched the bundle from a read-only App Translocation mount.
pub fn is_macos_translocated(bundle: &Path) -> bool {
    bundle.components().any(|c| c.as_os_str() == "AppTranslocation")
}

/// True when the bundle is running directly from a mounted disk image under `/Volumes`.
pub fn is_macos_disk_image(bundle: &Path) -> bool {
    bundle.starts_with("/Volumes")
}

/// Returns the `.app` bundle path when it is safe to update in place, or a clear user-facing error.
pub fn validate_macos_bundle_location(current_exe: &Path) -> Result<PathBuf, String> {
    let bundle = macos_app_bundle(current_exe)
        .ok_or("This copy isn't running from a RustGuitar.app bundle. Download the latest release from GitHub instead.")?;
    if is_macos_translocated(&bundle) {
        return Err(
            "macOS is running RustGuitar from a temporary read-only location. Move RustGuitar.app to your Applications folder first, then try updating again."
                .into(),
        );
    }
    if is_macos_disk_image(&bundle) {
        return Err(
            "RustGuitar is running directly from a disk image. Copy RustGuitar.app to your Applications folder first, then try updating again."
                .into(),
        );
    }
    Ok(bundle)
}

fn sh_quote(p: &Path) -> Result<String, String> {
    let s = p.to_str().ok_or("the program's folder name can't be used by the updater")?;
    if s.contains(['\0', '\r', '\n']) {
        return Err("the program's folder name can't be used by the updater".into());
    }
    Ok(format!("'{}'", s.replace('\'', "'\\''")))
}

/// The `/bin/sh` script that atomically swaps a verified macOS `.app` bundle once `pid` exits.
pub fn macos_apply_script(staged: &Staged, pid: u32, relaunch: bool) -> Result<String, String> {
    let src = sh_quote(&staged.staging)?;
    let dst = sh_quote(&staged.target)?;
    let backup_path = {
        let mut os = staged.target.as_os_str().to_os_string();
        os.push(".previous");
        PathBuf::from(os)
    };
    let backup = sh_quote(&backup_path)?;
    let cleanup = staged.cleanup_dir.as_deref().map(sh_quote).transpose()?;

    let mut s = String::new();
    let mut line = |l: &str| {
        s.push_str(l);
        s.push('\n');
    };
    line("#!/bin/sh");
    line(&format!("PID={pid}"));
    line(&format!("SRC={src}"));
    line(&format!("DST={dst}"));
    line(&format!("BAK={backup}"));
    line("TRIES=0");
    line("while kill -0 \"$PID\" 2>/dev/null; do");
    line("    TRIES=$((TRIES + 1))");
    line("    if [ \"$TRIES\" -ge 60 ]; then");
    line("        break");
    line("    fi");
    line("    sleep 1");
    line("done");
    line("rm -rf \"$BAK\"");
    line("if [ -d \"$DST\" ]; then");
    line("    if mv \"$DST\" \"$BAK\"; then");
    line("        if mv \"$SRC\" \"$DST\"; then");
    line("            rm -rf \"$BAK\"");
    line("        else");
    line("            mv \"$BAK\" \"$DST\" >/dev/null 2>&1 || true");
    line("        fi");
    line("    fi");
    line("else");
    line("    mv \"$SRC\" \"$DST\" >/dev/null 2>&1 || true");
    line("fi");
    if let Some(dir) = cleanup {
        line(&format!("rm -rf {dir}"));
    }
    if relaunch {
        line("open -n \"$DST\" >/dev/null 2>&1 &");
    }
    line("rm -f \"$0\"");
    Ok(s)
}

/// Unpacks a macOS release `.zip` with `ditto`, verifies the `.app` bundle structure,
/// checks the binary's Mach-O header, and verifies code signing (`codesign --verify --deep --strict`).
#[cfg(target_os = "macos")]
pub fn unpack_and_verify_macos_app(zip_path: &Path, stage_dir: &Path, binary_name: &str) -> Result<PathBuf, String> {
    let status = std::process::Command::new("/usr/bin/ditto")
        .arg("-x")
        .arg("-k")
        .arg(zip_path)
        .arg(stage_dir)
        .status()
        .map_err(|e| format!("Couldn't run ditto to unpack the update: {e}"))?;
    if !status.success() {
        return Err("Couldn't unpack the downloaded macOS update archive.".into());
    }

    let preferred = stage_dir.join("RustGuitar.app");
    let bundle = if preferred.is_dir() {
        preferred
    } else {
        let mut apps: Vec<PathBuf> = std::fs::read_dir(stage_dir)
            .map_err(|e| format!("Couldn't read the unpacked update folder: {e}"))?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir() && p.extension().is_some_and(|ext| ext == "app"))
            .collect();
        if apps.len() == 1 {
            apps.remove(0)
        } else {
            return Err("The downloaded archive doesn't contain a single .app bundle.".into());
        }
    };

    if !bundle.join("Contents").join("Info.plist").is_file() {
        return Err("The downloaded app bundle is missing Contents/Info.plist.".into());
    }
    let bin = bundle.join("Contents").join("MacOS").join(binary_name);
    verify_macho(&bin)?;

    let verify = std::process::Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(&bundle)
        .status()
        .map_err(|e| format!("Couldn't verify the app signature: {e}"))?;
    if !verify.success() {
        return Err("The downloaded app bundle failed code-signature verification; nothing was changed.".into());
    }
    Ok(bundle)
}

/// The `cmd` script that applies `staged` once process `pid` has exited.
pub fn apply_script(staged: &Staged, pid: u32, relaunch: bool) -> Result<String, String> {
    fn batch_path(p: &Path) -> Result<String, String> {
        let s = p.to_str().ok_or("the program's folder name can't be used by the updater")?;
        if s.contains(['"', '\r', '\n']) {
            return Err("the program's folder name can't be used by the updater".into());
        }
        Ok(s.replace('%', "%%"))
    }
    let src = batch_path(&staged.staging)?;
    let dst = batch_path(&staged.target)?;
    let mut s = String::new();
    let mut line = |l: &str| {
        s.push_str(l);
        s.push_str("\r\n");
    };
    line("@echo off");
    line("setlocal EnableExtensions");
    line(&format!("set \"PID={pid}\""));
    line(&format!("set \"SRC={src}\""));
    line(&format!("set \"DST={dst}\""));
    // wait (up to a minute) for the app to exit and release its exe
    line("set /a TRIES=0");
    line(":wait");
    line("tasklist /NH /FI \"PID eq %PID%\" 2>nul | find \"%PID%\" >nul");
    line("if not errorlevel 1 (");
    line("    set /a TRIES+=1");
    line("    if %TRIES% GEQ 60 goto apply");
    line("    timeout /t 1 /nobreak >nul");
    line("    goto wait");
    line(")");
    line(":apply");
    line("set /a MOVES=0");
    line(":move");
    line("move /Y \"%SRC%\" \"%DST%\" >nul 2>&1");
    line("if not errorlevel 1 goto moved");
    line("copy /Y \"%SRC%\" \"%DST%\" >nul 2>&1");
    line("if not errorlevel 1 (");
    line("    del /F /Q \"%SRC%\" >nul 2>&1");
    line("    goto moved");
    line(")");
    line("set /a MOVES+=1");
    line("if %MOVES% LSS 5 (");
    line("    timeout /t 1 /nobreak >nul");
    line("    goto move");
    line(")");
    line("goto done");
    line(":moved");
    if let Some(old) = &staged.old {
        line(&format!("set \"OLD={}\"", batch_path(old)?));
        line("if /I not \"%OLD%\"==\"%DST%\" del /F /Q \"%OLD%\" >nul 2>&1");
    }
    line(":done");
    if relaunch {
        line("start \"\" \"%DST%\"");
    }
    line("del /F /Q \"%~f0\" >nul 2>&1");
    Ok(s)
}

/// Writes the apply script to the temp folder and starts it hidden. Call while exiting.
#[cfg(windows)]
pub fn spawn_apply(staged: &Staged, script_name: &str, relaunch: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let script = apply_script(staged, std::process::id(), relaunch)?;
    let path = std::env::temp_dir().join(script_name);
    std::fs::write(&path, script).map_err(|e| format!("couldn't write the update script: {e}"))?;
    std::process::Command::new("cmd.exe")
        .arg("/C")
        .arg(&path)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("couldn't start the update script: {e}"))?;
    Ok(())
}

/// Writes the macOS apply script to the temp folder and starts it detached. Call while exiting.
#[cfg(target_os = "macos")]
pub fn spawn_apply(staged: &Staged, script_name: &str, relaunch: bool) -> Result<(), String> {
    use std::process::Stdio;
    let script = macos_apply_script(staged, std::process::id(), relaunch)?;
    let path = std::env::temp_dir().join(script_name);
    std::fs::write(&path, script).map_err(|e| format!("couldn't write the update script: {e}"))?;
    std::process::Command::new("/bin/sh")
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("couldn't start the update script: {e}"))?;
    Ok(())
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn spawn_apply(_staged: &Staged, _script_name: &str, _relaunch: bool) -> Result<(), String> {
    Err("updating in place is only supported on Windows and macOS".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_exe(pe_offset: usize) -> Vec<u8> {
        let mut head = vec![0u8; 4096];
        head[..2].copy_from_slice(b"MZ");
        head[0x3C..0x40].copy_from_slice(&(pe_offset as u32).to_le_bytes());
        head[pe_offset..pe_offset + 4].copy_from_slice(b"PE\0\0");
        head
    }

    #[test]
    fn accepts_only_real_executables() {
        let big = MIN_EXE_BYTES * 10;
        assert!(check_pe(&fake_exe(0x80), big).is_ok());
        assert!(check_pe(&fake_exe(0x80), MIN_EXE_BYTES - 1).is_err(), "too small");
        let mut no_mz = fake_exe(0x80);
        no_mz[0] = b'<';
        assert!(check_pe(&no_mz, big).is_err(), "an HTML error page");
        let mut no_pe = fake_exe(0x80);
        no_pe[0x80] = 0;
        assert!(check_pe(&no_pe, big).is_err(), "MZ without a PE header");
        let mut far = fake_exe(0x80);
        far[0x3C..0x40].copy_from_slice(&100_000u32.to_le_bytes());
        assert!(check_pe(&far, big).is_err(), "PE offset outside the header");
        assert!(check_pe(b"MZ", big).is_err(), "truncated header");
    }

    #[test]
    fn verifies_files_on_disk() {
        let path = std::env::temp_dir().join(format!("rg-services-exe-{}.bin", std::process::id()));
        let mut bytes = fake_exe(0x100);
        bytes.resize(MIN_EXE_BYTES as usize + 1, 0);
        std::fs::write(&path, &bytes).unwrap();
        assert!(verify_exe(&path).is_ok());
        std::fs::write(&path, b"<html>Not Found</html>").unwrap();
        assert!(verify_exe(&path).is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn target_paths() {
        let cur = Path::new("C:/Apps/RustGuitar-v0.1.1.exe");
        assert_eq!(
            resolve_target(cur, true, "RustGuitar-v", "RustGuitar-v0.1.2.exe"),
            (PathBuf::from("C:/Apps/RustGuitar-v0.1.2.exe"), true)
        );
        // re-installing the same version replaces in place without deleting it
        assert_eq!(resolve_target(cur, true, "RustGuitar-v", "RustGuitar-v0.1.1.exe"), (cur.to_path_buf(), false));
        // a renamed exe, or a folder we can't write, is replaced in place
        let renamed = Path::new("C:/Apps/guitar.exe");
        assert_eq!(resolve_target(renamed, true, "RustGuitar-v", "RustGuitar-v0.1.2.exe"), (renamed.to_path_buf(), false));
        assert_eq!(resolve_target(cur, false, "RustGuitar-v", "RustGuitar-v0.1.2.exe"), (cur.to_path_buf(), false));
        // the asset name can't climb out of the folder
        assert_eq!(resolve_target(cur, true, "RustGuitar-v", "..\\..\\evil.exe").0.parent(), Some(Path::new("C:/Apps")));
    }

    #[test]
    fn apply_script_contents() {
        let staged = Staged {
            staging: PathBuf::from("C:/Apps/RustGuitar-update.exe"),
            target: PathBuf::from("C:/Apps/RustGuitar-v0.1.2.exe"),
            old: Some(PathBuf::from("C:/Apps/RustGuitar-v0.1.1.exe")),
            cleanup_dir: None,
        };
        let s = apply_script(&staged, 4242, true).unwrap();
        assert!(s.contains("set \"PID=4242\""));
        assert!(s.contains("set \"DST=C:/Apps/RustGuitar-v0.1.2.exe\""));
        assert!(s.contains("del /F /Q \"%OLD%\""));
        assert!(s.contains("start \"\" \"%DST%\""));
        let quiet = apply_script(&Staged { old: None, ..staged.clone() }, 1, false).unwrap();
        assert!(!quiet.contains("start \"\""));
        assert!(!quiet.contains("%OLD%"));
        let percent = apply_script(&Staged { target: PathBuf::from("C:/100% Apps/x.exe"), ..staged.clone() }, 1, false).unwrap();
        assert!(percent.contains("C:/100%% Apps/x.exe"));
        assert!(apply_script(&Staged { target: PathBuf::from("C:/a\"b/x.exe"), ..staged }, 1, false).is_err());
    }

    #[test]
    fn accepts_only_real_macho_binaries() {
        let big = MIN_EXE_BYTES * 4;
        assert!(check_macho(&[0xCF, 0xFA, 0xED, 0xFE], big).is_ok(), "64-bit LE");
        assert!(check_macho(&[0xFE, 0xED, 0xFA, 0xCF], big).is_ok(), "64-bit BE");
        assert!(check_macho(&[0xCA, 0xFE, 0xBA, 0xBE], big).is_ok(), "universal fat BE");
        assert!(check_macho(&[0xBE, 0xBA, 0xFE, 0xCA], big).is_ok(), "universal fat LE");
        assert!(check_macho(&[0xCA, 0xFE, 0xBA, 0xBF], big).is_ok(), "universal fat64 BE");
        assert!(check_macho(&[0xBF, 0xBA, 0xFE, 0xCA], big).is_ok(), "universal fat64 LE");
        assert!(check_macho(&[0xCF, 0xFA, 0xED, 0xFE], MIN_EXE_BYTES - 1).is_err(), "too small");
        assert!(check_macho(b"MZ\x90\x00", big).is_err(), "PE is not Mach-O");
        assert!(check_macho(b"<html>", big).is_err(), "HTML error page");
        assert!(check_macho(b"\xCF\xFA", big).is_err(), "truncated header");
    }

    #[test]
    fn detects_macos_bundle_locations() {
        let ok = Path::new("/Applications/RustGuitar.app/Contents/MacOS/rustguitar");
        assert_eq!(macos_app_bundle(ok), Some(PathBuf::from("/Applications/RustGuitar.app")));
        assert_eq!(validate_macos_bundle_location(ok), Ok(PathBuf::from("/Applications/RustGuitar.app")));

        assert_eq!(macos_app_bundle(Path::new("/Users/me/target/debug/rustguitar")), None);
        assert!(validate_macos_bundle_location(Path::new("/Users/me/target/debug/rustguitar")).is_err());

        let translocated = Path::new("/private/var/folders/xx/yy/T/AppTranslocation/1234/d/RustGuitar.app/Contents/MacOS/rustguitar");
        assert!(is_macos_translocated(&macos_app_bundle(translocated).unwrap()));
        assert!(validate_macos_bundle_location(translocated).unwrap_err().contains("temporary read-only"));

        let dmg = Path::new("/Volumes/RustGuitar/RustGuitar.app/Contents/MacOS/rustguitar");
        assert!(is_macos_disk_image(&macos_app_bundle(dmg).unwrap()));
        assert!(validate_macos_bundle_location(dmg).unwrap_err().contains("disk image"));
    }

    #[test]
    fn macos_apply_script_contents() {
        let staged = Staged {
            staging: PathBuf::from("/Applications/.RustGuitar-update-staging/RustGuitar.app"),
            target: PathBuf::from("/Applications/RustGuitar.app"),
            old: None,
            cleanup_dir: Some(PathBuf::from("/Applications/.RustGuitar-update-staging")),
        };
        let s = macos_apply_script(&staged, 9876, true).unwrap();
        assert!(s.starts_with("#!/bin/sh\n"));
        assert!(s.contains("PID=9876"));
        assert!(s.contains("SRC='/Applications/.RustGuitar-update-staging/RustGuitar.app'"));
        assert!(s.contains("DST='/Applications/RustGuitar.app'"));
        assert!(s.contains("BAK='/Applications/RustGuitar.app.previous'"));
        assert!(s.contains("rm -rf '/Applications/.RustGuitar-update-staging'"));
        assert!(s.contains("open -n \"$DST\""));
        assert!(s.contains("rm -f \"$0\""));

        let quoted = Staged { target: PathBuf::from("/Users/o'brien/My Apps/RustGuitar.app"), cleanup_dir: None, ..staged.clone() };
        let q = macos_apply_script(&quoted, 1, false).unwrap();
        assert!(q.contains("DST='/Users/o'\\''brien/My Apps/RustGuitar.app'"));
        assert!(!q.contains("open -n"));
        assert!(macos_apply_script(&Staged { target: PathBuf::from("/Applications/Bad\n.app"), ..staged }, 1, false).is_err());
    }
}
