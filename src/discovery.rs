//! Lets a host announce itself on the local network so the Connect tab can
//! list nearby rooms. A beacon carries only what the host screen already shows:
//! its address, whether it uses HTTPS, and whether it offers HTTP/3. It never
//! carries the room password or any file name.
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io,
    net::{Ipv4Addr, SocketAddrV4, UdpSocket},
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{runtime::Runtime, sync::watch, time::Instant};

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

#[derive(Default)]
struct Nearby(HashMap<String, (Host, Instant)>);

impl Nearby {
    fn observe(&mut self, host: Host, now: Instant) -> bool {
        if let Some((previous, deadline)) = self.0.get_mut(&host.address) {
            *deadline = now + ALIVE_FOR;
            if *previous == host {
                return false;
            }
            *previous = host;
        } else {
            self.0.insert(host.address.clone(), (host, now + ALIVE_FOR));
        }
        true
    }

    fn expire(&mut self, now: Instant) -> bool {
        let before = self.0.len();
        self.0.retain(|_, (_, deadline)| *deadline > now);
        self.0.len() != before
    }

    fn next_expiry(&self) -> Option<Instant> {
        self.0.values().map(|(_, deadline)| *deadline).min()
    }

    fn snapshot(&self) -> Arc<[Host]> {
        let mut live: Vec<_> = self.0.values().map(|(host, _)| host.clone()).collect();
        live.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.address.cmp(&b.address)));
        live.into()
    }
}

/// The nearby hosts known to this device, shared by the listener and the UI.
pub struct Discovery {
    hosts: watch::Receiver<Arc<[Host]>>,
    listener: tokio::task::JoinHandle<()>,
}

impl Discovery {
    /// Starts listening for beacons. A failure simply leaves the list empty and
    /// rooms are still reachable by their typed address.
    pub fn listen(rt: &Runtime, changed: impl Fn() + Send + 'static) -> io::Result<Self> {
        let socket = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, DISCOVERY_PORT))?;
        socket.set_nonblocking(true)?;
        let _enter = rt.enter();
        let socket = tokio::net::UdpSocket::from_std(socket)?;
        let (tx, hosts) = watch::channel::<Arc<[Host]>>(Arc::from([]));
        let listener = rt.spawn(async move {
            let mut nearby = Nearby::default();
            // Receive a whole UDP datagram on Windows too; oversized beacons are ignored.
            let mut buffer = vec![0u8; u16::MAX as usize];
            loop {
                let receive = socket.recv_from(&mut buffer);
                let packet = match nearby.next_expiry() {
                    Some(deadline) => tokio::time::timeout_at(deadline, receive).await.ok(),
                    None => Some(receive.await),
                };
                let now = Instant::now();
                let mut dirty = nearby.expire(now);
                match packet {
                    Some(Ok((len, _))) if len <= 1024 => {
                        if let Some(host) = serde_json::from_slice::<Beacon>(&buffer[..len])
                            .ok()
                            .and_then(Beacon::into_remote_host)
                        {
                            dirty |= nearby.observe(host, now);
                        }
                    }
                    Some(Err(e)) if e.kind() == io::ErrorKind::Interrupted => (),
                    Some(Err(_)) => break,
                    Some(Ok(_)) | None => (),
                }
                if dirty {
                    tx.send_replace(nearby.snapshot());
                    changed();
                }
            }
            drop(tx);
            changed();
        });
        Ok(Self { hosts, listener })
    }

    /// Recently announced hosts, in a stable order across beacon refreshes.
    pub fn hosts(&self) -> Option<Arc<[Host]>> {
        if self.hosts.has_changed().is_err() {
            None
        } else {
            Some(self.hosts.borrow().clone())
        }
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

/// Announces a room while it runs. Sending failures are ignored: a network
/// without broadcast still leaves the room reachable by its address.
pub struct Announce {
    task: tokio::task::JoinHandle<()>,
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
        socket.set_nonblocking(true)?;
        let socket = tokio::net::UdpSocket::from_std(socket)?;
        let target = SocketAddrV4::new(Ipv4Addr::BROADCAST, DISCOVERY_PORT);
        let task = tokio::spawn(async move {
            loop {
                let _ = socket.send_to(&payload, target).await;
                tokio::time::sleep(EVERY).await;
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
    fn repeat_beacons_extend_lifetime_without_changing_the_list() {
        let mut nearby = Nearby::default();
        let mut host = Host {
            name: "Phone".into(),
            address: "http://192.0.2.1:8000".into(),
            https: false,
            quic: false,
        };
        let now = Instant::now();
        assert_eq!(nearby.next_expiry(), None);
        assert!(nearby.observe(host.clone(), now));
        assert!(!nearby.observe(host.clone(), now + EVERY));
        assert!(!nearby.expire(now + ALIVE_FOR));
        host.name = "Other name".into();
        assert!(nearby.observe(host.clone(), now + ALIVE_FOR));
        assert_eq!(&*nearby.snapshot(), &[host]);
        let expiry = now + ALIVE_FOR * 2;
        assert_eq!(nearby.next_expiry(), Some(expiry));
        assert!(nearby.expire(expiry));
        assert_eq!(nearby.next_expiry(), None);
    }
}
