use anyhow::{Context, Result};
use jni::{
    objects::{JObject, JString, JValue},
    sys::JavaVM as RawJavaVM,
    JNIEnv, JavaVM,
};
use parking_lot::Mutex;
use std::{net::Ipv4Addr, sync::OnceLock};

static SAFE_INSETS: Mutex<[i32; 4]> = parking_lot::const_mutex([0; 4]);
static VM: OnceLock<JavaVM> = OnceLock::new();

#[no_mangle]
extern "system" fn Java_com_FC_EmWebShare_ShareActivity_safeInsetsChanged(
    _: JNIEnv,
    _: jni::objects::JClass,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
) {
    *SAFE_INSETS.lock() = [left, top, right, bottom].map(|n| n.max(0));
}

pub fn safe_insets() -> [i32; 4] {
    *SAFE_INSETS.lock()
}

fn vm() -> Result<&'static JavaVM> {
    // `OnceLock::get_or_try_init` is still unstable, so a failed initialisation
    // is retried on the next call instead of being cached.
    if let Some(vm) = VM.get() {
        return Ok(vm);
    }
    let raw = ndk_context::android_context().vm();
    // SAFETY: the Android process keeps its JavaVM alive for the whole process lifetime.
    let vm = unsafe { JavaVM::from_raw(raw.cast::<RawJavaVM>()) }
        .context("Android did not provide a Java runtime")?;
    let _ = VM.set(vm);
    Ok(VM.get().expect("the JavaVM was just stored"))
}

/// Runs `f` with an environment for the current thread and the live Activity.
/// A Java exception is reported as a readable error instead of being swallowed.
fn with_activity<T>(f: impl FnOnce(&mut JNIEnv<'_>, &JObject<'_>) -> Result<T>) -> Result<T> {
    let mut env = vm()?
        .attach_current_thread()
        .context("Could not attach to Android's Java runtime")?;
    // `ndk_context` hands out the Application, which has none of the Activity
    // methods; the Java side publishes its live Activity through a static.
    let class = env
        .find_class("com/FC/EmWebShare/ShareActivity")
        .context("ShareActivity class is missing")?;
    let activity = env
        .call_static_method(
            &class,
            "current",
            "()Lcom/FC/EmWebShare/ShareActivity;",
            &[],
        )?
        .l()
        .context("Android did not provide the live Activity")?;
    let activity = unsafe { JObject::from_raw(activity.as_raw().cast()) };
    // Address enumeration creates many local references (networks, capabilities,
    // link properties), so the frame is sized for them rather than the default 8.
    env.with_local_frame(64, |env| {
        let result = f(env, &activity);
        if env.exception_check()? {
            let message = exception_message(env);
            env.exception_clear()?;
            return Err(anyhow::anyhow!("Android rejected a request ({message})"));
        }
        result
    })
}

fn exception_message(env: &mut JNIEnv<'_>) -> String {
    // The exception is pending; Exception::Describe is not safe here, so read
    // its class name and message. Clearing the pending exception first lets
    // these calls run, then the original is reported by name and text.
    let thrown = env.exception_occurred().ok();
    let Some(exception) = thrown else {
        return "no pending exception".into();
    };
    let _ = env.exception_clear();
    let mut parts = Vec::new();
    if let Ok(class) = env.get_object_class(&exception) {
        // The class is a java.lang.Class object; getName() gives e.g. java.lang.SecurityException.
        if let Ok(name) = env.call_method(&class, "getName", "()Ljava/lang/String;", &[]) {
            if let Ok(name) = name.l() {
                if let Ok(name) = env.get_string(&JString::from(name)) {
                    parts.push(String::from(name));
                }
            }
        }
    }
    if let Ok(text) = env.call_method(&exception, "getMessage", "()Ljava/lang/String;", &[]) {
        if let Ok(text) = text.l() {
            if let Ok(text) = env.get_string(&JString::from(text)) {
                parts.push(String::from(text));
            }
        }
    }
    let _ = env.exception_clear();
    if parts.is_empty() {
        "no details".into()
    } else {
        parts.join(": ")
    }
}

pub fn copy_text(text: &str) -> Result<()> {
    with_activity(|env, activity| {
        let text = env.new_string(text)?;
        env.call_method(
            activity,
            "copyShareText",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&text)],
        )?;
        Ok(())
    })
}

pub fn session_change(host: bool, delta: i32) -> Result<()> {
    with_activity(|env, activity| {
        env.call_method(
            activity,
            "changeSessionCount",
            "(ZI)V",
            &[JValue::Bool(host as u8), JValue::Int(delta)],
        )?;
        Ok(())
    })
}

pub fn lan_addresses() -> Result<Vec<Ipv4Addr>> {
    with_activity(|env, activity| {
        let addresses = env
            .call_method(activity, "lanAddresses", "()Ljava/lang/String;", &[])?
            .l()?;
        let text: String = env.get_string(&JString::from(addresses))?.into();
        Ok(text.lines().filter_map(|s| s.parse().ok()).collect())
    })
}
