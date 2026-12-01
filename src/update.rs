//! Asking GitHub whether a newer release exists. Nothing here runs on its own:
//! only the "Check for updates" button in Settings > About & advanced calls it.
//! deskfolds is one file with no installer, so a newer version is not
//! installed: its release page has the download.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DISABLE_FEATURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
};

use crate::util::wide;

const LATEST: &str = "/Matthieu1999/deskfolds/releases/latest";

#[derive(Debug, PartialEq)]
pub enum Check {
    UpToDate,
    /// The repository has no published release yet.
    NoRelease,
    /// This newer version is on GitHub.
    Available(String),
}

/// GitHub answers the latest-release page with a redirect to that release,
/// `.../releases/tag/v1.2.3`, or to `.../releases` when there is none. The
/// redirect is read instead of followed: no API and no JSON to parse.
pub fn check() -> Result<Check, String> {
    let (status, location) = latest_location()?;
    match status {
        301 | 302 | 303 | 307 | 308 => Ok(read(&location, env!("CARGO_PKG_VERSION"))),
        404 => Ok(Check::NoRelease),
        _ => Err(format!("GitHub answered with status {status}")),
    }
}

/// Opens the latest release, with its notes and deskfolds.exe, in the browser.
pub fn open_page() {
    crate::util::launch(&format!("https://github.com{LATEST}"), "");
}

fn read(location: &str, current: &str) -> Check {
    match location.rsplit_once("/releases/tag/") {
        Some((_, tag)) => {
            let version = tag.trim_start_matches('v');
            if newer(version, current) { Check::Available(version.into()) } else { Check::UpToDate }
        }
        None => Check::NoRelease,
    }
}

/// Whether `a` is a later version than `b`, comparing major, minor and patch as numbers.
fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> { v.split(['.', '-', '+']).take(3).map(|p| p.parse().unwrap_or(0)).collect() };
    parts(a) > parts(b)
}

/// A HEAD request for the latest-release page through WinHTTP, which uses the
/// system proxy. Returns the status code and the Location header ("" if none).
fn latest_location() -> Result<(u32, String), String> {
    let fail = |step: &str| format!("network error ({step}): {}", std::io::Error::last_os_error());
    let agent = wide(&format!("deskfolds/{}", env!("CARGO_PKG_VERSION")));
    let (host, path, verb) = (wide("github.com"), wide(LATEST), wide("HEAD"));
    unsafe {
        let session = Handle(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0));
        let connect = Handle(WinHttpConnect(session.0, host.as_ptr(), 443, 0));
        let request = Handle(WinHttpOpenRequest(connect.0, verb.as_ptr(), path.as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE));
        if session.0.is_null() || connect.0.is_null() || request.0.is_null() {
            return Err(fail("open"));
        }
        let off = WINHTTP_DISABLE_REDIRECTS;
        if WinHttpSetOption(request.0, WINHTTP_OPTION_DISABLE_FEATURE, (&raw const off).cast(), 4) == 0 {
            return Err(fail("option"));
        }
        if WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0 {
            return Err(fail("send"));
        }
        if WinHttpReceiveResponse(request.0, null_mut()) == 0 {
            return Err(fail("receive"));
        }
        let (mut status, mut size) = (0u32, 4u32);
        let level = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        if WinHttpQueryHeaders(request.0, level, null(), (&raw mut status).cast(), &mut size, null_mut()) == 0 {
            return Err(fail("status"));
        }
        let mut location = [0u16; 1024];
        let mut size = size_of_val(&location) as u32;
        let found = WinHttpQueryHeaders(request.0, WINHTTP_QUERY_LOCATION, null(), location.as_mut_ptr().cast(), &mut size, null_mut()) != 0;
        // The size comes back in bytes, without the final NUL.
        let location = if found { String::from_utf16_lossy(&location[..size as usize / 2]) } else { String::new() };
        Ok((status, location))
    }
}

/// Closes a WinHTTP handle when it goes out of scope.
struct Handle(*mut core::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        assert!(newer("1.0.10", "1.0.9"));
        assert!(newer("1.0.0", "0.6.1"));
        assert!(!newer("1.0.0", "1.0.0"));
        assert!(!newer("0.9.9", "1.0.0"));
    }

    #[test]
    fn the_redirect_gives_the_latest_version() {
        let tag = "https://github.com/Matthieu1999/deskfolds/releases/tag/v1.2.0";
        assert_eq!(read(tag, "1.0.0"), Check::Available("1.2.0".into()));
        assert_eq!(read(tag, "1.2.0"), Check::UpToDate);
        assert_eq!(read("https://github.com/Matthieu1999/deskfolds/releases", "1.0.0"), Check::NoRelease);
        assert_eq!(read("", "1.0.0"), Check::NoRelease);
    }

    #[test]
    #[ignore = "asks GitHub: cargo test -- --ignored"]
    fn github_answers_with_the_latest_release() {
        let (status, location) = latest_location().unwrap();
        assert_eq!(status, 302);
        assert!(location.contains("/releases/tag/v"), "{location}");
        println!("{location} -> {:?}", check().unwrap());
    }
}
