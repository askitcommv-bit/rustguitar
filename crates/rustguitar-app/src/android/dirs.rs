//! App-specific storage folders on Android (`Android/data/fun.askit.rustguitar/files`
//! when external storage is writable, else internal files dir), plus cache and `TMPDIR`.

use super::AndroidApp;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

pub struct Dirs {
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
}

pub fn data_dir() -> Option<&'static Path> {
    DATA_DIR.get().map(PathBuf::as_path)
}

pub fn set_up(app: &AndroidApp) -> Dirs {
    let internal = app.internal_data_path();
    let external = app.external_data_path().filter(|d| writable(d));
    let data_dir = external.or_else(|| internal.clone()).unwrap_or_else(|| PathBuf::from("/data/local/tmp/rustguitar"));
    let cache_dir = java_cache_dir()
        .or_else(|| internal.as_ref().and_then(|i| i.parent()).map(|p| p.join("cache")))
        .unwrap_or_else(|| data_dir.join("cache"));
    let tmp = cache_dir.join("tmp");
    let _ = std::fs::create_dir_all(&data_dir);
    let _ = std::fs::create_dir_all(&tmp);

    // SAFETY: called once at startup on the main thread before spawning worker threads.
    unsafe {
        std::env::set_var("XDG_DATA_HOME", &data_dir);
        std::env::set_var("TMPDIR", &tmp);
        std::env::set_var("HOME", internal.as_deref().unwrap_or(&data_dir));
    }
    let _ = DATA_DIR.set(data_dir.clone());
    Dirs { data_dir, cache_dir }
}

fn writable(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".rg-write-probe");
    let ok = std::fs::write(&probe, b"ok").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

fn java_cache_dir() -> Option<PathBuf> {
    super::jvm::with_env(|env, j| {
        let s = env
            .call_static_method(
                super::jvm::class(&j.platform),
                "cacheDir",
                "(Landroid/content/Context;)Ljava/lang/String;",
                &[jni::objects::JValue::Object(j.app_context.as_obj())],
            )?
            .l()?;
        if s.is_null() {
            return Ok(None);
        }
        let s: String = env.get_string(&jni::objects::JString::from(s))?.into();
        Ok(Some(PathBuf::from(s)))
    })
    .ok()
    .flatten()
}
