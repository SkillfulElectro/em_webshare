//! Lets a host announce itself on the local network so the Connect tab can
//! list nearby rooms. A beacon carries only what the host screen already shows:
//! its address, whether it uses HTTPS, and whether it offers HTTP/3. It never
//! carries the room password or any file name.
//!
//! Both halves use plain threads rather than the async runtime: the list is
//! created while building the window, before any runtime is running, so a
//! `tokio::spawn` there would panic.
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};

/// The port every EMWebShare host listens on for beacons.
const DISCOVERY_PORT: u16 = 37771;
/// A host that has been silent this long leaves the list.
const ALIVE_FOR: Duration = Duration::from_secs(12);
/// Beacons are repeated this often while a room is running.
const EVERY: Duration = Duration::from_secs(4);
const KIND: &str = "emwebshare-room-v1";

#[derive(Serialize, Deserialize)]
struct Beacon {
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    instance: Option<uuid::Uuid>,
    name: String,
    address: String,
    https: bool,
    /// Set when the room offers HTTP/3, so a peer knows QUIC is available.
    quic: bool,
}

fn instance_id() -> uuid::Uuid {
    static INSTANCE: OnceLock<uuid::Uuid> = OnceLock::new();
    *INSTANCE.get_or_init(uuid::Uuid::new_v4)
}

impl Beacon {
    fn into_remote_host(self) -> Option<Host> {
        if self.kind != KIND || self.instance == Some(instance_id()) {
            return None;
        }
        let address = crate::peer::parse_address(&self.address).ok()?;
        if self.https != (address.scheme() == "https") || (self.quic && !self.https) {
            return None;
        }
        Some(Host {
            name: self.name,
            address: address.as_str().trim_end_matches('/').into(),
            https: self.https,
            quic: self.quic,
        })
    }
}

/// One nearby host as shown on the Connect tab.
#[derive(Clone, PartialEq, Debug)]
pub struct Host {
    pub name: String,
    pub address: String,
    pub https: bool,
    pub quic: bool,
}

type Entries = HashMap<String, (Host, Instant)>;

/// The nearby hosts known to this device, shared by the listener and the UI.
#[derive(Clone, Default)]
pub struct Discovery {
    hosts: Arc<Mutex<Entries>>,
}

impl Discovery {
    /// Starts listening for beacons. A failure simply leaves the list empty and
    /// rooms are still reachable by their typed address.
    pub fn listen() -> io::Result<Self> {
        let socket = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, DISCOVERY_PORT))?;
        socket.set_broadcast(true)?;
        // A short timeout keeps the thread interruptible at shutdown.
        socket.set_read_timeout(Some(Duration::from_millis(500)))?;
        let discovery = Self::default();
        let hosts = Arc::downgrade(&discovery.hosts);
        thread::Builder::new()
            .name("emws-discovery".into())
            .spawn(move || {
                let mut buffer = [0u8; 1024];
                while hosts.strong_count() > 0 {
                    let Ok((len, _)) = socket.recv_from(&mut buffer) else {
                        continue;
                    };
                    let Ok(beacon) = serde_json::from_slice::<Beacon>(&buffer[..len]) else {
                        continue;
                    };
                    let Some(host) = beacon.into_remote_host() else {
                        continue;
                    };
                    let Some(hosts) = hosts.upgrade() else { break };
                    hosts
                        .lock()
                        .insert(host.address.clone(), (host, Instant::now()));
                }
            })?;
        Ok(discovery)
    }

    /// Recently announced hosts, in a stable order across beacon refreshes.
    pub fn hosts(&self) -> Vec<Host> {
        let mut hosts = self.hosts.lock();
        hosts.retain(|_, (_, seen)| seen.elapsed() < ALIVE_FOR);
        let mut live: Vec<Host> = hosts.values().map(|(host, _)| host.clone()).collect();
        live.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.address.cmp(&b.address)));
        live
    }
}

/// Announces a room while it runs. Sending failures are ignored: a network
/// without broadcast still leaves the room reachable by its address.
pub struct Announce {
    stop: Arc<AtomicBool>,
}

impl Announce {
    pub fn start(name: &str, address: &str, https: bool, quic: bool) -> io::Result<Self> {
        let beacon = Beacon {
            kind: KIND.into(),
            instance: Some(instance_id()),
            name: name.into(),
            address: address.into(),
            https,
            quic,
        };
        let payload = serde_json::to_vec(&beacon)?;
        let socket = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0))?;
        socket.set_broadcast(true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let running = stop.clone();
        thread::Builder::new()
            .name("emws-announce".into())
            .spawn(move || {
                // The local broadcast address reaches every host on the same
                // Wi-Fi or Ethernet segment.
                let target = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::BROADCAST, DISCOVERY_PORT));
                // One packet arrives at once, so the list fills without waiting.
                let _ = socket.send_to(&payload, target);
                // Short sleeps let a shuttered room stop announcing promptly
                // instead of holding the socket for the whole interval.
                let mut waited = Duration::ZERO;
                while !running.load(Ordering::Relaxed) {
                    thread::sleep(Duration::from_millis(250));
                    waited += Duration::from_millis(250);
                    if waited < EVERY || running.load(Ordering::Relaxed) {
                        continue;
                    }
                    waited = Duration::ZERO;
                    let _ = socket.send_to(&payload, target);
                }
            })?;
        Ok(Self { stop })
    }
}

impl Drop for Announce {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// A compact device name for the host list, such as the model or hostname.
pub fn device_name() -> String {
    #[cfg(target_os = "android")]
    return crate::android_host::device_name();
    #[cfg(not(target_os = "android"))]
    {
        let from_env = std::env::var("HOSTNAME")
            .ok()
            .or_else(|| std::env::var("COMPUTERNAME").ok())
            .filter(|name| !name.trim().is_empty());
        from_env
            .or_else(|| {
                std::fs::read_to_string("/etc/hostname")
                    .ok()
                    .map(|name| name.trim().to_owned())
                    .filter(|name| !name.is_empty())
            })
            .unwrap_or_else(|| "EMWebShare host".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_beacon_round_trips_without_secrets() {
        let beacon = Beacon {
            kind: KIND.into(),
            instance: Some(instance_id()),
            name: "Phone".into(),
            address: "http://192.168.1.10:8000".into(),
            https: false,
            quic: false,
        };
        let json = serde_json::to_string(&beacon).unwrap();
        let back: Beacon = serde_json::from_str(&json).unwrap();
        assert_eq!(back.address, beacon.address);
        assert!(!back.https && !back.quic);
        assert!(!json.contains("password"));
    }

    #[test]
    fn discovers_other_instances_and_older_versions_but_not_itself() {
        let beacon = |instance| Beacon {
            kind: KIND.into(),
            instance,
            name: "Same device model".into(),
            address: "https://192.0.2.10:8000".into(),
            https: true,
            quic: true,
        };
        assert!(beacon(Some(instance_id())).into_remote_host().is_none());
        assert!(beacon(Some(uuid::Uuid::new_v4()))
            .into_remote_host()
            .is_some());
        let mut older = beacon(None);
        let wire = serde_json::to_string(&older).unwrap();
        assert!(!wire.contains("instance"));
        assert!(serde_json::from_str::<Beacon>(&wire)
            .unwrap()
            .into_remote_host()
            .is_some());
        older.address = "http://192.0.2.10:8000".into();
        assert!(older.into_remote_host().is_none());
    }

    #[test]
    fn stale_hosts_leave_the_list() {
        let discovery = Discovery::default();
        discovery.hosts.lock().insert(
            "http://192.168.1.10:8000".into(),
            (
                Host {
                    name: "Phone".into(),
                    address: "http://192.168.1.10:8000".into(),
                    https: false,
                    quic: false,
                },
                Instant::now() - ALIVE_FOR - Duration::from_secs(1),
            ),
        );
        assert!(discovery.hosts().is_empty());
    }
}
