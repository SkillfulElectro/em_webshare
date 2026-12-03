/// Tracks a user-initiated native session, including its asynchronous startup. Dropping
/// a failed attempt, finished server task or closed peer balances the Android service count.
pub(crate) struct Session {
    #[cfg(target_os = "android")]
    host: bool,
}

impl Session {
    pub fn new(_host: bool) -> anyhow::Result<Self> {
        #[cfg(target_os = "android")]
        crate::android_host::session_change(_host, 1)?;
        Ok(Self {
            #[cfg(target_os = "android")]
            host: _host,
        })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        #[cfg(target_os = "android")]
        if let Err(error) = crate::android_host::session_change(self.host, -1) {
            eprintln!("Closing foreground session: {error}");
        }
    }
}
