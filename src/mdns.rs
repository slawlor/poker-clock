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

use mdns_sd::{DaemonEvent, ServiceDaemon, ServiceInfo};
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

/// Register `label.local` plus one DNS-SD service per listener.
///
/// `bind` is the server's bind address: unspecified means advertise
/// the addresses of all interfaces (auto); a specific address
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
        let info = if bind.is_unspecified() {
            ServiceInfo::new(
                service_type,
                "Poker Clock",
                &host_fqdn,
                "",
                service.port,
                &properties[..],
            )
            .map_err(|err| err.to_string())?
            .enable_addr_auto()
        } else {
            ServiceInfo::new(
                service_type,
                "Poker Clock",
                &host_fqdn,
                bind,
                service.port,
                &properties[..],
            )
            .map_err(|err| err.to_string())?
        };
        fullnames.push(info.get_fullname().to_string());
        daemon.register(info).map_err(|err| err.to_string())?;
    }

    // Surface conflict renames and daemon errors; everything else
    // (announces, IP changes) is noise. The thread ends when the
    // daemon shuts down and the channel closes.
    if let Ok(monitor) = daemon.monitor() {
        std::thread::spawn(move || {
            while let Ok(event) = monitor.recv() {
                match event {
                    DaemonEvent::NameChange(change) => {
                        eprintln!(
                            "warning: mDNS name conflict: {} is now {} \
                             (another device already uses the name)",
                            change.original.trim_end_matches('.'),
                            change.new_name.trim_end_matches('.')
                        );
                    }
                    DaemonEvent::Error(err) => {
                        eprintln!("warning: mDNS daemon error: {err}");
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
