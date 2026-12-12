use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    io::Write,
    sync::{Arc, OnceLock, Weak},
};
use tempfile::{NamedTempFile, TempDir};
use tokio::sync::{broadcast, watch};

pub type Shared = Arc<Room>;

/// Keep a private directory alive until the last transfer or save releases its
/// file. The file is dropped first, before TempDir removes the directory.
pub struct TemporaryFile {
    file: NamedTempFile,
    _dir: Arc<TempDir>,
}

impl std::ops::Deref for TemporaryFile {
    type Target = NamedTempFile;

    fn deref(&self) -> &Self::Target {
        &self.file
    }
}

impl std::ops::DerefMut for TemporaryFile {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.file
    }
}

#[derive(Debug)]
pub(crate) struct SessionChanged;

impl std::fmt::Display for SessionChanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The sharing session changed before the operation finished")
    }
}

impl std::error::Error for SessionChanged {}

/// File I/O is batched independently of TLS records and HTTP frame sizes.
pub(crate) const TRANSFER_BUFFER: usize = 256 * 1024;

pub(crate) fn transfer_buffer(size: Option<u64>) -> usize {
    size.unwrap_or(TRANSFER_BUFFER as u64)
        .clamp(1, TRANSFER_BUFFER as u64) as usize
}

pub struct Incoming {
    room: Shared,
    generation: u64,
    name: String,
    loaded: u64,
    last_update: std::time::Instant,
    progress_id: Option<uuid::Uuid>,
    total: u64,
}

impl Incoming {
    pub fn new(room: Shared, generation: u64, name: String, total: u64) -> Self {
        Self {
            room,
            generation,
            name,
            total,
            loaded: 0,
            last_update: std::time::Instant::now(),
            progress_id: None,
        }
    }

    pub fn advance(&mut self, bytes: usize) {
        self.loaded += bytes as u64;
        if self.last_update.elapsed() >= std::time::Duration::from_millis(250) {
            self.notify(false);
            self.last_update = std::time::Instant::now();
        }
    }

    fn notify(&mut self, done: bool) {
        if (done && self.progress_id.is_none()) || self.room.events.receiver_count() == 0 {
            return;
        }
        let files = self.room.files.read();
        if files.generation != self.generation {
            return;
        }
        let id = self.progress_id.get_or_insert_with(uuid::Uuid::new_v4);
        let payload = serde_json::json!({"id": id.to_string(), "filename": self.name, "loaded": self.loaded, "total": self.total, "done": done});
        let _ = self
            .room
            .events
            .send(("upload_progress", payload.to_string().into()));
    }
}

impl Drop for Incoming {
    fn drop(&mut self) {
        self.notify(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn progress_only_finishes_announced_transfers_and_distinguishes_namesakes() {
        let parent = tempfile::tempdir().unwrap();
        let room = Room::new(parent.path()).unwrap();
        let mut rx = room.events.subscribe();
        let upload = || Incoming::new(room.clone(), room.generation(), "photo.jpg".into(), 10);
        drop(upload());
        assert!(matches!(
            rx.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));

        let (mut a, mut b) = (upload(), upload());
        a.notify(false);
        b.notify(false);
        drop(b);
        drop(a);
        let mut event =
            || serde_json::from_str::<serde_json::Value>(&rx.try_recv().unwrap().1).unwrap();
        let (a, b) = (event(), event());
        assert_ne!(a["id"], b["id"]);
        let end = event();
        assert_eq!(end["done"], true);
        assert_eq!(end["id"], b["id"]);
        assert_eq!(event()["id"], a["id"]);
    }

    #[test]
    fn reset_discards_old_progress_and_keeps_selected_file_readable() -> anyhow::Result<()> {
        let parent = tempfile::tempdir()?;
        let room = Room::new(parent.path())?;
        let mut file = room.staging()?;
        file.write_all(b"original")?;
        room.publish("photo.jpg", file)?;
        let selected = room.file("photo.jpg").unwrap();
        let mut rx = room.events.subscribe();
        let mut upload = Incoming::new(room.clone(), room.generation(), "photo.jpg".into(), 10);
        upload.notify(false);
        assert_eq!(rx.try_recv()?.0, "upload_progress");

        room.reset()?;
        upload.notify(false);
        drop(upload);
        assert_eq!(rx.try_recv()?.0, "session_reset");
        assert_eq!(rx.try_recv()?.0, "file_added");
        assert!(matches!(
            rx.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));
        room.publish("photo.jpg", room.staging()?)?;
        assert_eq!(std::fs::read(selected.path())?, b"original");
        Ok(())
    }

    #[test]
    fn collision_does_not_overwrite_or_escape_the_room() {
        let parent = tempfile::tempdir().unwrap();
        let room = Room::new(parent.path()).unwrap();
        for bytes in [b"one", b"two"] {
            let mut file = room.staging().unwrap();
            file.write_all(bytes).unwrap();
            room.publish("../report.txt", file).unwrap();
        }
        let original = room.file("report.txt").unwrap();
        let other = room.file("report (2).txt").unwrap();
        assert_eq!(std::fs::read(original.path()).unwrap(), b"one");
        assert_eq!(std::fs::read(other.path()).unwrap(), b"two");
        assert!(room.file("../report.txt").is_none());
    }

    #[test]
    fn snapshot_is_reused_until_the_catalog_changes() {
        let parent = tempfile::tempdir().unwrap();
        let room = Room::new(parent.path()).unwrap();
        let empty = room.snapshot();
        room.publish("photo.jpg", room.staging().unwrap()).unwrap();
        let published = room.snapshot();
        assert!(empty.is_empty());
        assert_eq!(published.len(), 1);
        assert!(Arc::ptr_eq(&published, &room.snapshot()));
        room.remove("photo.jpg");
        assert!(room.snapshot().is_empty());
        assert_eq!(published[0].name, "photo.jpg");
    }

    #[test]
    fn chat_cursor_survives_eviction() {
        let parent = tempfile::tempdir().unwrap();
        let room = Room::new(parent.path()).unwrap();
        for i in 0..501 {
            room.post(Draft {
                username: String::new(),
                message: i.to_string(),
            })
            .unwrap();
        }
        assert_eq!(room.history(0).1.len(), 500);
        assert_eq!(room.history(500).1[0].id, 501);
        assert!(room.history(501).1.is_empty());
        let (total, recent) = room.history_limited(0, 300);
        assert_eq!(total, 501);
        assert_eq!(recent.len(), 300);
        assert_eq!(recent[0].id, 202);
        assert!(Arc::ptr_eq(recent.last().unwrap(), &room.history(500).1[0]));
    }

    #[test]
    fn idle_dashboard_is_notified_of_catalog_and_chat_changes() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let room = Room::new(dir.path())?;
        let mut changes = room.changes();
        assert!(!changes.has_changed()?);
        room.publish("item.txt", room.staging()?)?;
        assert!(changes.has_changed()?);
        changes.borrow_and_update();
        room.post(Draft {
            username: String::new(),
            message: "Hello".into(),
        })?;
        assert!(changes.has_changed()?);
        changes.borrow_and_update();
        room.remove("item.txt");
        assert!(changes.has_changed()?);
        changes.borrow_and_update();
        room.reset()?;
        assert!(changes.has_changed()?);
        assert!(room.history(0).1.is_empty());
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub size: u64,
}

#[derive(Serialize)]
pub struct FilePage {
    pub files: Vec<Entry>,
    pub page: usize,
    pub pages: usize,
    pub total: usize,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Message {
    pub username: String,
    pub message: String,
    pub time: String,
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<i64>,
}

#[derive(Deserialize)]
pub struct Draft {
    #[serde(default)]
    pub username: String,
    pub message: String,
}

#[derive(Serialize, Deserialize)]
pub struct History {
    pub messages: Vec<Arc<Message>>,
    pub total: u64,
}

pub struct Room {
    storage: RwLock<Storage>,
    private_root: RwLock<Option<std::path::PathBuf>>,
    files: RwLock<Catalog>,
    chat: RwLock<(u64, VecDeque<Arc<Message>>)>,
    changes: watch::Sender<()>,
    pub events: broadcast::Sender<(&'static str, Arc<str>)>,
}

struct Storage {
    parent: std::path::PathBuf,
    dir: Option<Arc<TempDir>>,
    retired: Vec<Weak<TempDir>>,
}

impl Storage {
    fn create(parent: &std::path::Path) -> std::io::Result<Arc<TempDir>> {
        let dir = tempfile::Builder::new()
            .prefix("emwebshare-")
            .tempdir_in(parent)?;
        std::fs::File::create(dir.path().join("chat.txt"))?.sync_data()?;
        Ok(Arc::new(dir))
    }

    fn directory(&mut self) -> std::io::Result<Arc<TempDir>> {
        if let Some(dir) = &self.dir {
            return Ok(dir.clone());
        }
        let dir = Self::create(&self.parent)?;
        self.dir = Some(dir.clone());
        Ok(dir)
    }

    fn retire(&mut self) -> Option<Arc<TempDir>> {
        self.retired.retain(|dir| dir.strong_count() != 0);
        let previous = self.dir.take();
        if let Some(dir) = &previous {
            self.retired.push(Arc::downgrade(dir));
        }
        previous
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        // A pending save can outlive Room itself. Remove the log and release
        // the catalog now, leaving only that save's file/directory lease.
        let _ = self.reset();
    }
}

#[derive(Default)]
struct Catalog {
    generation: u64,
    entries: BTreeMap<String, (Entry, Arc<TemporaryFile>)>,
    snapshot: OnceLock<Arc<[Entry]>>,
}

impl Room {
    #[cfg(not(target_os = "android"))]
    pub(crate) fn is_private_path(&self, path: &std::path::Path) -> bool {
        let storage = self.storage.read();
        storage
            .dir
            .as_ref()
            .is_some_and(|dir| path.starts_with(dir.path()))
            || storage
                .retired
                .iter()
                .filter_map(Weak::upgrade)
                .any(|dir| path.starts_with(dir.path()))
            || self
                .private_root
                .read()
                .as_ref()
                .is_some_and(|root| path.starts_with(root))
    }

    pub fn new(parent: &std::path::Path) -> anyhow::Result<Shared> {
        std::fs::create_dir_all(parent)?;
        Ok(Arc::new(Self {
            storage: RwLock::new(Storage {
                parent: parent.to_owned(),
                dir: None,
                retired: Vec::new(),
            }),
            private_root: Default::default(),
            files: Default::default(),
            chat: Default::default(),
            changes: watch::channel(()).0,
            events: broadcast::channel(128).0,
        }))
    }

    pub(crate) fn set_private_root(&self, root: std::path::PathBuf) {
        *self.private_root.write() = Some(root);
    }

    /// Existing published files keep their original directory alive. Only new
    /// imports/uploads use the selected storage folder. Copy the complete chat
    /// log too, including messages no longer in the recent-history cache.
    pub(crate) fn set_storage(&self, parent: &std::path::Path) -> anyhow::Result<()> {
        anyhow::ensure!(parent.is_absolute(), "Choose an absolute filesystem path");
        // Posts and resets take the chat lock before the directory lock too.
        // This keeps the log copy and directory switch atomic with chat writes.
        let _chat = self.chat.write();
        let mut storage = self.storage.write();
        anyhow::ensure!(
            !storage
                .dir
                .as_ref()
                .is_some_and(|dir| parent.starts_with(dir.path()))
                && !storage
                    .retired
                    .iter()
                    .filter_map(Weak::upgrade)
                    .any(|dir| parent.starts_with(dir.path())),
            "Choose a folder outside the app's private temporary subfolders"
        );
        std::fs::create_dir_all(parent)?;
        let next = Storage::create(parent)?;
        let probe = NamedTempFile::new_in(next.path())?;
        drop(probe);
        let log = next.path().join("chat.txt");
        if let Some(dir) = &storage.dir {
            std::fs::copy(dir.path().join("chat.txt"), &log)?;
        }
        std::fs::OpenOptions::new()
            .write(true)
            .open(log)?
            .sync_data()?;
        let previous = storage.retire();
        storage.parent = parent.to_owned();
        // Merely choosing storage must not leave an empty temporary folder.
        if previous.is_some() {
            storage.dir = Some(next.clone());
        }
        drop(storage);
        if let Some(dir) = &previous {
            // The current directory now owns the complete log. Files and
            // transfers may still lease the old directory, but not its log.
            let _ = std::fs::remove_file(dir.path().join("chat.txt"));
        }
        drop(previous);
        Ok(())
    }

    /// Empties the shared files and chat. Starting a new share begins a fresh
    /// session, so the previous session's files and messages do not carry over.
    /// Retire its private directory rather than leaving an empty chat.txt behind;
    /// files held by transfers or Save as keep it alive only until they finish.
    pub fn reset(&self) -> anyhow::Result<()> {
        // Keep catalog and chat mutations ordered with the reset event.
        // Drop the old files outside the locks: unlinking can take time.
        let mut files = self.files.write();
        let mut chat = self.chat.write();
        let previous_dir = self.storage.write().retire();
        files.generation += 1;
        let previous_files = std::mem::take(&mut files.entries);
        files.snapshot.take();
        chat.0 = 0;
        chat.1.clear();
        // A new share restarts message ids, so clients are told to start over.
        let _ = self.events.send(("session_reset", "{}".into()));
        let _ = self.events.send(("file_added", "{}".into()));
        drop(chat);
        drop(files);
        if let Some(dir) = &previous_dir {
            let _ = std::fs::remove_file(dir.path().join("chat.txt"));
        }
        drop(previous_files);
        drop(previous_dir);
        self.changes.send_replace(());
        Ok(())
    }

    pub fn changes(&self) -> watch::Receiver<()> {
        self.changes.subscribe()
    }

    /// The active private staging folder, or the selected parent while idle.
    /// No private folder or chat.txt is allocated until the next file or post.
    pub(crate) fn storage_path(&self) -> std::path::PathBuf {
        let storage = self.storage.read();
        storage
            .dir
            .as_ref()
            .map_or_else(|| storage.parent.clone(), |dir| dir.path().to_owned())
    }

    pub fn staging(&self) -> std::io::Result<TemporaryFile> {
        let dir = self.storage.write().directory()?;
        Ok(TemporaryFile {
            file: NamedTempFile::new_in(dir.path())?,
            _dir: dir,
        })
    }

    pub(crate) fn staging_for(&self, generation: u64) -> anyhow::Result<TemporaryFile> {
        let files = self.files.read();
        if files.generation != generation {
            return Err(SessionChanged.into());
        }
        Ok(self.staging()?)
    }

    pub(crate) fn filename(name: &str) -> anyhow::Result<&str> {
        let name = name.rsplit(['/', '\\']).next().unwrap_or_default().trim();
        anyhow::ensure!(
            !name.is_empty() && name != "." && name != ".." && !name.chars().any(char::is_control),
            "Invalid filename"
        );
        Ok(name)
    }

    #[cfg(test)]
    pub fn publish(&self, name: &str, file: TemporaryFile) -> anyhow::Result<()> {
        self.publish_for(self.generation(), name, file)
    }

    pub(crate) fn generation(&self) -> u64 {
        self.files.read().generation
    }

    pub(crate) fn publish_for(
        &self,
        generation: u64,
        name: &str,
        file: TemporaryFile,
    ) -> anyhow::Result<()> {
        let name = Self::filename(name)?;
        let size = file.as_file().metadata()?.len();
        let mut files = self.files.write();
        if files.generation != generation {
            return Err(SessionChanged.into());
        }
        let mut unique = name.to_owned();
        let mut n = 2;
        while files.entries.contains_key(&unique) {
            let path = std::path::Path::new(name);
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            unique = format!("{stem} ({n})");
            if let Some(ext) = path.extension() {
                unique.push('.');
                unique.push_str(&ext.to_string_lossy());
            }
            n += 1;
        }
        files.snapshot.take();
        files.entries.insert(
            unique.clone(),
            (Entry { name: unique, size }, Arc::new(file)),
        );
        let _ = self.events.send(("file_added", "{}".into()));
        drop(files);
        self.changes.send_replace(());
        Ok(())
    }

    pub fn list(&self) -> Vec<Entry> {
        self.snapshot().to_vec()
    }
    pub fn file_page(&self, requested: usize) -> FilePage {
        const SIZE: usize = 32;
        let catalog = self.files.read();
        let total = catalog.entries.len();
        let pages = total.div_ceil(SIZE);
        let page = requested.min(pages.saturating_sub(1));
        let start = page * SIZE;
        let files = if let Some(snapshot) = catalog.snapshot.get() {
            snapshot[start..].iter().take(SIZE).cloned().collect()
        } else {
            catalog
                .entries
                .values()
                .skip(start)
                .take(SIZE)
                .map(|(entry, _)| entry.clone())
                .collect()
        };
        FilePage {
            files,
            page,
            pages,
            total,
        }
    }
    pub fn snapshot(&self) -> Arc<[Entry]> {
        let files = self.files.read();
        files
            .snapshot
            .get_or_init(|| files.entries.values().map(|(e, _)| e.clone()).collect())
            .clone()
    }
    pub fn file(&self, name: &str) -> Option<Arc<TemporaryFile>> {
        self.file_with_size(name).map(|(file, _)| file)
    }
    pub(crate) fn file_with_size(&self, name: &str) -> Option<(Arc<TemporaryFile>, u64)> {
        self.files
            .read()
            .entries
            .get(name)
            .map(|(entry, file)| (file.clone(), entry.size))
    }
    pub fn remove(&self, name: &str) {
        let mut files = self.files.write();
        let Some(removed) = files.entries.remove(name) else {
            return;
        };
        files.snapshot.take();
        drop(files);
        drop(removed);
        let _ = self.events.send(("file_deleted", "{}".into()));
        self.changes.send_replace(());
    }
    pub fn post(&self, draft: Draft) -> anyhow::Result<()> {
        self.post_for(self.generation(), draft).map(|_| ())
    }

    pub(crate) fn post_local(&self, draft: Draft) -> anyhow::Result<u64> {
        self.post_for(self.generation(), draft)
    }

    pub(crate) fn post_for(&self, generation: u64, draft: Draft) -> anyhow::Result<u64> {
        anyhow::ensure!(
            !draft.message.trim().is_empty() && draft.message.len() <= 65536,
            "Message must be between 1 and 65536 bytes"
        );
        let now =
            time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
        let files = self.files.read();
        if files.generation != generation {
            return Err(SessionChanged.into());
        }
        let mut history = self.chat.write();
        let msg = Message {
            id: history.0 + 1,
            time: format!("{:02}:{:02}", now.hour(), now.minute()),
            sent_at: Some(now.unix_timestamp()),
            username: draft.username.trim().to_owned(),
            message: draft.message,
        };
        // Save before acknowledging or broadcasting. A failed disk write must
        // not create a message visible only in memory or consume a message id.
        let dir = self.storage.write().directory()?;
        let mut log = std::fs::OpenOptions::new()
            .read(true)
            .append(true)
            .open(dir.path().join("chat.txt"))?;
        let previous_len = log.metadata()?.len();
        let sender = msg.username.replace('\r', "\\r").replace('\n', "\\n");
        let sender = if sender.is_empty() { "Guest" } else { &sender };
        let text = msg.message.replace('\r', "\\r").replace('\n', "\n    ");
        let entry = format!("[{}] #{id} {sender}: {text}\n", now, id = msg.id);
        if let Err(error) = log
            .write_all(entry.as_bytes())
            .and_then(|_| log.sync_data())
        {
            // Roll back partial writes so retries do not leave broken entries.
            log.set_len(previous_len)?;
            log.sync_data()?;
            return Err(error.into());
        }
        drop(log);
        drop(dir);
        history.0 = msg.id;
        if self.events.receiver_count() != 0 {
            let _ = self
                .events
                .send(("chat_message", serde_json::to_string(&msg)?.into()));
        }
        let id = msg.id;
        history.1.push_back(Arc::new(msg));
        if history.1.len() > 500 {
            history.1.pop_front();
        }
        drop(history);
        drop(files);
        self.changes.send_replace(());
        Ok(id)
    }
    pub fn history(&self, offset: u64) -> (u64, Vec<Arc<Message>>) {
        self.history_limited(offset, usize::MAX)
    }

    pub(crate) fn history_limited(&self, offset: u64, limit: usize) -> (u64, Vec<Arc<Message>>) {
        let history = self.chat.read();
        let unseen = history.0.saturating_sub(offset).min(history.1.len() as u64) as usize;
        let unseen = unseen.min(limit);
        let start = history.1.len() - unseen;
        (history.0, history.1.range(start..).cloned().collect())
    }
}

#[cfg(test)]
#[test]
fn storage_changes_preserve_existing_files_and_stage_new_uploads_in_selected_folder(
) -> anyhow::Result<()> {
    let parent = tempfile::tempdir()?;
    let room = Room::new(parent.path())?;
    let mut old = room.staging()?;
    std::io::Write::write_all(old.as_file_mut(), b"old file")?;
    let old_path = old.path().to_owned();
    room.publish("old.txt", old)?;
    let selected = tempfile::tempdir()?;
    room.set_storage(selected.path())?;
    assert!(old_path.exists());
    assert!(room.staging()?.path().starts_with(selected.path()));
    assert!(room.file("old.txt").is_some());
    let not_a_folder = selected.path().join("file.txt");
    std::fs::write(&not_a_folder, b"not a directory")?;
    assert!(room.set_storage(&not_a_folder).is_err());
    assert!(room.staging()?.path().starts_with(selected.path()));
    #[cfg(not(target_os = "android"))]
    {
        assert!(room.is_private_path(&old_path));
        assert!(!room.is_private_path(&not_a_folder));
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn chat_log_saves_full_history_moves_with_storage_and_resets() -> anyhow::Result<()> {
    let parent = tempfile::tempdir()?;
    let room = Room::new(parent.path())?;
    assert!(std::fs::read_dir(parent.path())?.next().is_none());
    let original_log = room.staging()?.path().parent().unwrap().join("chat.txt");
    assert_eq!(std::fs::read_to_string(&original_log)?, "");
    room.post(Draft {
        username: " Alice\nBob ".into(),
        message: "Hello 世界\nsecond line".into(),
    })?;
    for i in 2..=501 {
        room.post(Draft {
            username: String::new(),
            message: format!("message {i}"),
        })?;
    }
    assert_eq!(room.history(0).1.len(), 500);
    let full_log = std::fs::read_to_string(&original_log)?;
    assert!(full_log.contains("#1 Alice\\nBob: Hello 世界\n    second line\n"));
    assert!(full_log.contains("#501 Guest: message 501\n"));
    assert_eq!(full_log.matches("Guest: message").count(), 500);
    assert!(room.list().is_empty());

    let selected = tempfile::tempdir()?;
    room.set_storage(selected.path())?;
    let current_log = room.staging()?.path().parent().unwrap().join("chat.txt");
    assert!(current_log.starts_with(selected.path()));
    assert_eq!(std::fs::read_to_string(&current_log)?, full_log);
    room.post(Draft {
        username: "Host".into(),
        message: "after move".into(),
    })?;
    assert!(std::fs::read_to_string(&current_log)?.contains("#502 Host: after move\n"));
    assert!(!original_log.exists());

    // Resetting the storage choice uses the same switch back to app storage.
    let moved_log = std::fs::read_to_string(&current_log)?;
    room.set_storage(parent.path())?;
    let default_log = room.staging()?.path().parent().unwrap().join("chat.txt");
    assert!(default_log.starts_with(parent.path()));
    assert_eq!(std::fs::read_to_string(&default_log)?, moved_log);
    assert!(room.staging()?.path().starts_with(parent.path()));

    room.reset()?;
    assert!(!default_log.exists());
    assert!(std::fs::read_dir(parent.path())?.next().is_none());
    assert!(room.history(0).1.is_empty());
    room.post(Draft {
        username: String::new(),
        message: "new session".into(),
    })?;
    let fresh_log = room.staging()?.path().parent().unwrap().join("chat.txt");
    assert_ne!(fresh_log, default_log);
    assert!(std::fs::read_to_string(&fresh_log)?.contains("#1 Guest: new session\n"));
    drop(room);
    assert!(!original_log.exists());
    assert!(!current_log.exists());
    assert!(!default_log.exists());
    assert!(!fresh_log.exists());
    Ok(())
}

#[cfg(test)]
#[test]
fn chat_log_failure_rejects_messages_and_storage_switch_but_allows_cleanup() -> anyhow::Result<()> {
    let parent = tempfile::tempdir()?;
    let room = Room::new(parent.path())?;
    room.publish("existing.txt", room.staging()?)?;
    let log = room.staging()?.path().parent().unwrap().join("chat.txt");
    std::fs::remove_file(&log)?;
    std::fs::create_dir(&log)?;
    let mut events = room.events.subscribe();
    let mut changes = room.changes();
    changes.borrow_and_update();
    assert!(room
        .post(Draft {
            username: "Host".into(),
            message: "cannot save".into(),
        })
        .is_err());
    assert_eq!(room.history(0).0, 0);
    assert!(room.history(0).1.is_empty());
    assert!(!changes.has_changed()?);
    assert!(matches!(
        events.try_recv(),
        Err(broadcast::error::TryRecvError::Empty)
    ));
    let selected = tempfile::tempdir()?;
    assert!(room.set_storage(selected.path()).is_err());
    assert!(room.staging()?.path().starts_with(parent.path()));
    let generation = room.generation();
    room.reset()?;
    assert_ne!(room.generation(), generation);
    assert!(room.file("existing.txt").is_none());
    assert!(!log.exists());
    assert!(std::fs::read_dir(parent.path())?.next().is_none());
    Ok(())
}

#[cfg(test)]
#[test]
fn reset_releases_directories_after_last_reader_and_upload() -> anyhow::Result<()> {
    let parent = tempfile::tempdir()?;
    let user_file = parent.path().join("keep.txt");
    std::fs::write(&user_file, b"user data")?;
    let room = Room::new(parent.path())?;
    let generation = room.generation();
    let mut published = room.staging()?;
    published.write_all(b"selected for save")?;
    let old_dir = published.path().parent().unwrap().to_owned();
    room.publish("saved.txt", published)?;
    let selected = room.file("saved.txt").unwrap();
    let mut upload = room.staging_for(generation)?;
    room.post(Draft {
        username: String::new(),
        message: "temporary conversation".into(),
    })?;

    room.reset()?;
    assert!(room.list().is_empty());
    assert!(room.history(0).1.is_empty());
    assert!(old_dir.exists());
    assert!(!old_dir.join("chat.txt").exists());
    assert_eq!(std::fs::read(selected.path())?, b"selected for save");
    // A writer already holding a staging file can finish writing safely, but
    // neither it nor an old picker may publish into the next session.
    upload.write_all(b"finishing old upload")?;
    assert!(room.staging_for(generation).is_err());
    assert!(room.publish_for(generation, "late.txt", upload).is_err());
    assert!(old_dir.exists());
    drop(selected);
    assert!(!old_dir.exists());
    assert_eq!(std::fs::read(&user_file)?, b"user data");

    let fresh = room.staging()?;
    assert_ne!(fresh.path().parent().unwrap(), old_dir);
    assert!(fresh.path().starts_with(parent.path()));
    drop(fresh);
    room.reset()?;
    assert_eq!(std::fs::read_dir(parent.path())?.count(), 1);
    Ok(())
}

#[cfg(test)]
#[test]
fn storage_switch_releases_unused_folders_and_keeps_only_leased_files() -> anyhow::Result<()> {
    let parent = tempfile::tempdir()?;
    let other = tempfile::tempdir()?;
    let room = Room::new(parent.path())?;
    assert_eq!(room.storage_path(), parent.path());
    room.set_storage(other.path())?;
    assert_eq!(room.storage_path(), other.path());
    assert!(std::fs::read_dir(parent.path())?.next().is_none());
    assert!(std::fs::read_dir(other.path())?.next().is_none());

    let upload = room.staging()?;
    let old_dir = upload.path().parent().unwrap().to_owned();
    assert_eq!(room.storage_path(), old_dir);
    assert!(room.set_storage(&old_dir.join("nested")).is_err());
    assert_eq!(room.storage_path(), old_dir);
    room.set_storage(parent.path())?;
    assert!(old_dir.exists());
    assert!(!old_dir.join("chat.txt").exists());
    room.publish("after switch.txt", upload)?;
    assert!(room.file("after switch.txt").is_some());
    #[cfg(not(target_os = "android"))]
    assert!(room.is_private_path(&old_dir));
    room.remove("after switch.txt");
    assert!(!old_dir.exists());
    room.reset()?;
    assert_eq!(room.storage_path(), parent.path());
    assert!(std::fs::read_dir(parent.path())?.next().is_none());
    assert!(std::fs::read_dir(other.path())?.next().is_none());
    Ok(())
}

#[cfg(test)]
#[test]
fn dropping_room_preserves_a_pending_save_until_it_finishes() -> anyhow::Result<()> {
    let parent = tempfile::tempdir()?;
    let room = Room::new(parent.path())?;
    room.publish("keep.txt", room.staging()?)?;
    let selected = room.file("keep.txt").unwrap();
    let dir = selected.path().parent().unwrap().to_owned();
    drop(room);
    assert!(selected.reopen().is_ok());
    drop(selected);
    assert!(!dir.exists());
    Ok(())
}
