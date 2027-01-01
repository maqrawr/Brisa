//! Descarga HTTPS con WinHTTP. Lo llaman hilos aparte.

use windows::Win32::Networking::WinHttp::*;
use windows::core::{Error, HSTRING, PCWSTR, Result, w};

struct Handle(*mut core::ffi::c_void);

impl Handle {
    fn new(h: *mut core::ffi::c_void) -> Result<Self> {
        if h.is_null() { Err(Error::from_thread()) } else { Ok(Self(h)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// Falla si la respuesta no es 200 o pasa de `limit` bytes.
pub fn get(host: &str, path: &str, limit: usize) -> Result<Vec<u8>> {
    let fail = || Error::from(windows::Win32::Foundation::E_FAIL);
    unsafe {
        let session = Handle::new(WinHttpOpen(w!("Brisa"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000)?;
        let connection = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let request = Handle::new(WinHttpOpenRequest(connection.0, w!("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let (mut status, mut size) = (0u32, 4u32);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        WinHttpQueryHeaders(request.0, what, PCWSTR::null(), Some(&mut status as *mut _ as *mut _), &mut size, std::ptr::null_mut())?;
        if status != 200 {
            return Err(fail());
        }
        let mut out = Vec::new();
        let mut chunk = vec![0u8; 64 << 10];
        loop {
            let mut n = 0;
            WinHttpReadData(request.0, chunk.as_mut_ptr() as *mut _, chunk.len() as u32, &mut n)?;
            if n == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&chunk[..n as usize]);
            if out.len() > limit {
                return Err(fail());
            }
        }
    }
}

pub fn text(host: &str, path: &str) -> Option<String> {
    String::from_utf8(get(host, path, 1 << 20).ok()?).ok()
}

/// La dirección de esta PC en su red. No manda nada: solo pregunta por dónde saldría.
pub fn own_address() -> std::io::Result<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0")?;
    s.connect("192.0.2.1:9")?;
    let ip = s.local_addr()?.ip();
    if ip.is_loopback() || ip.is_unspecified() { Err(std::io::ErrorKind::NotConnected.into()) } else { Ok(ip) }
}
