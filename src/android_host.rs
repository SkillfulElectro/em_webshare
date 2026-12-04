use anyhow::{Context, Result};
use eframe::egui::{self, Event, ImeEvent, Key, Modifiers};
use jni::{
    objects::{GlobalRef, JObject, JString, JValue},
    sys::JavaVM as RawJavaVM,
    JNIEnv, JavaVM,
};
use parking_lot::Mutex;
use std::{net::Ipv4Addr, sync::OnceLock};

static SAFE_INSETS: Mutex<[i32; 4]> = parking_lot::const_mutex([0; 4]);
static REPAINT: Mutex<Option<(egui::Context, tokio::runtime::Handle)>> =
    parking_lot::const_mutex(None);
static VM: OnceLock<JavaVM> = OnceLock::new();
/// A global reference to the live Activity, handed over by Java on start.
static ACTIVITY: Mutex<Option<GlobalRef>> = parking_lot::const_mutex(None);
static KEYBOARD: Mutex<Keyboard> = parking_lot::const_mutex(Keyboard {
    field: None,
    events: Vec::new(),
});

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct KeyboardField {
    pub id: egui::Id,
    pub password: bool,
    pub multiline: bool,
}

struct Keyboard {
    field: Option<KeyboardField>,
    events: Vec<Event>,
}

pub fn set_repaint(target: Option<(egui::Context, tokio::runtime::Handle)>) {
    *REPAINT.lock() = target;
}

fn repaint() {
    let target = REPAINT.lock().clone();
    if let Some((ctx, runtime)) = target {
        // Insets and IME callbacks run on Android's main thread. Never wait
        // there for egui's context lock while the renderer may need Android.
        runtime.spawn(async move { ctx.request_repaint() });
    }
}

pub fn keyboard_field(field: Option<KeyboardField>, reopen: bool) {
    {
        let mut keyboard = KEYBOARD.lock();
        if keyboard.field != field {
            keyboard.events.clear();
            keyboard.field = field;
        } else if !reopen {
            return;
        }
    }
    let result = with_activity(|env, activity| {
        env.call_method(
            activity,
            "setKeyboardField",
            "(JZZZ)V",
            &[
                JValue::Long(field.map_or(0, |field| field.id.value() as i64)),
                JValue::Bool(field.is_some_and(|field| field.password) as u8),
                JValue::Bool(field.is_some_and(|field| field.multiline) as u8),
                JValue::Bool(reopen as u8),
            ],
        )?;
        Ok(())
    });
    if let Err(error) = result {
        eprintln!("Android keyboard: {error}");
        let mut keyboard = KEYBOARD.lock();
        keyboard.field = None;
        keyboard.events.clear();
    }
}

pub fn take_keyboard_events(id: egui::Id) -> Vec<Event> {
    let mut keyboard = KEYBOARD.lock();
    if !keyboard.field.is_some_and(|field| field.id == id) {
        return Vec::new();
    }
    // egui filters Backspace and reorders IME events while composing. Let it
    // finish the composition before delivering the following keyboard edits.
    let boundary = keyboard
        .events
        .iter()
        .position(|event| matches!(event, Event::Ime(ImeEvent::Commit(_) | ImeEvent::Disabled)));
    let events = if let Some(index) = boundary {
        keyboard.events.drain(..=index).collect()
    } else {
        std::mem::take(&mut keyboard.events)
    };
    let more = !keyboard.events.is_empty();
    drop(keyboard);
    if more {
        repaint();
    }
    events
}

#[no_mangle]
extern "system" fn Java_com_FC_EmWebShare_ShareActivity_keyboardEdit(
    mut env: JNIEnv,
    _: jni::objects::JClass,
    target: i64,
    action: i32,
    text: JString,
    before: i32,
    after: i32,
) {
    let mut keyboard = KEYBOARD.lock();
    let Some(field) = keyboard
        .field
        .filter(|field| field.id.value() as i64 == target)
    else {
        return;
    };
    let key = |key, modifiers| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    let event = match action {
        0 | 2 | 3 if !text.is_null() => {
            let Ok(text) = env.get_string(&text) else {
                return;
            };
            let text = String::from(text).replace("\r\n", "\n").replace('\r', "\n");
            let was_newline = text == "\n";
            let text = if field.multiline {
                text
            } else {
                text.replace('\n', " ")
            };
            match action {
                0 if was_newline => key(Key::Enter, Modifiers::NONE),
                0 => Event::Paste(text),
                2 => Event::Ime(ImeEvent::Preedit(text)),
                _ => Event::Ime(ImeEvent::Commit(text)),
            }
        }
        1 => Event::Ime(ImeEvent::Enabled),
        4 => Event::Ime(ImeEvent::Disabled),
        5 => {
            keyboard
                .events
                .extend((0..before.clamp(0, 128)).map(|_| key(Key::Backspace, Modifiers::NONE)));
            keyboard
                .events
                .extend((0..after.clamp(0, 128)).map(|_| key(Key::Delete, Modifiers::NONE)));
            drop(keyboard);
            repaint();
            return;
        }
        6 => key(Key::A, Modifiers::COMMAND),
        7 if !field.password => Event::Copy,
        8 if !field.password => Event::Cut,
        9 => key(Key::Enter, Modifiers::NONE),
        _ => return,
    };
    keyboard.events.push(event);
    drop(keyboard);
    repaint();
}

#[no_mangle]
extern "system" fn Java_com_FC_EmWebShare_ShareActivity_safeInsetsChanged(
    _: JNIEnv,
    _: jni::objects::JClass,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
) {
    let next = [left, top, right, bottom].map(|n| n.max(0));
    let mut insets = SAFE_INSETS.lock();
    if *insets != next {
        *insets = next;
        drop(insets);
        repaint();
    }
}

pub fn safe_insets() -> [i32; 4] {
    *SAFE_INSETS.lock()
}

#[no_mangle]
extern "system" fn Java_com_FC_EmWebShare_ShareActivity_setActivity(
    mut env: JNIEnv,
    _: jni::objects::JClass,
    activity: JObject,
) {
    // Called on the main thread, where app classes and global references are
    // both available. A null Activity means the app is going away.
    let updated = if activity.is_null() {
        None
    } else {
        match env.new_global_ref(&activity) {
            Ok(global) => Some(global),
            Err(_) => None,
        }
    };
    *ACTIVITY.lock() = updated;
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
pub fn with_activity<T>(f: impl FnOnce(&mut JNIEnv<'_>, &JObject<'_>) -> Result<T>) -> Result<T> {
    let mut env = vm()?
        .attach_current_thread()
        .context("Could not attach to Android's Java runtime")?;
    // The Java side hands over its live Activity, because `ndk_context`
    // provides the Application and worker threads cannot load app classes.
    // The global reference is cloned out so the lock is not held during the call.
    let global = ACTIVITY
        .lock()
        .as_ref()
        .cloned()
        .context("The Android screen is not active")?;
    // SAFETY: a global reference stays valid for the process lifetime.
    let activity = unsafe { JObject::from_raw(global.as_raw().cast()) };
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

pub fn paste_text() -> Result<Option<String>> {
    with_activity(|env, activity| {
        let text = env
            .call_method(activity, "pasteShareText", "()Ljava/lang/String;", &[])?
            .l()?;
        if text.is_null() {
            return Ok(None);
        }
        Ok(Some(env.get_string(&JString::from(text))?.into()))
    })
}

/// The device model, used to name the host in the nearby-rooms list.
pub fn device_name() -> String {
    with_activity(|env, activity| {
        let value = env
            .call_method(activity, "deviceName", "()Ljava/lang/String;", &[])?
            .l()?;
        // A missing model name is not an error: the list just says Android.
        Ok(env
            .get_string(&JString::from(value))
            .map(String::from)
            .unwrap_or_else(|_| "Android".into()))
    })
    .unwrap_or_else(|_| "Android".into())
}

pub fn session_change(host: bool, delta: i32) -> Result<()> {
    // Sessions outliving the screen (at app exit) need no foreground bookkeeping.
    if ACTIVITY.lock().is_none() {
        return Ok(());
    }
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
