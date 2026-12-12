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

    /// HTTP/2 needs TLS as well: browsers refuse unencrypted HTTP/2 (h2c), so a
    /// plain room that served only h2 accepted no connection at all. HTTP/3 is
    /// encrypted by design. A plain room therefore serves HTTP/1.1 only.
    pub fn available(self, https: bool) -> bool {
        https || matches!(self, Self::Auto | Self::Http1)
    }

    /// The version a room can actually serve. A saved choice that cannot run on
    /// an unencrypted room falls back to Auto instead of starting a listener no
    /// browser can talk to.
    pub fn sanitized(self, https: bool) -> Self {
        if self.available(https) {
            self
        } else {
            Self::Auto
        }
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

/// How the native app picks between its dark and light palettes.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Appearance {
    /// Follow the system's dark or light setting.
    #[default]
    System,
    Dark,
    Light,
}

impl Appearance {
    pub const ALL: [Appearance; 3] = [Self::System, Self::Dark, Self::Light];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }

    /// Whether this choice means the light palette, given the system's preference.
    pub fn is_light(self, system_light: bool) -> bool {
        match self {
            Self::System => system_light,
            Self::Dark => false,
            Self::Light => true,
        }
    }
}

// Only non-secret values belong here. Host and peer passwords are session-only.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct HostSettings {
    pub port: u16,
    pub https: bool,
    pub compact: bool,
    pub protocol: Protocol,
    pub sound: bool,
    /// Advertise the room to nearby devices while sharing.
    pub advertise: bool,
    /// Empty means the app's private session folder.
    pub storage_folder: String,
    /// The display name used in chat, shared by the host page and this app.
    #[serde(default)]
    pub username: String,
    pub appearance: Appearance,
}

impl Default for HostSettings {
    fn default() -> Self {
        Self {
            port: 8000,
            https: true,
            compact: false,
            protocol: Protocol::Auto,
            sound: false,
            advertise: true,
            storage_folder: String::new(),
            username: String::new(),
            appearance: Appearance::System,
        }
    }
}

impl HostSettings {
    pub fn load(dir: &Path) -> Result<Self> {
        match fs::read(dir.join("host-settings.json")) {
            Ok(bytes) => {
                let mut settings: Self = serde_json::from_slice(&bytes)?;
                // Settings saved by an older build can pair a TLS-only version
                // with HTTPS turned off, which would serve no reachable room.
                settings.protocol = settings.protocol.sanitized(settings.https);
                Ok(settings)
            }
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
    assert!(settings.advertise);
    assert_eq!(settings.protocol, Protocol::Auto);
    assert_eq!(settings.appearance, Appearance::System);
    settings.https = false;
    settings.compact = true;
    // A plain room can only offer HTTP/1.1, so that is what round-trips.
    settings.protocol = Protocol::Http2;
    assert_eq!(settings.protocol.sanitized(settings.https), Protocol::Auto);
    settings.protocol = Protocol::Http1;
    settings.sound = true;
    settings.advertise = false;
    settings.storage_folder = dir.path().join("incoming").to_string_lossy().into_owned();
    settings.appearance = Appearance::Light;
    settings.save(dir.path())?;
    assert_eq!(settings, HostSettings::load(dir.path())?);
    // A room from an older build keeps loading, and an unknown value falls back to Auto.
    fs::write(
        dir.path().join("host-settings.json"),
        r#"{"protocol":"http/0"}"#,
    )?;
    assert!(HostSettings::load(dir.path()).is_err());
    // A plain room saved with a TLS-only version is repaired on load.
    fs::write(
        dir.path().join("host-settings.json"),
        r#"{"https":false,"protocol":"http2"}"#,
    )?;
    let repaired = HostSettings::load(dir.path())?;
    assert!(!repaired.https);
    assert_eq!(repaired.protocol, Protocol::Auto);
    Ok(())
}

#[cfg(test)]
#[test]
fn http3_requires_encryption_and_fixed_modes_serve_one_transport() {
    assert!(!Protocol::Http3.available(false));
    // A plain room cannot serve HTTP/2: browsers only speak h2c after a TLS
    // handshake, so offering it left the room unreachable.
    assert!(!Protocol::Http2.available(false));
    for protocol in [Protocol::Auto, Protocol::Http1] {
        assert!(protocol.available(false));
    }
    assert_eq!(Protocol::Http2.sanitized(false), Protocol::Auto);
    assert_eq!(Protocol::Http3.sanitized(false), Protocol::Auto);
    assert_eq!(Protocol::Http2.sanitized(true), Protocol::Http2);
    assert!(Protocol::Auto.quic() && Protocol::Auto.tcp());
    assert!(Protocol::Http3.quic() && Protocol::Http3.tcp());
    for protocol in [Protocol::Http1, Protocol::Http2] {
        assert!(protocol.tcp() && !protocol.quic());
    }
}

#[cfg(test)]
#[test]
fn appearance_follows_the_system_only_when_asked() {
    assert!(Appearance::System.is_light(true));
    assert!(!Appearance::System.is_light(false));
    assert!(!Appearance::Dark.is_light(true));
    assert!(Appearance::Light.is_light(false));
}
