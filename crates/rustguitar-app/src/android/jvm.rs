//! JVM bootstrap, class loading through the app's ClassLoader, and native method registration.

use jni::objects::{GlobalRef, JClass, JObject, JValue};
use jni::{JNIEnv, JavaVM, NativeMethod};
use std::sync::{OnceLock, RwLock};

pub const ACTIVITY_CLASS: &str = "fun.askit.rustguitar.RustGuitarActivity";
pub const FILES_CLASS: &str = "fun.askit.rustguitar.RustGuitarFiles";
pub const HTTP_CLASS: &str = "fun.askit.rustguitar.RustGuitarHttp";
pub const WINDOW_CLASS: &str = "fun.askit.rustguitar.RustGuitarWindow";
pub const PLATFORM_CLASS: &str = "fun.askit.rustguitar.RustGuitarPlatform";

pub struct Jvm {
    pub vm: JavaVM,
    pub app_context: GlobalRef,
    pub activity_class: GlobalRef,
    pub files: GlobalRef,
    pub http: GlobalRef,
    pub platform: GlobalRef,
}

static JVM: OnceLock<Result<Jvm, String>> = OnceLock::new();
static ACTIVITY: RwLock<Option<(GlobalRef, bool)>> = RwLock::new(None);

pub fn get() -> Result<&'static Jvm, String> {
    JVM.get_or_init(init).as_ref().map_err(Clone::clone)
}

pub fn jerr(env: &mut JNIEnv, e: jni::errors::Error) -> String {
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_describe();
        let _ = env.exception_clear();
    }
    e.to_string()
}

pub fn with_env<T>(f: impl FnOnce(&mut JNIEnv, &Jvm) -> Result<T, jni::errors::Error>) -> Result<T, String> {
    let j = get()?;
    let mut env = j.vm.attach_current_thread_permanently().map_err(|e| e.to_string())?;
    env.with_local_frame(32, |env| f(env, j)).map_err(|e| jerr(&mut env, e))
}

pub fn class(r: &GlobalRef) -> &JClass<'static> {
    <&JClass>::from(r.as_obj())
}

pub fn activity() -> Option<(GlobalRef, bool)> {
    ACTIVITY.read().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn context() -> Result<GlobalRef, String> {
    match activity() {
        Some((a, _)) => Ok(a),
        None => Ok(get()?.app_context.clone()),
    }
}

/// # Safety
/// `activity` must be a valid JNI reference to the running Activity.
pub unsafe fn set_activity(activity: *mut std::ffi::c_void) -> Result<bool, String> {
    let obj = unsafe { JObject::from_raw(activity.cast()) };
    let (global, is_ours) = with_env(|env, j| {
        let is_ours = env.is_instance_of(&obj, class(&j.activity_class))?;
        Ok((env.new_global_ref(&obj)?, is_ours))
    })?;
    *ACTIVITY.write().unwrap_or_else(|e| e.into_inner()) = Some((global, is_ours));
    Ok(is_ours)
}

fn init() -> Result<Jvm, String> {
    let ctx = ndk_context::android_context();
    // SAFETY: ndk-context holds the process's JavaVM and Application context for process lifetime.
    let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) }.map_err(|e| e.to_string())?;
    let mut env = vm.attach_current_thread_permanently().map_err(|e| e.to_string())?;
    load_classes(&mut env, ctx.context(), &vm)
}

fn load_classes(env: &mut JNIEnv, app_context: *mut std::ffi::c_void, vm: &JavaVM) -> Result<Jvm, String> {
    // SAFETY: ndk-context's Application object reference.
    let app = unsafe { JObject::from_raw(app_context.cast()) };
    let result = (|| {
        let loader = env.call_method(&app, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?.l()?;
        let mut load = |name: &str| -> Result<GlobalRef, jni::errors::Error> {
            let jname = env.new_string(name)?;
            let cls = env.call_method(&loader, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[JValue::Object(&jname)])?.l()?;
            env.new_global_ref(cls)
        };

        let activity_class = load(ACTIVITY_CLASS)?;
        let files = load(FILES_CLASS)?;
        let http = load(HTTP_CLASS)?;
        let window = load(WINDOW_CLASS)?;
        let platform = load(PLATFORM_CLASS)?;

        let nm = |name: &str, sig: &str, fn_ptr: *mut std::ffi::c_void| NativeMethod { name: name.into(), sig: sig.into(), fn_ptr };

        env.register_native_methods(
            class(&activity_class),
            &[
                nm("nativeBack", "()V", super::platform::native_back as *mut _),
                nm("nativeFileResult", "(JI[Ljava/lang/String;Ljava/lang/String;)V", super::files::native_file_result as *mut _),
                nm("nativeOpened", "(Ljava/lang/String;)V", super::files::native_opened as *mut _),
            ],
        )?;

        env.register_native_methods(
            class(&http),
            &[
                nm("nativeHead", "(JIJ)Ljava/lang/String;", super::http::native_head as *mut _),
                nm("nativeChunk", "(J[BI)Ljava/lang/String;", super::http::native_chunk as *mut _),
            ],
        )?;

        env.register_native_methods(class(&window), &[nm("nativeInsets", "(IIII)V", super::insets::native_insets as *mut _)])?;

        env.call_static_method(class(&activity_class), "nativesReady", "()V", &[])?;
        env.call_static_method(class(&window), "nativesReady", "()V", &[])?;

        // SAFETY: same JavaVM pointer held by ndk-context.
        let vm = unsafe { JavaVM::from_raw(vm.get_java_vm_pointer()) }?;
        Ok::<_, jni::errors::Error>(Jvm { vm, app_context: env.new_global_ref(&app)?, activity_class, files, http, platform })
    })();
    result.map_err(|e| format!("Loading Android Java helpers failed: {}", jerr(env, e)))
}
