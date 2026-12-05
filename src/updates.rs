use anyhow::{ensure, Context, Result};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::sync::oneshot;

pub const VERSION: &str = match option_env!("EMWS_VERSION") {
    Some(value) => value,
    None => env!("CARGO_PKG_VERSION"),
};
const REPOSITORY: Option<&str> = option_env!("EMWS_REPOSITORY");

#[derive(Deserialize)]
struct Feed {
    release: Option<Version>,
    prerelease: Option<Version>,
}

impl Feed {
    fn newest(self, previews: bool, current: &Version) -> Option<Version> {
        self.release
            .into_iter()
            .filter(|v| v.pre.is_empty())
            .chain(self.prerelease.filter(|v| previews && !v.pre.is_empty()))
            .filter(|v| v > current)
            .max()
    }
}

#[derive(Deserialize, Serialize)]
pub struct Preferences {
    pub automatic: bool,
    pub previews: bool,
}

pub struct Updates {
    pub prefs: Preferences,
    path: PathBuf,
    pending: Option<oneshot::Receiver<Result<Option<Version>>>>,
    pub status: String,
    pub available: Option<Version>,
}

impl Updates {
    pub fn new(dir: &Path) -> Self {
        let path = dir.join("update-preferences.json");
        let prefs = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Preferences {
                automatic: true,
                previews: false,
            });
        Self {
            prefs,
            path,
            pending: None,
            available: None,
            status: if REPOSITORY.is_some() {
                ""
            } else {
                "Local build • no update feed configured"
            }
            .into(),
        }
    }

    pub fn save(&self) -> Result<()> {
        let mut temp = tempfile::NamedTempFile::new_in(
            self.path.parent().context("Missing settings folder")?,
        )?;
        serde_json::to_writer(&mut temp, &self.prefs)?;
        temp.persist(&self.path)?;
        Ok(())
    }

    pub fn check(&mut self, ctx: &eframe::egui::Context, runtime: &tokio::runtime::Runtime) {
        let Some(repo) = REPOSITORY else { return };
        let previews = self.prefs.previews;
        let (tx, rx) = oneshot::channel();
        self.pending = Some(rx);
        self.available = None;
        self.status = "Checking releases…".into();
        let ctx = ctx.clone();
        runtime.spawn(async move {
            if tx.send(fetch(repo, previews).await).is_ok() {
                ctx.request_repaint();
            }
        });
    }

    pub fn checking(&self) -> bool {
        self.pending.is_some()
    }
    pub fn release_url(&self) -> Option<String> {
        Some(format!(
            "https://github.com/{}/releases/tag/v{}",
            REPOSITORY?,
            self.available.as_ref()?
        ))
    }

    pub fn poll(&mut self) {
        let Some(rx) = &mut self.pending else { return };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(oneshot::error::TryRecvError::Empty) => return,
            Err(e) => Err(e.into()),
        };
        self.pending = None;
        match result {
            Ok(Some(version)) => {
                self.status = format!("Version {version} is available");
                self.available = Some(version);
            }
            Ok(None) => self.status = "You’re up to date".into(),
            Err(e) => self.status = format!("Update check failed: {e}"),
        }
    }
}

async fn fetch(repo: &str, previews: bool) -> Result<Option<Version>> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()?;
    let url = format!("https://raw.githubusercontent.com/{repo}/HEAD/version.json");
    let mut response = client.get(url).send().await?.error_for_status()?;
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(data.len() + chunk.len() <= 16384, "Invalid release feed");
        data.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice::<Feed>(&data)?.newest(previews, &Version::parse(VERSION)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_channel_keeps_newer_stable_versions() {
        for (stable, preview, opt_in, expected) in [
            ("1.0.0", "2.0.0-rc.2", false, None),
            ("1.0.0", "2.0.0-rc.10", true, Some("2.0.0-rc.10")),
            ("2.0.0", "2.0.0-rc.10", true, Some("2.0.0")),
        ] {
            let feed = Feed {
                release: Some(stable.parse().unwrap()),
                prerelease: Some(preview.parse().unwrap()),
            };
            let actual = feed
                .newest(opt_in, &"1.0.0".parse().unwrap())
                .map(|v| v.to_string());
            assert_eq!(actual.as_deref(), expected);
        }
    }
}
