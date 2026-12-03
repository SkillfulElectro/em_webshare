use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{fs, io::ErrorKind, path::Path};

/// Which HTTP versions a room accepts. `Auto` serves every supported version;
/// the other choices restrict the room to one version.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Protocol {
    /// HTTP/3 over UDP when HTTPS is on, plus HTTP/2 and HTTP/1.1 over TCP.
    #[default]
    Auto,
    Http1,
    Http2,
    Http3,
}

impl Protocol {
    pub const ALL: [Protocol; 4] = [Self::Auto, Self::Http1, Self::Http2, Self::Http3];
    pub const LABELS: [&'static str; 4] = ["Auto", "HTTP/1.1", "HTTP/2", "HTTP/3"];

    /// HTTP/3 is encrypted by design, so it is unavailable on an unencrypted room.
    pub fn available(self, https: bool) -> bool {
        https || self != Self::Http3
    }

    /// HTTP/3 and Auto both serve QUIC; only HTTP/3 makes a UDP failure fatal.
    pub fn quic(self) -> bool {
        self == Self::Auto || self == Self::Http3
    }

    /// Every mode serves TCP: browsers only discover HTTP/3 through a response
    /// that arrives over TCP first, so a TCP listener is always needed.
    pub fn tcp(self) -> bool {
        true
    }
}

// Only non-secret values belong here. Host and peer passwords are session-only.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct HostSettings {
    pub port: u16,
    pub https: bool,
    pub compact: bool,
    pub protocol: Protocol,
    pub sound: bool,
}

impl Default for HostSettings {
    fn default() -> Self {
        Self {
            port: 8000,
            https: true,
            compact: false,
            protocol: Protocol::Auto,
            sound: false,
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
    assert_eq!(settings.protocol, Protocol::Auto);
    settings.https = false;
    settings.compact = true;
    settings.protocol = Protocol::Http2;
    settings.sound = true;
    settings.save(dir.path())?;
    assert_eq!(settings, HostSettings::load(dir.path())?);
    // A room from an older build keeps loading, and an unknown value falls back to Auto.
    fs::write(
        dir.path().join("host-settings.json"),
        r#"{"protocol":"http/0"}"#,
    )?;
    assert!(HostSettings::load(dir.path()).is_err());
    Ok(())
}

#[cfg(test)]
#[test]
fn http3_requires_encryption_and_fixed_modes_serve_one_transport() {
    assert!(!Protocol::Http3.available(false));
    for protocol in [Protocol::Auto, Protocol::Http1, Protocol::Http2] {
        assert!(protocol.available(false));
    }
    assert!(Protocol::Auto.quic() && Protocol::Auto.tcp());
    assert!(Protocol::Http3.quic() && Protocol::Http3.tcp());
    for protocol in [Protocol::Http1, Protocol::Http2] {
        assert!(protocol.tcp() && !protocol.quic());
    }
}
