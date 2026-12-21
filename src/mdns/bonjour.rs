//! Host-only registration through the macOS DNS-SD API (dns_sd.h).
use super::accepts_address;
use std::ffi::{c_char, c_void, CString};
use std::net::IpAddr;
use std::{io, ptr};

type Handle = *mut c_void;
const UNIQUE: u32 = 0x20;
const LOCAL_ONLY: u32 = u32::MAX;

unsafe extern "C" {
    fn DNSServiceCreateConnection(service: *mut Handle) -> i32;
    fn DNSServiceRegisterRecord(
        service: Handle,
        record: *mut Handle,
        flags: u32,
        interface: u32,
        name: *const c_char,
        rrtype: u16,
        class: u16,
        len: u16,
        data: *const c_void,
        ttl: u32,
        callback: extern "C" fn(Handle, Handle, u32, i32, *mut i32),
        context: *mut i32,
    ) -> i32;
    fn DNSServiceRefSockFD(service: Handle) -> i32;
    fn DNSServiceProcessResult(service: Handle) -> i32;
    fn DNSServiceRefDeallocate(service: Handle);
}

pub(super) struct Registration(Handle);
impl Drop for Registration {
    fn drop(&mut self) {
        // SAFETY: this owns the connection and all its records exclusively.
        unsafe { DNSServiceRefDeallocate(self.0) }
    }
}

extern "C" fn reply(_: Handle, _: Handle, _: u32, error: i32, result: *mut i32) {
    // SAFETY: only invoked synchronously by our single ProcessResult call.
    unsafe { *result = error }
}

fn check(code: i32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!("Bonjour error {code}")))
    }
}

// macOS may ignore multicast replies from another responder on the same
// machine. LocalOnly makes the name available to browsers on the host
// without publishing an additional record to other devices.
pub(super) fn local_record(host: &str, bind: IpAddr) -> Option<Registration> {
    match register_local(host, bind) {
        Ok(record) => record,
        Err(err) => {
            tracing::warn!("Could not register {host} with local Bonjour: {err}");
            None
        }
    }
}

fn register_local(host: &str, bind: IpAddr) -> std::io::Result<Option<Registration>> {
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
        IpAddr::V4(ip) => (1, ip.octets().to_vec()),
        IpAddr::V6(ip) => (28, ip.octets().to_vec()),
    };
    let name = CString::new(host)?;
    let mut service = ptr::null_mut();
    let mut record = ptr::null_mut();
    let mut result = -1;
    // SAFETY: dns_sd.h copies name and address during registration. The
    // callback context is live for the sole ProcessResult call. No dispatch
    // queue is attached and the handle stays on the monitor thread.
    unsafe {
        check(DNSServiceCreateConnection(&mut service))?;
        let registration = Registration(service);
        check(DNSServiceRegisterRecord(
            service,
            &mut record,
            UNIQUE,
            LOCAL_ONLY,
            name.as_ptr(),
            kind,
            1,
            bytes.len() as u16,
            bytes.as_ptr().cast(),
            0,
            reply,
            &mut result,
        ))?;
        let mut fd = libc::pollfd {
            fd: DNSServiceRefSockFD(service),
            events: libc::POLLIN,
            revents: 0,
        };
        match libc::poll(&mut fd, 1, 2000) {
            -1 => return Err(io::Error::last_os_error()),
            0 => return Err(io::ErrorKind::TimedOut.into()),
            _ => check(DNSServiceProcessResult(service))?,
        }
        check(result)?;
        Ok(Some(registration))
    }
}
