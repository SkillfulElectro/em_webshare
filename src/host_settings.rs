use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{fs, io::ErrorKind, path::Path};

// Only non-secret values belong here. Host and peer passwords are session-only.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct HostSettings {
    pub port: u16,
    pub https: bool,
    pub compact: bool,
}

impl Default for HostSettings {
    fn default() -> Self {
        Self {
            port: 8000,
            https: true,
            compact: false,
        }
    }
}

impl HostSettings {
    pub fn load(dir: &Path) -> Result<Self> {
        match fs::read(dir.join("host-settings.json")) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut tmp, self)?;
        tmp.persist(dir.join("host-settings.json"))?;
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn restores_host_controls_and_defaults_missing_fields() -> Result<()> {
    let dir = tempfile::tempdir()?;
    assert!(HostSettings::load(dir.path())?.https);
    fs::write(dir.path().join("host-settings.json"), r#"{"port":0}"#)?;
    let mut settings = HostSettings::load(dir.path())?;
    assert_eq!(settings.port, 0);
    assert!(settings.https);
    settings.https = false;
    settings.compact = true;
    settings.save(dir.path())?;
    assert_eq!(settings, HostSettings::load(dir.path())?);
    Ok(())
}
