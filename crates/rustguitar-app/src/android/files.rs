//! Android Storage Access Framework (SAF) open/save bridge and incoming VIEW/SEND files.

use super::jvm;
use jni::JNIEnv;
use jni::objects::{JClass, JObject, JObjectArray, JString, JValue};
use jni::sys::{jint, jlong};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const MODE_OPEN: i32 = 0;
const MODE_SAVE: i32 = 1;
const RESULT_PICKED: i32 = 0;
const RESULT_CANCELLED: i32 = 1;

static CACHE_DIR: OnceLock<PathBuf> = OnceLock::new();
static RESULTS: Mutex<VecDeque<DialogResult>> = Mutex::new(VecDeque::new());
static OPENED: Mutex<VecDeque<PathBuf>> = Mutex::new(VecDeque::new());

pub struct DialogResult {
    pub id: u64,
    pub kind: ResultKind,
}

pub enum ResultKind {
    Picked(Vec<PathBuf>),
    SaveTo { path: PathBuf, uri: String },
    Cancelled,
    Failed(String),
}

pub fn set_cache(dir: &Path) {
    let _ = CACHE_DIR.set(dir.to_path_buf());
}

pub fn is_cache_path(path: &Path) -> bool {
    CACHE_DIR.get().is_some_and(|c| path.starts_with(c))
}

fn cache_subdir(sub: &str) -> PathBuf {
    CACHE_DIR.get().cloned().unwrap_or_else(std::env::temp_dir).join("saf").join(sub)
}

pub fn open(id: u64, multiple: bool, mimes: &[&str]) -> Result<(), String> {
    let dir = cache_subdir(&format!("open-{id}"));
    launch_pick(id, MODE_OPEN, multiple, mimes, "", "", &dir)
}

pub fn save(id: u64, default_name: &str, mime: &str) -> Result<(), String> {
    let dir = cache_subdir(&format!("save-{id}"));
    launch_pick(id, MODE_SAVE, false, &[], default_name, mime, &dir)
}

fn launch_pick(id: u64, mode: i32, multiple: bool, mimes: &[&str], name: &str, save_mime: &str, dir: &Path) -> Result<(), String> {
    let Some((activity, is_ours)) = jvm::activity() else {
        return Err("No active Android Activity for file picker".into());
    };
    if !is_ours {
        return Err("Android file picker requires RustGuitarActivity".into());
    }
    let dir_str = dir.to_string_lossy().into_owned();
    let started = jvm::with_env(|env, j| {
        let string_cls = env.find_class("java/lang/String")?;
        let jmimes = env.new_object_array(mimes.len() as i32, &string_cls, JObject::null())?;
        for (i, m) in mimes.iter().enumerate() {
            let s = env.new_string(m)?;
            env.set_object_array_element(&jmimes, i as i32, s)?;
        }
        let jname = env.new_string(name)?;
        let jsave_mime = env.new_string(save_mime)?;
        let jdir = env.new_string(&dir_str)?;
        let ok = env
            .call_static_method(
                jvm::class(&j.activity_class),
                "pick",
                "(Landroid/app/Activity;JIZ[Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Z",
                &[
                    JValue::Object(activity.as_obj()),
                    JValue::Long(id as jlong),
                    JValue::Int(mode),
                    JValue::Bool(u8::from(multiple)),
                    JValue::Object(&jmimes),
                    JValue::Object(&jname),
                    JValue::Object(&jsave_mime),
                    JValue::Object(&jdir),
                ],
            )?
            .z()?;
        Ok(ok)
    })?;
    if !started {
        return Err("Could not start Android file picker".into());
    }
    Ok(())
}

/// Copies a locally written staging file into the SAF `content://` URI returned by `save`.
pub fn copy_to_uri(path: &Path, uri: &str) -> Result<(), String> {
    let ctx = jvm::context()?;
    let path_str = path.to_string_lossy().into_owned();
    let err: Option<String> = jvm::with_env(|env, j| {
        let jpath = env.new_string(&path_str)?;
        let juri = env.new_string(uri)?;
        let res = env
            .call_static_method(
                jvm::class(&j.files),
                "copyToUri",
                "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(ctx.as_obj()), JValue::Object(&jpath), JValue::Object(&juri)],
            )?
            .l()?;
        if res.is_null() {
            return Ok(None);
        }
        let s: String = env.get_string(&JString::from(res))?.into();
        Ok(Some(s))
    })?;
    match err {
        None => Ok(()),
        Some(msg) => Err(msg),
    }
}

pub fn poll_results() -> Vec<DialogResult> {
    RESULTS.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect()
}

pub fn take_opened() -> Vec<PathBuf> {
    OPENED.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect()
}

/// `RustGuitarActivity.nativeFileResult(long id, int code, String[] items, String error)`
pub extern "system" fn native_file_result<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    id: jlong,
    code: jint,
    items: JObjectArray<'l>,
    error: JString<'l>,
) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let kind = if code == RESULT_CANCELLED {
            ResultKind::Cancelled
        } else if code == RESULT_PICKED && !items.is_null() {
            let len = env.get_array_length(&items).unwrap_or(0).max(0) as usize;
            let mut list = Vec::with_capacity(len);
            for i in 0..len {
                if let Ok(obj) = env.get_object_array_element(&items, i as i32)
                    && !obj.is_null()
                    && let Ok(s) = env.get_string(&JString::from(obj))
                {
                    list.push(String::from(s));
                }
            }
            // Save mode delivers `[staging_path, content_uri]`; Open mode delivers `[path, ...]`.
            if list.len() == 2 && list[1].starts_with("content://") {
                ResultKind::SaveTo { path: PathBuf::from(&list[0]), uri: list[1].clone() }
            } else if list.is_empty() {
                ResultKind::Cancelled
            } else {
                ResultKind::Picked(list.into_iter().map(PathBuf::from).collect())
            }
        } else {
            let msg = if !error.is_null() {
                env.get_string(&error).map(String::from).unwrap_or_else(|_| "File dialog failed".into())
            } else {
                "File dialog failed".into()
            };
            ResultKind::Failed(msg)
        };

        RESULTS.lock().unwrap_or_else(|e| e.into_inner()).push_back(DialogResult { id: id as u64, kind });
        super::wake::wake();
    }));
}

/// `RustGuitarActivity.nativeOpened(String path)` — file opened via ACTION_VIEW / ACTION_SEND.
pub extern "system" fn native_opened<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>, path: JString<'l>) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if !path.is_null()
            && let Ok(s) = env.get_string(&path)
        {
            OPENED.lock().unwrap_or_else(|e| e.into_inner()).push_back(PathBuf::from(String::from(s)));
            super::wake::wake();
        }
    }));
}
