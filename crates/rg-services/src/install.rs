//! Installing a downloaded update: checking that the file really is a Windows program,
//! deciding where it goes, and swapping it in once the app has exited.
//!
//! A running `.exe` can't be overwritten on Windows, so the new one is staged next to it and a
//! tiny `cmd` script, started as the app exits, waits for the process to end, moves the staged
//! file into place and (when asked) starts the new version.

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
    /// The downloaded, verified file.
    pub staging: PathBuf,
    /// Where it will be moved.
    pub target: PathBuf,
    /// The running exe, deleted afterwards when it differs from `target`.
    pub old: Option<PathBuf>,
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

#[cfg(not(windows))]
pub fn spawn_apply(_staged: &Staged, _script_name: &str, _relaunch: bool) -> Result<(), String> {
    Err("updating in place is only supported on Windows".into())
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
}
