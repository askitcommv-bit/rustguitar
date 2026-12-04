//! RustGuitar's online services, independent of any GUI toolkit:
//!
//! - [`updater`]: checks GitHub Releases for a newer version; on Windows downloads the `.exe`,
//!   verifies it (PE header, size, optional `.sha256`) and swaps it in when the app exits.
//! - [`support`]: the askit.fun support wall: the one-time welcome card state and the
//!   supporters' shout-outs, fetched only when asked for and cached on disk.
//! - [`soundfonts`]: free SoundFonts: the curated, checksum-pinned list, verified downloads and
//!   picking up browser downloads from Musical Artifacts.
//! - [`ffmpeg`]: FFmpeg on demand (downloaded on Windows, the system's elsewhere).
//! - [`system`]: which package manager the system uses, for "install it with" hints.
//!
//! Network work runs on background threads and reports back through a [`Waker`] (the app
//! passes "repaint the window"). HTTPS goes through the operating system ([`http`]: WinHTTP on
//! Windows, the `curl` program elsewhere), so there is no HTTP or TLS crate in the build.

pub mod ffmpeg;
pub mod http;
pub mod install;
pub mod release;
pub mod sha1;
pub mod sha256;
pub mod soundfonts;
pub mod store;
pub mod support;
pub mod system;
pub mod updater;
pub mod version;

use std::sync::Arc;

/// Called from a background thread when its result is ready (e.g. to repaint the UI).
pub type Waker = Arc<dyn Fn() + Send + Sync>;
