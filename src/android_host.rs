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
    let activity = unsafe { JObject::from_raw(ndk_context::android_context().context().cast()) };
    let mut env = vm()?
        .attach_current_thread()
        .context("Could not attach to Android's Java runtime")?;
    env.with_local_frame(8, |env| {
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
    // The exception is pending; Exception::Describe is not safe here, so read its message.
    let thrown = env.exception_occurred().ok();
    if let Some(exception) = thrown {
        if let Ok(text) = env.call_method(&exception, "getMessage", "()Ljava/lang/String;", &[]) {
            if let Ok(text) = text.l() {
                if let Ok(text) = env.get_string(&JString::from(text)) {
                    let text: String = text.into();
                    return text;
                }
            }
        }
    }
    "no details".into()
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
