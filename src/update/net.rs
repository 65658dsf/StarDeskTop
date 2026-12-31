//! Synchronous WinHTTP on the update worker. The client sends no API keys
//! or account credentials, including when a storage provider redirects.
use anyhow::{ensure, Context, Result};
use std::{
    ffi::c_void,
    io::{self, Read},
    ptr,
};
use windows::{
    core::{w, HSTRING},
    Win32::{Globalization::*, Networking::WinHttp::*},
};

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Result<Self> {
        if raw.is_null() {
            return Err(windows::core::Error::from_thread().into());
        }
        Ok(Self(raw))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

// Fields are dropped from the request back to the session.
pub struct Response {
    request: Handle,
    _connection: Handle,
    _session: Handle,
}

impl Read for Response {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut read = 0;
        unsafe {
            WinHttpReadData(
                self.request.0,
                buf.as_mut_ptr().cast(),
                buf.len().min(u32::MAX as usize) as u32,
                &mut read,
            )
            .map_err(io::Error::other)?;
        }
        Ok(read as usize)
    }
}

pub fn request(host: &str, path: &str, post: Option<&str>, timeout: i32) -> Result<Response> {
    unsafe {
        let agent = HSTRING::from(if host == "api.met.no" {
            concat!(
                "StarDesk/",
                env!("CARGO_PKG_VERSION"),
                " github.com/65658dsf/StarDeskTop"
            )
        } else {
            concat!("StarDesk/", env!("CARGO_PKG_VERSION"))
        });
        let session = Handle::new(WinHttpOpen(
            &agent,
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            None,
            None,
            0,
        ))?;
        WinHttpSetTimeouts(session.0, timeout, timeout, timeout, timeout)?;
        let connection = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let method = if post.is_some() {
            w!("POST")
        } else {
            w!("GET")
        };
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            method,
            &HSTRING::from(path),
            None,
            None,
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP.to_ne_bytes()),
        )?;
        let headers: Vec<u16> = if post.is_some() {
            "Content-Type: application/json\r\n"
        } else if host == "api.met.no" {
            "Accept: application/json\r\n"
        } else {
            "Cache-Control: no-cache\r\n"
        }
        .encode_utf16()
        .collect();
        let len = post.map_or(0, |s| s.len() as u32);
        WinHttpSendRequest(
            request.0,
            Some(&headers),
            post.map(|s| s.as_ptr().cast()),
            len,
            len,
            0,
        )?;
        WinHttpReceiveResponse(request.0, ptr::null_mut())?;
        let mut status = 0u32;
        let mut size = size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            None,
            Some(ptr::addr_of_mut!(status).cast()),
            &mut size,
            ptr::null_mut(),
        )?;
        ensure!(status == 200, "HTTP {status}");
        Ok(Response {
            request,
            _connection: connection,
            _session: session,
        })
    }
}

pub fn text(response: Response) -> Result<String> {
    const LIMIT: u64 = 256 * 1024;
    let mut text = String::new();
    response.take(LIMIT + 1).read_to_string(&mut text)?;
    ensure!(text.len() as u64 <= LIMIT, "更新信息过大");
    Ok(text)
}

fn trace_region(body: &str) -> Option<bool> {
    body.lines().find_map(|line| {
        let code = line.strip_prefix("loc=")?;
        (code.len() == 2 && code.bytes().all(|b| b.is_ascii_uppercase()) && code != "XX")
            .then_some(code == "CN")
    })
}

pub fn mainland() -> bool {
    // No device identifier or IP address is sent as a parameter or persisted.
    if let Some(result) = request("www.cloudflare.com", "/cdn-cgi/trace", None, 3000)
        .and_then(text)
        .ok()
        .and_then(|s| trace_region(&s))
    {
        return result;
    }
    let mut region = [0u16; 8];
    unsafe {
        GetGeoInfoW(
            GetUserGeoID(GEOCLASS_NATION),
            GEO_ISO2,
            Some(&mut region),
            0,
        ) > 0
            && region.starts_with(&[b'C' as u16, b'N' as u16])
    }
}

pub fn sha256() -> Result<Hash> {
    use windows::Win32::Security::Cryptography::*;
    let mut hash = BCRYPT_HASH_HANDLE::default();
    unsafe {
        BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut hash, None, None, 0)
            .ok()
            .context("无法初始化文件校验")?;
    }
    Ok(Hash(hash))
}

use windows::Win32::Security::Cryptography::{
    BCryptDestroyHash, BCryptFinishHash, BCryptHashData, BCRYPT_HASH_HANDLE,
};
pub struct Hash(BCRYPT_HASH_HANDLE);
impl Hash {
    pub fn update(&self, bytes: &[u8]) -> Result<()> {
        unsafe {
            BCryptHashData(self.0, bytes, 0).ok()?;
        }
        Ok(())
    }
    pub fn finish(self) -> Result<String> {
        let mut digest = [0; 32];
        unsafe {
            BCryptFinishHash(self.0, &mut digest, 0).ok()?;
        }
        Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
    }
}
impl Drop for Hash {
    fn drop(&mut self) {
        unsafe {
            let _ = BCryptDestroyHash(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn routes_by_country_not_language() {
        assert_eq!(trace_region("fl=xyz\r\nloc=CN\r\n"), Some(true));
        for code in ["HK", "TW", "MO", "SG", "US"] {
            assert_eq!(trace_region(&format!("loc={code}")), Some(false));
        }
        for invalid in ["loc=XX", "loc=CNtest", "<html>", "ip=123"] {
            assert_eq!(trace_region(invalid), None);
        }
    }
}
