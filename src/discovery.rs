//! Lets a host announce itself on the local network so the Connect tab can
//! list nearby rooms. A beacon carries only what the host screen already shows:
//! its address, whether it uses HTTPS, and whether it offers HTTP/3. It never
//! carries the room password or any file name.
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io,
    net::{Ipv4Addr, SocketAddrV4, UdpSocket},
    sync::Arc,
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
    name: String,
    address: String,
    https: bool,
    /// Set when the room advertises HTTP/3, so a peer can try QUIC first.
    quic: bool,
}

/// One nearby host as shown on the Connect tab.
#[derive(Clone, PartialEq, Debug)]
pub struct Host {
    pub name: String,
    pub address: String,
    pub https: bool,
    pub quic: bool,
}

#[derive(Default)]
struct List {
    hosts: HashMap<String, (Host, Instant)>,
}

/// The nearby hosts known to this device, shared by the listener and the UI.
#[derive(Clone, Default)]
pub struct Discovery {
    list: Arc<Mutex<List>>,
}

impl Discovery {
    /// Starts listening for beacons and returns the shared list.
    pub fn listen() -> io::Result<Self> {
        let socket = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, DISCOVERY_PORT))?;
        socket.set_broadcast(true)?;
        socket.set_nonblocking(true)?;
        let socket = tokio::net::UdpSocket::from_std(socket)?;
        let discovery = Self::default();
        let list = discovery.list.clone();
        tokio::spawn(async move {
            let mut buffer = [0u8; 1024];
            loop {
                let Ok((len, _)) = socket.recv_from(&mut buffer).await else {
                    continue;
                };
                let Ok(beacon) = serde_json::from_slice::<Beacon>(&buffer[..len]) else {
                    continue;
                };
                if beacon.kind != KIND {
                    continue;
                }
                let host = Host {
                    name: beacon.name,
                    address: beacon.address,
                    https: beacon.https,
                    quic: beacon.quic,
                };
                list.lock()
                    .hosts
                    .insert(host.address.clone(), (host, Instant::now()));
            }
        });
        Ok(discovery)
    }

    /// The hosts that sent a beacon recently, newest first.
    pub fn hosts(&self) -> Vec<Host> {
        let mut list = self.list.lock();
        list.hosts.retain(|_, (_, seen)| seen.elapsed() < ALIVE_FOR);
        let mut hosts: Vec<(Host, Instant)> = list.hosts.values().cloned().collect();
        hosts.sort_by(|a, b| b.1.cmp(&a.1));
        hosts.into_iter().map(|(host, _)| host).collect()
    }
}

/// Announces a room until dropped. Sending failures are ignored: a network
/// without broadcast still leaves the room reachable by its address.
pub struct Announce {
    task: tokio::task::JoinHandle<()>,
}

impl Announce {
    pub fn start(name: &str, address: &str, https: bool, quic: bool) -> io::Result<Self> {
        let beacon = Beacon {
            kind: KIND.into(),
            name: name.into(),
            address: address.into(),
            https,
            quic,
        };
        let payload = serde_json::to_vec(&beacon)?;
        let socket = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0))?;
        socket.set_broadcast(true)?;
        socket.set_nonblocking(true)?;
        let socket = tokio::net::UdpSocket::from_std(socket)?;
        let task = tokio::spawn(async move {
            // The local broadcast address reaches every host on the same
            // Wi-Fi or Ethernet segment.
            let target = SocketAddrV4::new(Ipv4Addr::BROADCAST, DISCOVERY_PORT);
            let mut interval = tokio::time::interval(EVERY);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            interval.tick().await;
            loop {
                interval.tick().await;
                let _ = socket.send_to(&payload, target).await;
            }
        });
        Ok(Self { task })
    }
}

impl Drop for Announce {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// A compact device name for the host list, such as the model or hostname.
pub fn device_name() -> String {
    #[cfg(target_os = "android")]
    return crate::android_host::device_name();
    #[cfg(not(target_os = "android"))]
    {
        std::env::var("HOSTNAME")
            .or_else(|_| std::env::var("COMPUTERNAME"))
            .unwrap_or_else(|_| "EMWebShare host".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_beacon_round_trips_without_secrets() {
        let beacon = Beacon {
            kind: KIND.into(),
            name: "Phone".into(),
            address: "http://192.168.1.10:8000".into(),
            https: false,
            quic: false,
        };
        let json = serde_json::to_string(&beacon).unwrap();
        let back: Beacon = serde_json::from_str(&json).unwrap();
        assert_eq!(back.address, beacon.address);
        assert!(!json.contains("password"));
    }
}
