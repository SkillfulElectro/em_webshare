use anyhow::Result;
use jni::{
    objects::{JObject, JString, JValue},
    JNIEnv, JavaVM,
};
use std::net::Ipv4Addr;

fn with_activity<T>(f: impl FnOnce(&mut JNIEnv<'_>, &JObject<'_>) -> Result<T>) -> Result<T> {
    let ctx = ndk_context::android_context();
    let vm = unsafe { JavaVM::from_raw(ctx.vm().cast())? };
    let mut env = vm.attach_current_thread()?;
    let activity = unsafe { JObject::from_raw(ctx.context().cast()) };
    env.with_local_frame(8, |env| {
        let result = f(env, &activity);
        if env.exception_check()? {
            env.exception_clear()?;
        }
        result
    })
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

pub fn lan_addresses() -> Result<Vec<Ipv4Addr>> {
    with_activity(|env, activity| {
        let addresses = env
            .call_method(activity, "lanAddresses", "()Ljava/lang/String;", &[])?
            .l()?;
        let text: String = env.get_string(&JString::from(addresses))?.into();
        Ok(text.lines().filter_map(|s| s.parse().ok()).collect())
    })
}
