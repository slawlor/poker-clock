//! Best-effort mDNS/Bonjour name registration.
//!
//! On startup the server advertises itself as `pokerclock.local`
//! (configurable via `--mdns-name`, disable with `--no-mdns`) so
//! phones and TVs can use a friendly name instead of a LAN IP that
//! changes with DHCP. This is strictly best effort: multicast may be
//! blocked (some Wi-Fi networks, Docker bridge networking, CI
//! sandboxes), so any failure logs one warning and startup continues
//! — the IP URLs printed at startup always work.
//!
//! Services advertised: `_https._tcp` on the HTTPS port (phones,
//! installable PWA) and `_http._tcp` on the plain-HTTP port (TV
//! displays), mirroring the dual-publish listeners. Without `--tls`
//! only `_http._tcp` on the main port.

use mdns_sd::{DaemonEvent, IfKind, IfPredicate, ServiceDaemon, ServiceInfo};
use std::net::IpAddr;

/// Default mDNS host label: `pokerclock.local`.
pub const DEFAULT_NAME: &str = "pokerclock";

/// Validate and normalize an mDNS host label.
///
/// Accepts `pokerclock`, `pokerclock.local` or `pokerclock.local.`
/// and returns the bare label. A single DNS label only: 1–63 chars
/// of lowercase letters, digits and hyphens, not starting or ending
/// with a hyphen. Used as a clap value parser, so bad names are a
/// usage error (exit 2) before anything starts.
pub fn parse_name(input: &str) -> Result<String, String> {
    let trimmed = input.trim().trim_end_matches('.');
    let label = trimmed
        .strip_suffix(".local")
        .or_else(|| trimmed.strip_suffix(".LOCAL"))
        .unwrap_or(trimmed)
        .to_ascii_lowercase();
    if label.is_empty() || label.len() > 63 {
        return Err(format!(
            "invalid mDNS name {input:?}: use 1-63 characters, e.g. pokerclock"
        ));
    }
    if label.starts_with('-') || label.ends_with('-') {
        return Err(format!(
            "invalid mDNS name {input:?}: must not start or end with a hyphen"
        ));
    }
    if !label
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(format!(
            "invalid mDNS name {input:?}: letters, digits and hyphens only \
             (a single label, no dots — .local is added for you)"
        ));
    }
    Ok(label)
}

/// One advertised service: which listener it points at.
#[derive(Clone, Copy)]
pub struct AdvertisedService {
    pub tls: bool,
    pub port: u16,
}

/// A live mDNS registration. Dropping/shutting down unregisters the
/// services and stops the daemon thread, sending goodbye packets so
/// the name stops resolving promptly instead of lingering until TTL.
pub struct Advertiser {
    daemon: ServiceDaemon,
    fullnames: Vec<String>,
    /// Hostname without the trailing dot, e.g. `pokerclock.local`.
    /// This is the requested name; on a conflict the daemon renames
    /// (e.g. `pokerclock-2.local`) and the monitor thread prints the
    /// actual name.
    pub hostname: String,
}

fn accepts_address(bind: IpAddr, address: IpAddr) -> bool {
    !address.is_loopback()
        && !address.is_unspecified()
        && bind.is_ipv4() == address.is_ipv4()
        && (bind.is_unspecified() || bind == address)
}

// macOS may ignore multicast replies from another responder on the same
// machine. LocalOnly makes the name available to browsers on the host
// without publishing an additional record to other devices.
#[cfg(target_os = "macos")]
async fn local_record(host: &str, bind: IpAddr) -> Option<async_dnssd::Record> {
    match register_local(host, bind).await {
        Ok(record) => record,
        Err(err) => {
            tracing::warn!("Could not register {host} with local Bonjour: {err}");
            None
        }
    }
}

#[cfg(target_os = "macos")]
async fn register_local(host: &str, bind: IpAddr) -> std::io::Result<Option<async_dnssd::Record>> {
    use async_dnssd::{Interface, RegisterRecordData, RegisterRecordFlags, Type};
    let address = if bind.is_unspecified() {
        let Some(ip) = if_addrs::get_if_addrs()?
            .into_iter()
            .filter(|iface| iface.is_oper_up() && !iface.is_loopback() && !iface.is_p2p())
            .map(|iface| iface.ip())
            .find(|ip| accepts_address(bind, *ip))
        else {
            return Ok(None);
        };
        ip
    } else {
        bind
    };
    let (kind, bytes) = match address {
        IpAddr::V4(ip) => (Type::A, ip.octets().to_vec()),
        IpAddr::V6(ip) => (Type::AAAA, ip.octets().to_vec()),
    };
    let options = RegisterRecordData {
        interface: Interface::LocalOnly,
        flags: RegisterRecordFlags::UNIQUE,
        ..Default::default()
    };
    async_dnssd::connect()?
        .register_record_extended(host, kind, &bytes, options)?
        .await
        .map(Some)
}

/// Register `label.local` plus one DNS-SD service per listener.
///
/// `bind` is the server's bind address: unspecified means advertise
/// non-loopback addresses in the listener’s IP family; a specific address
/// advertises only that address. Callers should not register at all
/// for a loopback bind — the name would resolve to a LAN address
/// where nothing is listening.
pub fn start(
    label: &str,
    bind: IpAddr,
    services: &[AdvertisedService],
) -> Result<Advertiser, String> {
    let daemon = ServiceDaemon::new().map_err(|err| err.to_string())?;
    let hostname = format!("{label}.local");
    let host_fqdn = format!("{hostname}.");
    // Filter both startup and subsequent interface changes. Otherwise an
    // IPv4-only listener can publish AAAA records that clients cannot use.
    daemon
        .disable_interface(IfKind::Predicate(IfPredicate::new(move |iface| {
            iface.is_loopback() || !accepts_address(bind, iface.ip())
        })))
        .map_err(|err| err.to_string())?;
    let instance = if label == DEFAULT_NAME {
        "Poker Clock"
    } else {
        label
    };
    let mut fullnames = Vec::new();
    for service in services {
        let service_type = if service.tls {
            "_https._tcp.local."
        } else {
            "_http._tcp.local."
        };
        let properties = [
            ("path", "/"),
            ("version", env!("CARGO_PKG_VERSION")),
            ("tls", if service.tls { "1" } else { "0" }),
        ];
        let info = ServiceInfo::new(
            service_type,
            instance,
            &host_fqdn,
            "",
            service.port,
            &properties[..],
        )
        .map_err(|err| err.to_string())?
        .enable_addr_auto();
        fullnames.push(info.get_fullname().to_string());
        daemon.register(info).map_err(|err| err.to_string())?;
    }

    // Keep the local record alive until the daemon closes the channel.
    if let Ok(monitor) = daemon.monitor() {
        tokio::spawn(async move {
            #[cfg(target_os = "macos")]
            let mut local_name = host_fqdn;
            #[cfg(target_os = "macos")]
            let mut local = local_record(&local_name, bind).await;
            while let Ok(event) = monitor.recv_async().await {
                match event {
                    DaemonEvent::NameChange(change) => {
                        #[cfg(target_os = "macos")]
                        if change.original == local_name {
                            drop(local);
                            local_name.clone_from(&change.new_name);
                            local = local_record(&local_name, bind).await;
                        }
                        tracing::warn!(
                            "mDNS name conflict: {} is now {} \
                             (another device already uses the name)",
                            change.original.trim_end_matches('.'),
                            change.new_name.trim_end_matches('.')
                        );
                    }
                    DaemonEvent::Error(err) => {
                        tracing::warn!("mDNS daemon error: {err}");
                    }
                    #[cfg(target_os = "macos")]
                    DaemonEvent::IpAdd(_) | DaemonEvent::IpDel(_) if bind.is_unspecified() => {
                        drop(local);
                        local = local_record(&local_name, bind).await;
                    }
                    _ => {}
                }
            }
        });
    }

    Ok(Advertiser {
        daemon,
        fullnames,
        hostname,
    })
}

impl Advertiser {
    /// Unregister all services and stop the daemon, waiting briefly
    /// for the goodbye packets to go out. Best effort: errors are
    /// ignored, shutdown never hangs on mDNS.
    pub fn shutdown(self) {
        for fullname in &self.fullnames {
            if let Ok(receiver) = self.daemon.unregister(fullname) {
                let _ = receiver.recv_timeout(std::time::Duration::from_secs(2));
            }
        }
        if let Ok(receiver) = self.daemon.shutdown() {
            let _ = receiver.recv_timeout(std::time::Duration::from_secs(2));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advertised_addresses_match_the_listener() {
        let accepts = |bind: &str, address: &str| {
            accepts_address(bind.parse().unwrap(), address.parse().unwrap())
        };
        assert!(accepts("0.0.0.0", "192.0.2.1"));
        assert!(!accepts("0.0.0.0", "2001:db8::1"));
        assert!(!accepts("0.0.0.0", "127.0.0.1"));
        assert!(!accepts("0.0.0.0", "0.0.0.0"));
        assert!(accepts("::", "2001:db8::1"));
        assert!(!accepts("::", "::1"));
        assert!(!accepts("::", "192.0.2.1"));
        assert!(accepts("192.0.2.1", "192.0.2.1"));
        assert!(!accepts("192.0.2.1", "192.0.2.2"));
    }

    #[test]
    fn parse_name_accepts_label_and_local_forms() {
        assert_eq!(parse_name("pokerclock").unwrap(), "pokerclock");
        assert_eq!(parse_name("pokerclock.local").unwrap(), "pokerclock");
        assert_eq!(parse_name("pokerclock.local.").unwrap(), "pokerclock");
        assert_eq!(parse_name("  PokerClock  ").unwrap(), "pokerclock");
        assert_eq!(parse_name("game-night-2").unwrap(), "game-night-2");
        assert_eq!(parse_name("a").unwrap(), "a");
        assert_eq!(parse_name(&"a".repeat(63)).unwrap().len(), 63);
    }

    #[test]
    fn parse_name_rejects_invalid_labels() {
        for bad in [
            "",
            "   ",
            ".local",
            "-pokerclock",
            "pokerclock-",
            "poker clock",
            "poker_clock",
            "poker.clock",
            "pokerclock.example.com",
            "pokerclock!",
            "caf\u{e9}",
        ] {
            assert!(parse_name(bad).is_err(), "{bad:?} must be rejected");
        }
        assert!(parse_name(&"a".repeat(64)).is_err());
    }
}
