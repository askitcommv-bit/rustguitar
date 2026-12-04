//! Which package manager this system uses, for "install it with: …" hints (FFmpeg, a music
//! font). Read from `/etc/os-release`: its `ID`, else the first known name in `ID_LIKE`
//! (Linux Mint → ubuntu, Manjaro → arch, Rocky → fedora, …).

use std::sync::OnceLock;

/// A family of systems that share a package manager and package names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Distro {
    /// Debian, Ubuntu, Mint, Pop!_OS, Kali, …: apt
    Debian,
    /// Fedora, RHEL, Rocky, Alma, CentOS: dnf
    Fedora,
    /// Arch, Manjaro, EndeavourOS: pacman
    Arch,
    /// openSUSE, SUSE: zypper
    Suse,
    Alpine,
    Void,
    Gentoo,
    Solus,
    FreeBsd,
    /// Homebrew
    MacOs,
}

impl Distro {
    /// This system's family, read once. `None` on Windows and on systems it doesn't know.
    pub fn detect() -> Option<Distro> {
        static DISTRO: OnceLock<Option<Distro>> = OnceLock::new();
        *DISTRO.get_or_init(|| {
            if cfg!(windows) {
                None
            } else if cfg!(target_os = "macos") {
                Some(Distro::MacOs)
            } else {
                ["/etc/os-release", "/usr/lib/os-release"]
                    .iter()
                    .find_map(|p| std::fs::read_to_string(p).ok())
                    .and_then(|t| Distro::from_os_release(&t))
            }
        })
    }

    /// The family an `os-release` file describes.
    pub fn from_os_release(os_release: &str) -> Option<Distro> {
        let field = |key: &str| -> String {
            os_release
                .lines()
                .find_map(|l| l.trim().strip_prefix(key)?.strip_prefix('='))
                .map(|v| v.trim().trim_matches(['"', '\'']).to_ascii_lowercase())
                .unwrap_or_default()
        };
        let (id, like) = (field("ID"), field("ID_LIKE"));
        std::iter::once(id.as_str()).chain(like.split_whitespace()).find_map(|id| {
            Some(match id {
                "debian" | "ubuntu" => Distro::Debian,
                "fedora" | "rhel" | "centos" => Distro::Fedora,
                "arch" => Distro::Arch,
                "opensuse" | "suse" | "opensuse-tumbleweed" | "opensuse-leap" => Distro::Suse,
                "alpine" => Distro::Alpine,
                "void" => Distro::Void,
                "gentoo" => Distro::Gentoo,
                "solus" => Distro::Solus,
                "freebsd" => Distro::FreeBsd,
                _ => return None,
            })
        })
    }

    /// The command that installs `package` (its name in this family's repositories).
    pub fn install(self, package: &str) -> String {
        let manager = match self {
            Distro::Debian => "sudo apt install",
            Distro::Fedora => "sudo dnf install",
            Distro::Arch => "sudo pacman -S",
            Distro::Suse => "sudo zypper install",
            Distro::Alpine => "sudo apk add",
            Distro::Void => "sudo xbps-install",
            Distro::Gentoo => "sudo emerge",
            Distro::Solus => "sudo eopkg install",
            Distro::FreeBsd => "sudo pkg install",
            Distro::MacOs => "brew install",
        };
        format!("{manager} {package}")
    }
}

#[cfg(test)]
mod tests {
    use super::Distro;

    #[test]
    fn reads_the_family_from_os_release() {
        let ubuntu = "NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\nVERSION_ID=\"24.04\"\n";
        assert_eq!(Distro::from_os_release(ubuntu), Some(Distro::Debian));
        assert_eq!(Distro::from_os_release("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n"), Some(Distro::Debian));
        assert_eq!(Distro::from_os_release("ID=kali\nID_LIKE=debian\n"), Some(Distro::Debian));
        assert_eq!(Distro::from_os_release("ID=fedora\nVERSION_ID=41\n"), Some(Distro::Fedora));
        assert_eq!(Distro::from_os_release("ID=\"rocky\"\nID_LIKE=\"rhel centos fedora\"\n"), Some(Distro::Fedora));
        assert_eq!(Distro::from_os_release("ID=\"manjaro\"\nID_LIKE=arch\n"), Some(Distro::Arch));
        assert_eq!(Distro::from_os_release("ID='opensuse-tumbleweed'\nID_LIKE=\"opensuse suse\"\n"), Some(Distro::Suse));
        assert_eq!(Distro::from_os_release("ID=nixos\n"), None);
        assert_eq!(Distro::from_os_release(""), None);
        // keys are matched whole: VERSION_ID is not ID
        assert_eq!(Distro::from_os_release("VERSION_ID=arch\n"), None);
    }

    #[test]
    fn install_commands() {
        assert_eq!(Distro::Debian.install("ffmpeg"), "sudo apt install ffmpeg");
        assert_eq!(Distro::Arch.install("noto-fonts"), "sudo pacman -S noto-fonts");
        assert_eq!(Distro::MacOs.install("ffmpeg"), "brew install ffmpeg");
    }
}
