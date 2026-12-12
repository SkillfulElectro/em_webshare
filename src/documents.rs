use crate::share::Shared;
#[cfg(not(target_os = "android"))]
pub(crate) fn spawn_dialog(job: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        // The Linux XDG portal backend uses Tokio even for synchronous rfd
        // calls. A plain worker thread has no reactor for its D-Bus transport.
        static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
        let runtime = RUNTIME.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .expect("File dialog runtime")
        });
        let _enter = runtime.enter();
        job();
    });
}

#[cfg(all(test, not(target_os = "android")))]
#[test]
fn picker_worker_has_a_live_tokio_reactor() {
    let (tx, rx) = std::sync::mpsc::channel();
    spawn_dialog(move || {
        let handle = tokio::runtime::Handle::current();
        handle.block_on(async {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            let _socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        });
        tx.send(()).unwrap();
    });
    rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
}
use std::{
    fs::File,
    io,
    sync::{mpsc::Sender, Arc},
};

pub struct Documents {
    pub room: Shared,
    pub notices: Sender<String>,
    #[cfg(not(target_os = "android"))]
    pub repaint: eframe::egui::Context,
}

#[derive(Clone)]
pub enum Selection {
    Files,
    Folder,
    Save(String, Arc<crate::share::TemporaryFile>),
}

impl Documents {
    fn import(&self, generation: u64, name: String, mut source: File) -> anyhow::Result<()> {
        let mut file = self.room.staging_for(generation)?;
        io::copy(&mut source, file.as_file_mut())?;
        self.room.publish_for(generation, &name, file)
    }
    pub fn report(&self, result: anyhow::Result<()>) {
        if let Err(e) = result {
            let _ = self.notices.send(format!("{e:#}"));
            #[cfg(not(target_os = "android"))]
            self.repaint.request_repaint();
            #[cfg(target_os = "android")]
            crate::android_host::repaint();
        }
    }
}

#[cfg(not(target_os = "android"))]
pub fn pick(doc: std::sync::Arc<Documents>, selection: Selection) {
    let generation = doc.room.generation();
    spawn_dialog(move || match selection {
        Selection::Save(name, source) => {
            if let Some(path) = rfd::FileDialog::new().set_file_name(&name).save_file() {
                doc.report((|| {
                    let mut source = source.reopen()?;
                    io::copy(&mut source, &mut File::create(path)?)?;
                    Ok(())
                })());
            }
        }
        Selection::Folder => {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                for entry in walkdir::WalkDir::new(folder)
                    .into_iter()
                    .filter_entry(|entry| !doc.room.is_private_path(entry.path()))
                {
                    match entry {
                        Ok(entry) if entry.file_type().is_file() => {
                            doc.import_path(generation, entry.path())
                        }
                        Ok(_) => (),
                        Err(error) => doc.report(Err(error.into())),
                    }
                }
            }
        }
        Selection::Files => {
            for path in rfd::FileDialog::new().pick_files().unwrap_or_default() {
                doc.import_path(generation, &path);
            }
        }
    });
}

/// Saves a public certificate where the user chooses, so it can be installed
/// as a trusted CA on a device. Desktop uses the ordinary save dialog and
/// Android the system create-document picker with the name filled in, so no
/// copy is left behind in the room or in Shared files.
pub fn save_certificate(name: String, pem: String) {
    #[cfg(not(target_os = "android"))]
    spawn_dialog(move || {
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(&name)
            .add_filter("Certificate", &["crt", "pem"])
            .save_file()
        {
            if let Err(e) = std::fs::write(path, pem) {
                eprintln!("Could not save certificate: {e}");
            }
        }
    });
    #[cfg(target_os = "android")]
    android::save_text(name, pem);
}

#[cfg(not(target_os = "android"))]
impl Documents {
    fn import_path(&self, generation: u64, path: &std::path::Path) {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.report(
            File::open(path)
                .map_err(Into::into)
                .and_then(|file| self.import(generation, name, file)),
        );
    }
}

#[cfg(target_os = "android")]
pub use android::pick;

#[cfg(target_os = "android")]
mod android {
    use super::*;
    use jni::{
        objects::{JClass, JString, JValue},
        sys::jint,
        JNIEnv,
    };
    use parking_lot::Mutex;
    use std::os::fd::FromRawFd;

    /// What the open picker should do once a document comes back.
    #[derive(Clone)]
    enum Pending {
        /// Import into the selected session or export the selected file.
        Copy(Arc<Documents>, Selection, u64),
        /// Write literal text, such as an exported certificate, into it.
        Text(String),
    }

    static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

    /// Opens the system save dialog for literal text and writes it once the
    /// user has chosen a destination.
    pub fn save_text(name: String, text: String) {
        start_picker(name, Pending::Text(text), "save dialog");
    }

    pub fn pick(doc: Arc<Documents>, selection: Selection) {
        let name = match &selection {
            Selection::Files => String::new(),
            Selection::Folder => String::new(),
            Selection::Save(name, _) => name.clone(),
        };
        let generation = doc.room.generation();
        start_picker(
            name,
            Pending::Copy(doc, selection, generation),
            "file picker",
        );
    }

    /// Shows the system picker and records what to do with the result. A
    /// second request while one is open is ignored.
    fn start_picker(name: String, pending_action: Pending, what: &str) {
        {
            // The lock is taken only to test and set the slot. The Java call
            // below can come back into `documentResult`, and a non-reentrant
            // mutex held across it would deadlock that thread.
            let mut pending = PENDING.lock();
            if pending.is_some() {
                return;
            }
            *pending = Some(pending_action.clone());
        }
        let kind = match &pending_action {
            Pending::Copy(_, selection, _) => match selection {
                Selection::Files => 0,
                Selection::Folder => 1,
                Selection::Save(..) => 2,
            },
            Pending::Text(_) => 2,
        };
        // `ndk_context` provides the Application, which has no picker, so the
        // live Activity published by the Java side is used instead.
        let result = crate::android_host::with_activity(|env, activity| {
            let name = env.new_string(name.as_str())?;
            env.call_method(
                activity,
                "pickDocument",
                "(ILjava/lang/String;)V",
                &[JValue::Int(kind), JValue::Object(&name)],
            )?;
            Ok(())
        });
        if let Err(error) = result {
            // The picker never opened, so the slot is released again.
            PENDING.lock().take();
            eprintln!("Could not open the Android {what}: {error}");
            if let Pending::Copy(doc, ..) = &pending_action {
                doc.report(Err(error));
            }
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
        let Some(pending) = PENDING.lock().clone() else {
            return;
        };
        let Some(mut file) = file else {
            if fd == -2 {
                if let Pending::Copy(doc, ..) = &pending {
                    doc.report(Err(anyhow::anyhow!("Could not open document")));
                }
            }
            return;
        };
        let chosen: String = env
            .get_string(&name)
            .map(Into::into)
            .unwrap_or_else(|_| "file".into());
        match pending {
            Pending::Text(text) => {
                if let Err(error) = std::io::Write::write_all(&mut file, text.as_bytes()) {
                    eprintln!("Could not write the saved document: {error}");
                }
            }
            Pending::Copy(doc, selection, generation) => doc.report(match selection {
                Selection::Save(_, source) => (|| {
                    io::copy(&mut source.reopen()?, &mut file)?;
                    Ok(())
                })(),
                _ => doc.import(generation, chosen, file),
            }),
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_FC_EmWebShare_ShareActivity_documentsFinished(
        _: JNIEnv,
        _: JClass,
    ) {
        PENDING.lock().take();
    }
}
