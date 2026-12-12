use std::net::{IpAddr, Ipv4Addr, UdpSocket};

pub(crate) fn advertised_interface(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ![
        "lo",
        "tun",
        "tap",
        "utun",
        "wg",
        "tailscale",
        "vpn",
        "wireguard",
        "docker",
        "br-",
        "veth",
        "virbr",
        "vmnet",
        "vbox",
        "vethernet",
        "zt",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

#[cfg(test)]
#[test]
fn physical_and_tunnel_interface_names_are_distinguished() {
    for name in ["wlan0", "en0", "Wi-Fi", "Ethernet 2"] {
        assert!(advertised_interface(name));
    }
    for name in [
        "utun3",
        "tun0",
        "WireGuard Tunnel",
        "tailscale0",
        "vEthernet (Default Switch)",
    ] {
        assert!(!advertised_interface(name));
    }
}

pub fn addresses() -> Vec<IpAddr> {
    let route = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|socket| {
            socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9))?;
            Ok(socket.local_addr()?.ip())
        })
        .ok();
    let Ok(interfaces) = if_addrs::get_if_addrs() else {
        return route.into_iter().collect();
    };
    let mut addresses: Vec<_> = interfaces
        .into_iter()
        .filter_map(|iface| match iface.ip() {
            IpAddr::V4(ip)
                if !ip.is_loopback()
                    && !ip.is_unspecified()
                    && advertised_interface(&iface.name) =>
            {
                Some(ip)
            }
            _ => None,
        })
        .collect();
    addresses.sort_by_key(|ip| (!ip.is_private(), Some(IpAddr::V4(*ip)) != route, *ip));
    addresses.dedup();
    addresses.into_iter().map(IpAddr::V4).collect()
}
