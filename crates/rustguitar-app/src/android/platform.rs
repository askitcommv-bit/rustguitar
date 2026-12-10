//! Android platform helpers: Back button queue, moveTaskToBack, browser links, mic permission.

use super::jvm;
use jni::JNIEnv;
use jni::objects::{JClass, JString, JValue};
use std::sync::atomic::{AtomicBool, Ordering};

static BACK_PRESSED: AtomicBool = AtomicBool::new(false);

pub extern "system" fn native_back<'l>(_env: JNIEnv<'l>, _class: JClass<'l>) {
    BACK_PRESSED.store(true, Ordering::Release);
    super::wake::wake();
}

pub fn take_back() -> bool {
    BACK_PRESSED.swap(false, Ordering::AcqRel)
}

pub fn to_background() {
    let Some((activity, is_ours)) = jvm::activity() else { return };
    if !is_ours {
        return;
    }
    let _ = jvm::with_env(|env, j| {
        env.call_static_method(
            jvm::class(&j.activity_class),
            "toBackground",
            "(Landroid/app/Activity;)V",
            &[JValue::Object(activity.as_obj())],
        )?;
        Ok(())
    });
}

pub fn request_mic_permission() {
    let Some((activity, is_ours)) = jvm::activity() else { return };
    if !is_ours {
        return;
    }
    let _ = jvm::with_env(|env, j| {
        env.call_static_method(
            jvm::class(&j.activity_class),
            "requestMicPermission",
            "(Landroid/app/Activity;)V",
            &[JValue::Object(activity.as_obj())],
        )?;
        Ok(())
    });
}

pub fn open_url(url: &str) -> Result<(), String> {
    let ctx = jvm::context()?;
    let err: Option<String> = jvm::with_env(|env, j| {
        let jurl = env.new_string(url)?;
        let res = env
            .call_static_method(
                jvm::class(&j.platform),
                "openUrl",
                "(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(ctx.as_obj()), JValue::Object(&jurl)],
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
