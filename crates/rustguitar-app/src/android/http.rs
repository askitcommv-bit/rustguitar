//! Native Android HTTPS streaming backend for `rg_services::http`, using
//! `java.net.HttpURLConnection` so SoundFont downloads, updater checks, and the
//! support wall use Android's TLS stack and system certificates with zero TLS crates.

use super::jvm;
use jni::JNIEnv;
use jni::objects::{JByteArray, JClass, JObject, JString, JValue};
use jni::sys::{jint, jlong, jstring};
use rg_services::http::{Request, Url};
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

struct ActiveCallbacks {
    on_head: *mut dyn FnMut(u16, u64) -> Result<(), String>,
    on_chunk: *mut dyn FnMut(&[u8]) -> Result<(), String>,
}

// SAFETY: Each token is only accessed synchronously by the exact worker thread that registered it
// while `RustGuitarHttp.stream` is executing on that thread, and removed before returning.
unsafe impl Send for ActiveCallbacks {}

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);
static ACTIVE: Mutex<Option<HashMap<u64, ActiveCallbacks>>> = Mutex::new(None);

struct TokenGuard(u64);
impl Drop for TokenGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = ACTIVE.lock()
            && let Some(map) = guard.as_mut()
        {
            map.remove(&self.0);
        }
    }
}

/// Registered via `rg_services::http::set_custom_stream`.
pub fn stream(
    _url: &Url,
    req: &Request,
    on_head: &mut dyn FnMut(u16, u64) -> Result<(), String>,
    on_chunk: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<u16, String> {
    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    {
        let mut guard = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        let map = guard.get_or_insert_with(HashMap::new);
        // SAFETY: `TokenGuard` removes the entry before `on_head`/`on_chunk` go out of scope.
        let head_ptr: *mut (dyn FnMut(u16, u64) -> Result<(), String> + 'static) = unsafe { std::mem::transmute(on_head) };
        let chunk_ptr: *mut (dyn FnMut(&[u8]) -> Result<(), String> + 'static) = unsafe { std::mem::transmute(on_chunk) };
        map.insert(token, ActiveCallbacks { on_head: head_ptr, on_chunk: chunk_ptr });
    }
    let _guard = TokenGuard(token);

    let timeout = req.timeout_ms.min(i32::MAX as u32) as i32;
    let connect_ms = timeout.min(10_000);
    let mut flat_headers: Vec<&str> = Vec::with_capacity(2 + req.headers.len() * 2);
    flat_headers.push("User-Agent");
    flat_headers.push(req.user_agent);
    for (k, v) in req.headers {
        flat_headers.push(k);
        flat_headers.push(v);
    }

    let (status, error): (i32, Option<String>) = jvm::with_env(|env, j| {
        let jurl = env.new_string(req.url)?;
        let string_cls = env.find_class("java/lang/String")?;
        let jheaders = env.new_object_array(flat_headers.len() as i32, &string_cls, JObject::null())?;
        for (i, s) in flat_headers.iter().enumerate() {
            let js = env.new_string(s)?;
            env.set_object_array_element(&jheaders, i as i32, js)?;
        }
        let res = env
            .call_static_method(
                jvm::class(&j.http),
                "stream",
                "(Ljava/lang/String;[Ljava/lang/String;IIJ)Lfun/askit/rustguitar/RustGuitarHttp$StreamResult;",
                &[
                    JValue::Object(&jurl),
                    JValue::Object(&jheaders),
                    JValue::Int(connect_ms),
                    JValue::Int(timeout),
                    JValue::Long(token as jlong),
                ],
            )?
            .l()?;
        let status = env.get_field(&res, "status", "I")?.i()?;
        let err_obj = env.get_field(&res, "error", "Ljava/lang/String;")?.l()?;
        let error = if err_obj.is_null() { None } else { Some(String::from(env.get_string(&JString::from(err_obj))?)) };
        Ok((status, error))
    })?;

    if let Some(err) = error {
        return Err(err);
    }
    Ok(status as u16)
}

/// `RustGuitarHttp.nativeHead(long token, int status, long contentLength)` -> error string or null.
pub extern "system" fn native_head<'l>(env: JNIEnv<'l>, _class: JClass<'l>, token: jlong, status: jint, content_length: jlong) -> jstring {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let ptr = {
            let guard = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
            guard.as_ref().and_then(|m| m.get(&(token as u64)).map(|c| c.on_head))
        };
        if let Some(cb) = ptr {
            // SAFETY: invoked synchronously on the registering thread while the guard is alive.
            unsafe { (*cb)(status as u16, content_length.max(0) as u64) }
        } else {
            Err("cancelled".into())
        }
    }));
    result_to_jstring(env, res)
}

/// `RustGuitarHttp.nativeChunk(long token, byte[] data, int len)` -> error string or null.
pub extern "system" fn native_chunk<'l>(env: JNIEnv<'l>, _class: JClass<'l>, token: jlong, data: JByteArray<'l>, len: jint) -> jstring {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let n = len.max(0) as usize;
        let mut buf = vec![0i8; n];
        env.get_byte_array_region(&data, 0, &mut buf).map_err(|e| e.to_string())?;
        // SAFETY: `i8` and `u8` have identical size and alignment.
        let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), n) };
        let ptr = {
            let guard = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
            guard.as_ref().and_then(|m| m.get(&(token as u64)).map(|c| c.on_chunk))
        };
        if let Some(cb) = ptr {
            // SAFETY: invoked synchronously on the registering thread while the guard is alive.
            unsafe { (*cb)(bytes) }
        } else {
            Err("cancelled".into())
        }
    }));
    result_to_jstring(env, res)
}

fn result_to_jstring(env: JNIEnv<'_>, res: Result<Result<(), String>, Box<dyn std::any::Any + Send>>) -> jstring {
    let err = match res {
        Ok(Ok(())) => return std::ptr::null_mut(),
        Ok(Err(e)) => e,
        Err(_) => "HTTP callback panicked".into(),
    };
    env.new_string(err).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}
