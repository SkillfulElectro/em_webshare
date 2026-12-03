use crate::share::Shared;
use std::{fs::File, io, sync::mpsc::Sender};

pub struct Documents {
    pub room: Shared,
    pub notices: Sender<String>,
}

#[derive(Clone)]
pub enum Selection {
    Files,
    Folder,
    Save(String),
}

impl Documents {
    pub fn import(&self, name: String, mut source: File) -> anyhow::Result<()> {
        let mut file = self.room.staging()?;
        io::copy(&mut source, file.as_file_mut())?;
        self.room.publish(&name, file)
    }
    pub fn copy_to(&self, name: &str, mut dest: File) -> anyhow::Result<()> {
        let source = self
            .room
            .file(name)
            .ok_or_else(|| anyhow::anyhow!("File was removed"))?;
        io::copy(&mut source.reopen()?, &mut dest)?;
        Ok(())
    }
    pub fn report(&self, result: anyhow::Result<()>) {
        if let Err(e) = result {
            let _ = self.notices.send(e.to_string());
        }
    }
}

#[cfg(not(target_os = "android"))]
pub fn pick(doc: std::sync::Arc<Documents>, selection: Selection) {
    std::thread::spawn(move || match selection {
        Selection::Save(name) => {
            if let Some(path) = rfd::FileDialog::new().set_file_name(&name).save_file() {
                doc.report(
                    File::create(path)
                        .map_err(Into::into)
                        .and_then(|f| doc.copy_to(&name, f)),
                );
            }
        }
        Selection::Folder => {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                for entry in walkdir::WalkDir::new(folder)
                    .into_iter()
                    .filter_entry(|entry| !doc.room.is_private_path(entry.path()))
                {
                    match entry {
                        Ok(entry) if entry.file_type().is_file() => doc.import_path(entry.path()),
                        Ok(_) => (),
                        Err(error) => doc.report(Err(error.into())),
                    }
                }
            }
        }
        Selection::Files => {
            for path in rfd::FileDialog::new().pick_files().unwrap_or_default() {
                doc.import_path(&path);
            }
        }
    });
}

#[cfg(not(target_os = "android"))]
impl Documents {
    fn import_path(&self, path: &std::path::Path) {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.report(
            File::open(path)
                .map_err(Into::into)
                .and_then(|file| self.import(name, file)),
        );
    }
}

#[cfg(target_os = "android")]
pub use android::pick;

#[cfg(target_os = "android")]
mod android {
    use super::*;
    use jni::{
        objects::{JClass, JObject, JString, JValue},
        sys::jint,
        JNIEnv, JavaVM,
    };
    use parking_lot::Mutex;
    use std::{os::fd::FromRawFd, sync::Arc};

    static PENDING: Mutex<Option<(Arc<Documents>, Selection)>> = Mutex::new(None);

    pub fn pick(doc: Arc<Documents>, selection: Selection) {
        let mut pending = PENDING.lock();
        if pending.is_some() {
            return;
        }
        let ctx = ndk_context::android_context();
        let result = (|| -> anyhow::Result<()> {
            let vm = unsafe { JavaVM::from_raw(ctx.vm().cast())? };
            let mut env = vm.attach_current_thread()?;
            let activity = unsafe { JObject::from_raw(ctx.context().cast()) };
            let (kind, name) = match &selection {
                Selection::Files => (0, ""),
                Selection::Folder => (1, ""),
                Selection::Save(name) => (2, name.as_str()),
            };
            let name = env.new_string(name)?;
            env.call_method(
                activity,
                "pickDocument",
                "(ILjava/lang/String;)V",
                &[JValue::Int(kind), JValue::Object(&name)],
            )?;
            Ok(())
        })();
        if result.is_ok() {
            *pending = Some((doc, selection));
        } else {
            doc.report(result);
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_FC_EmWebShare_ShareActivity_documentResult(
        mut env: JNIEnv,
        _: JClass,
        fd: jint,
        name: JString,
    ) {
        let file = (fd >= 0).then(|| unsafe { File::from_raw_fd(fd) });
        let Some((doc, selection)) = PENDING.lock().clone() else {
            return;
        };
        let Some(file) = file else {
            if fd == -2 {
                doc.report(Err(anyhow::anyhow!("Could not open document")));
            }
            return;
        };
        let name: String = env
            .get_string(&name)
            .map(Into::into)
            .unwrap_or_else(|_| "file".into());
        doc.report(match selection {
            Selection::Save(n) => doc.copy_to(&n, file),
            _ => doc.import(name, file),
        });
    }

    #[no_mangle]
    pub extern "system" fn Java_com_FC_EmWebShare_ShareActivity_documentsFinished(
        _: JNIEnv,
        _: JClass,
    ) {
        PENDING.lock().take();
    }
}
