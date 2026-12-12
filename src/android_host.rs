use crate::widgets::KeyboardField;
use anyhow::{Context, Result};
use eframe::egui::{self, Event, ImeEvent, Key, Modifiers};
use jni::{
    objects::{GlobalRef, JIntArray, JObject, JString, JValue},
    sys::JavaVM as RawJavaVM,
    JNIEnv, JavaVM,
};
use parking_lot::Mutex;
use std::{
    net::Ipv4Addr,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
        OnceLock,
    },
};

static SAFE_INSETS: Mutex<[i32; 4]> = parking_lot::const_mutex([0; 4]);
static REPAINT: Mutex<Option<(egui::Context, tokio::runtime::Handle)>> =
    parking_lot::const_mutex(None);
static NOTICES: Mutex<Option<Sender<String>>> = parking_lot::const_mutex(None);
static VM: OnceLock<JavaVM> = OnceLock::new();
/// A global reference to the live Activity, handed over by Java on start.
static ACTIVITY: Mutex<Option<GlobalRef>> = parking_lot::const_mutex(None);
static STORAGE_PICKER: Mutex<Option<Sender<std::path::PathBuf>>> = parking_lot::const_mutex(None);

pub(crate) fn pick_storage(sender: Sender<std::path::PathBuf>) -> Result<()> {
    let mut pending = STORAGE_PICKER.lock();
    anyhow::ensure!(pending.is_none(), "A storage picker is already open");
    *pending = Some(sender);
    drop(pending);
    let result = with_activity(|env, activity| {
        env.call_method(activity, "pickStorage", "()V", &[])?;
        Ok(())
    });
    if result.is_err() {
        STORAGE_PICKER.lock().take();
    }
    result
}

#[no_mangle]
extern "system" fn Java_com_FC_EmWebShare_ShareActivity_storageResult(
    mut env: JNIEnv,
    _: jni::objects::JClass,
    path: JString,
) {
    if let Some(sender) = STORAGE_PICKER.lock().take() {
        if let Ok(path) = env.get_string(&path) {
            let path = String::from(path);
            if !path.is_empty() {
                let _ = sender.send(path.into());
            }
        }
    }
    repaint();
}
static KEYBOARD: Mutex<Keyboard> = parking_lot::const_mutex(Keyboard {
    field: None,
    activation: 0,
    events: Vec::new(),
});

struct Keyboard {
    field: Option<KeyboardField>,
    activation: i64,
    events: Vec<Event>,
}

pub fn set_repaint(target: Option<(egui::Context, tokio::runtime::Handle)>) {
    *REPAINT.lock() = target;
}

pub fn set_notice_sender(sender: Option<Sender<String>>) {
    *NOTICES.lock() = sender;
}

#[no_mangle]
extern "system" fn Java_com_FC_EmWebShare_ShareActivity_reportNotice(
    mut env: JNIEnv,
    _: jni::objects::JClass,
    text: JString,
) {
    let Ok(text) = env.get_string(&text) else {
        return;
    };
    report_notice(text.into());
}

pub(crate) fn report_notice(text: String) {
    let sent = NOTICES
        .lock()
        .as_ref()
        .is_some_and(|tx| tx.send(text).is_ok());
    if sent {
        repaint();
    }
}

pub(crate) fn repaint() {
    let target = REPAINT.lock().clone();
    if let Some((ctx, runtime)) = target {
        // Insets and IME callbacks run on Android's main thread. Never wait
        // there for egui's context lock while the renderer may need Android.
        runtime.spawn(async move { ctx.request_repaint() });
    }
}

pub fn keyboard_field(field: Option<KeyboardField>, reopen: bool) {
    let activation = {
        let mut keyboard = KEYBOARD.lock();
        if keyboard.field != field {
            keyboard.events.clear();
            keyboard.field = field;
            // A widget ID is stable when switching A → B → A. A Java
            // callback already in flight from the first A must not edit
            // the second A, even before Android processes the focus changes.
            keyboard.activation = keyboard.activation.wrapping_add(1).max(1);
        } else if !reopen {
            return;
        }
        field.map_or(0, |_| keyboard.activation)
    };
    let result = with_activity(|env, activity| {
        env.call_method(
            activity,
            "setKeyboardField",
            "(JZZZ)V",
            &[
                JValue::Long(activation),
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

pub fn active_keyboard_field() -> Option<KeyboardField> {
    KEYBOARD.lock().field
}

pub fn take_keyboard_events(id: egui::Id, ctx: &egui::Context) -> Vec<Event> {
    let mut keyboard = KEYBOARD.lock();
    if !keyboard.field.is_some_and(|field| field.id == id) {
        return Vec::new();
    }
    let events = crate::android_text::take_batch(&mut keyboard.events);
    let more = !keyboard.events.is_empty();
    drop(keyboard);
    if more {
        // This is already the renderer. Schedule the next batch here rather
        // than racing an asynchronous repaint request against frame completion.
        ctx.request_repaint();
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
    let Some(field) = keyboard.field.filter(|_| keyboard.activation == target) else {
        eprintln!(
            "keyboard edit dropped: field={} activation={} target={target} action={action}",
            keyboard.field.is_some(),
            keyboard.activation
        );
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
        0 | 2 | 3 | 10 if !text.is_null() => {
            let Ok(text) = env.get_string(&text) else {
                return;
            };
            let text = String::from(text);
            let enter = action == 0 && matches!(text.as_str(), "\n" | "\r" | "\r\n");
            let text = crate::android_text::normalize(&text, field.multiline);
            match action {
                0 if enter => key(Key::Enter, Modifiers::NONE),
                2 => Event::Ime(ImeEvent::Preedit(text)),
                3 => {
                    crate::android_text::commit(&mut keyboard.events, text);
                    drop(keyboard);
                    repaint();
                    return;
                }
                _ if !text.is_empty() => Event::Paste(text),
                _ => return,
            }
        }
        1 => Event::Ime(ImeEvent::Enabled),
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
        11 => key(Key::ArrowLeft, Modifiers::NONE),
        12 => key(Key::ArrowRight, Modifiers::NONE),
        13 => key(Key::ArrowUp, Modifiers::NONE),
        14 => key(Key::ArrowDown, Modifiers::NONE),
        15 => key(Key::Home, Modifiers::NONE),
        16 => key(Key::End, Modifiers::NONE),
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

static ANIMATIONS_ENABLED: AtomicBool = AtomicBool::new(true);

#[no_mangle]
extern "system" fn Java_com_FC_EmWebShare_ShareActivity_animationsChanged(
    _: JNIEnv,
    _: jni::objects::JClass,
    enabled: jni::sys::jboolean,
) {
    let enabled = enabled != 0;
    if ANIMATIONS_ENABLED.swap(enabled, Ordering::Relaxed) != enabled {
        repaint();
    }
}

static NIGHT_MODE: AtomicBool = AtomicBool::new(true);

#[no_mangle]
extern "system" fn Java_com_FC_EmWebShare_ShareActivity_nightModeChanged(
    _: JNIEnv,
    _: jni::objects::JClass,
    night: jni::sys::jboolean,
) {
    let night = night != 0;
    if NIGHT_MODE.swap(night, Ordering::Relaxed) != night {
        repaint();
    }
}

/// Whether Android is in its dark theme. Dark until the Activity reports otherwise.
pub fn night_mode() -> bool {
    NIGHT_MODE.load(Ordering::Relaxed)
}

pub fn animations_enabled() -> bool {
    ANIMATIONS_ENABLED.load(Ordering::Relaxed)
}

/// Set when Android hides the keyboard without the app asking, such as the
/// Back button or the keyboard's own close button.
static IME_CLOSED: AtomicBool = AtomicBool::new(false);

#[no_mangle]
extern "system" fn Java_com_FC_EmWebShare_ShareActivity_imeHiddenBySystem(
    _: JNIEnv,
    _: jni::objects::JClass,
) {
    IME_CLOSED.store(true, Ordering::Release);
    repaint();
}

/// Whether the system closed the keyboard, without consuming the notice.
pub fn ime_closed() -> bool {
    IME_CLOSED.load(Ordering::Acquire)
}

/// Takes the pending "keyboard was closed by the system" notice.
pub fn take_ime_closed() -> bool {
    IME_CLOSED.swap(false, Ordering::Acquire)
}

#[no_mangle]
extern "system" fn Java_com_FC_EmWebShare_ShareActivity_setActivity(
    env: JNIEnv,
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

pub(crate) struct EmojiBitmap {
    pub width: usize,
    pub left: i32,
    pub top: i32,
    pub pixels: Vec<i32>,
}

pub(crate) fn rasterize_emoji(text: &str, size: f32) -> Option<EmojiBitmap> {
    with_activity(|env, activity| {
        let text = env.new_string(text)?;
        let result = env.call_method(
            activity,
            "rasterizeEmoji",
            "(Ljava/lang/String;F)[I",
            &[JValue::Object(&text), JValue::Float(size)],
        )?;
        let pixels = JIntArray::from(result.l()?);
        if pixels.is_null() {
            return Ok(None);
        }
        let count = env.get_array_length(&pixels)? as usize;
        if count <= 3 {
            return Ok(None);
        }
        let mut header = [0; 3];
        env.get_int_array_region(&pixels, 0, &mut header)?;
        let [width, left, top] = header;
        if width <= 0 || (count - header.len()) % width as usize != 0 {
            return Ok(None);
        }
        let mut pixels_out = vec![0; count - header.len()];
        env.get_int_array_region(&pixels, header.len() as i32, &mut pixels_out)?;
        if pixels_out.iter().all(|pixel| *pixel as u32 >> 24 == 0) {
            return Ok(None);
        }
        Ok(Some(EmojiBitmap {
            width: width as usize,
            left,
            top,
            pixels: pixels_out,
        }))
    })
    .ok()
    .flatten()
}

pub fn copy_text(text: &str) -> Result<()> {
    with_activity(|env, activity| {
        let text = env.new_string(text)?;
        let copied = env
            .call_method(
                activity,
                "copyShareText",
                "(Ljava/lang/String;)Z",
                &[JValue::Object(&text)],
            )?
            .z()?;
        anyhow::ensure!(copied, "Android's clipboard service is unavailable");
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
