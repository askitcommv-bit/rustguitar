//! Windows microphone privacy switches.
//!
//! When microphone access is off, Windows either fails the stream with
//! E_ACCESSDENIED or (depending on version) hands desktop apps pure digital
//! silence. Neither tells the user what to do, so we read the consent store
//! the Settings app writes and say so plainly.

/// Whether Windows privacy settings block microphone access for desktop
/// apps: the device-wide policy, the user's global "Microphone access"
/// switch, or "Let desktop apps access your microphone". Always `false` on
/// other platforms. Takes well under a millisecond (three registry reads).
pub fn microphone_access_blocked() -> bool {
    imp::blocked()
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};

    const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";

    pub fn blocked() -> bool {
        let non_packaged = format!(r"{STORE}\NonPackaged");
        [(HKEY_LOCAL_MACHINE, STORE), (HKEY_CURRENT_USER, STORE), (HKEY_CURRENT_USER, non_packaged.as_str())]
            .into_iter()
            .any(|(root, key)| read_value(root, key).is_some_and(|v| v.eq_ignore_ascii_case("Deny")))
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn read_value(root: HKEY, key: &str) -> Option<String> {
        let key = wide(key);
        let name = wide("Value");
        let mut buf = [0u16; 64];
        let mut size = std::mem::size_of_val(&buf) as u32;
        // SAFETY: all pointers are valid for the duration of the call; `size`
        // holds the buffer's byte length and RegGetValueW never writes past
        // it (it returns ERROR_MORE_DATA instead). RRF_RT_REG_SZ guarantees a
        // NUL-terminated string on success.
        let rc = unsafe {
            RegGetValueW(root, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size)
        };
        if rc != ERROR_SUCCESS {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn blocked() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn query_does_not_crash() {
        // The answer depends on the machine; the call must simply work.
        let _ = super::microphone_access_blocked();
    }
}
