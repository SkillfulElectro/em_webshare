use anyhow::{ensure, Context, Result};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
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
    release_notes: Option<String>,
    prerelease_notes: Option<String>,
}

impl Feed {
    fn newest(self, repo: &str, previews: bool, current: &Version) -> Option<Release> {
        self.release
            .filter(|v| v.pre.is_empty())
            .map(|version| (version, self.release_notes))
            .into_iter()
            .chain(
                self.prerelease
                    .filter(|v| previews && !v.pre.is_empty())
                    .map(|version| (version, self.prerelease_notes)),
            )
            .filter(|(version, _)| version > current)
            .max_by(|(a, _), (b, _)| a.cmp(b))
            .map(|(version, notes)| Release {
                url: format!("https://github.com/{repo}/releases/tag/v{version}"),
                version,
                notes: notes.filter(|text| !text.trim().is_empty()),
            })
    }
}

pub struct Release {
    pub version: Version,
    pub url: String,
    pub notes: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub struct Preferences {
    pub automatic: bool,
    pub previews: bool,
}

pub struct Updates {
    pub prefs: Preferences,
    path: PathBuf,
    pending: Option<oneshot::Receiver<Result<Option<Release>>>>,
    prompted: HashSet<Version>,
    pub status: String,
    pub error_details: Option<String>,
    pub available: Option<Release>,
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
            prompted: HashSet::new(),
            error_details: None,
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
        self.error_details = None;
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
    pub fn take_prompt(&mut self) -> bool {
        self.available
            .as_ref()
            .is_some_and(|release| self.prompted.insert(release.version.clone()))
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
            Ok(Some(release)) => {
                self.status = format!("Version {} is available", release.version);
                self.available = Some(release);
            }
            Ok(None) => self.status = "You’re up to date".into(),
            Err(e) => {
                self.status = "Couldn’t check for updates".into();
                self.error_details = Some(format!("{e:#}"));
            }
        }
    }
}

async fn fetch(repo: &str, previews: bool) -> Result<Option<Release>> {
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
    Ok(serde_json::from_slice::<Feed>(&data)?.newest(repo, previews, &Version::parse(VERSION)?))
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
                release_notes: Some("Stable notes".into()),
                prerelease_notes: Some("Preview notes".into()),
            };
            let repo = "owner/project";
            let actual = feed.newest(repo, opt_in, &"1.0.0".parse().unwrap());
            assert_eq!(
                actual.as_ref().map(|r| r.version.to_string()).as_deref(),
                expected
            );
            if let Some(release) = actual {
                assert_eq!(
                    release.url,
                    format!(
                        "https://github.com/{repo}/releases/tag/v{}",
                        release.version
                    )
                );
                let notes = if release.version.pre.is_empty() {
                    "Stable notes"
                } else {
                    "Preview notes"
                };
                assert_eq!(release.notes.as_deref(), Some(notes));
            }
        }
    }

    #[test]
    fn feeds_without_notes_still_offer_updates() {
        let feed: Feed = serde_json::from_str(r#"{"release":"1.0.3","prerelease":null}"#).unwrap();
        let release = feed
            .newest("owner/project", false, &"1.0.2".parse().unwrap())
            .unwrap();
        assert!(release.notes.is_none());
    }

    #[test]
    fn failed_check_keeps_network_details_out_of_the_status_label() {
        let dir = tempfile::tempdir().unwrap();
        let mut updates = Updates::new(dir.path());
        let (tx, rx) = oneshot::channel();
        updates.pending = Some(rx);
        assert!(tx.send(Err(anyhow::anyhow!("Network unreachable"))).is_ok());

        updates.poll();

        assert_eq!(updates.status, "Couldn’t check for updates");
        assert_eq!(
            updates.error_details.as_deref(),
            Some("Network unreachable")
        );
        assert!(!updates.checking());
    }

    #[test]
    fn each_version_prompts_once_per_session() {
        let dir = tempfile::tempdir().unwrap();
        let mut updates = Updates::new(dir.path());
        assert!(!updates.take_prompt());
        for (version, expected) in [("1.0.3", true), ("1.0.4-rc.1", true), ("1.0.3", false)] {
            updates.available = Some(Release {
                version: version.parse().unwrap(),
                url: String::new(),
                notes: None,
            });
            assert_eq!(updates.take_prompt(), expected);
        }
    }
}
