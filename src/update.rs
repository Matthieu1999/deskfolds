//! Updating deskfolds from its GitHub releases, as ShojiScreens and Corelume
//! do: nothing here runs on its own, only the button in Settings > About &
//! advanced calls it. Updating runs the release's installer, which closes
//! deskfolds, replaces it and starts it again.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DISABLE_FEATURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption,
};
use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::util::wide;

const REPO: &str = "/Matthieu1999/deskfolds";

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
    let (status, location, _) = request("HEAD", &format!("{REPO}/releases/latest"), false)?;
    match status {
        301 | 302 | 303 | 307 | 308 => Ok(read(&location, env!("CARGO_PKG_VERSION"))),
        404 => Ok(Check::NoRelease),
        _ => Err(format!("GitHub answered with status {status}")),
    }
}

/// Downloads the installer of this release, checks it against the SHA-256
/// published with it, saves it in the temporary folder and starts it, with
/// its usual steps. It closes deskfolds itself before updating it.
pub fn install(version: &str) -> Result<(), String> {
    let name = format!("deskfolds-Setup-{version}.exe");
    let url = format!("{REPO}/releases/download/v{version}/{name}");
    let expected = published_sha256(&download(&format!("{url}.sha256"))?)?;
    let setup = download(&url)?;
    if sha256(&setup)? != expected {
        return Err("the installer does not match its SHA-256 on GitHub".into());
    }
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, setup).map_err(|e| format!("cannot save the installer: {e}"))?;
    let (verb, file) = (wide("open"), wide(&path.to_string_lossy()));
    let result = unsafe { ShellExecuteW(null_mut(), verb.as_ptr(), file.as_ptr(), null(), null(), SW_SHOWNORMAL) };
    // ShellExecute reports success with a value above 32.
    if result as isize > 32 { Ok(()) } else { Err("cannot start the installer".into()) }
}

fn download(path: &str) -> Result<Vec<u8>, String> {
    let (status, _, body) = request("GET", path, true)?;
    if status != 200 {
        return Err(format!("the download answered with status {status}"));
    }
    Ok(body)
}

/// The `.sha256` file of a release: the hash in hex, then the file name.
fn published_sha256(file: &[u8]) -> Result<String, String> {
    let text = String::from_utf8_lossy(file);
    let hash = text.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
    if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(hash)
    } else {
        Err("the SHA-256 published on GitHub cannot be read".into())
    }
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

/// Debug builds only: DESKFOLDS_UPDATE_SERVER (`127.0.0.1:8765`) replaces
/// https://github.com with that plain-http server, to test updates locally.
/// Never in a release, where any program could set it.
fn server() -> (String, u16, bool) {
    if cfg!(debug_assertions)
        && let Ok(server) = std::env::var("DESKFOLDS_UPDATE_SERVER")
        && let Some((host, port)) = server.rsplit_once(':')
        && let Ok(port) = port.parse()
    {
        return (host.into(), port, false);
    }
    ("github.com".into(), 443, true)
}

/// A request to github.com through WinHTTP, which uses the system proxy and,
/// when `follow`, follows redirects (never from https to http), as downloads
/// need. Returns the status code, the Location header ("" if none) and the body.
fn request(verb: &str, path: &str, follow: bool) -> Result<(u32, String, Vec<u8>), String> {
    let fail = |step: &str| format!("network error ({step}): {}", std::io::Error::last_os_error());
    let agent = wide(&format!("deskfolds/{}", env!("CARGO_PKG_VERSION")));
    let (host, port, secure) = server();
    let (host, path, verb) = (wide(&host), wide(path), wide(verb));
    let flags = if secure { WINHTTP_FLAG_SECURE } else { 0 };
    unsafe {
        let session = Handle(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0));
        let connect = Handle(WinHttpConnect(session.0, host.as_ptr(), port, 0));
        let request = Handle(WinHttpOpenRequest(connect.0, verb.as_ptr(), path.as_ptr(), null(), null(), null(), flags));
        if session.0.is_null() || connect.0.is_null() || request.0.is_null() {
            return Err(fail("open"));
        }
        let off = WINHTTP_DISABLE_REDIRECTS;
        if !follow && WinHttpSetOption(request.0, WINHTTP_OPTION_DISABLE_FEATURE, (&raw const off).cast(), 4) == 0 {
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
        let (mut body, mut chunk) = (Vec::new(), vec![0u8; 64 * 1024]);
        loop {
            let mut read = 0u32;
            if WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut read) == 0 {
                return Err(fail("read"));
            }
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
        }
        Ok((status, location, body))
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

fn sha256(bytes: &[u8]) -> Result<String, String> {
    let mut digest = [0u8; 32];
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, null(), 0, bytes.as_ptr(), bytes.len() as u32, digest.as_mut_ptr(), 32) };
    if status < 0 {
        return Err("cannot compute the SHA-256 of the download".into());
    }
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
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
    fn the_published_sha256_is_read() {
        let hash = "c351ca3335ddfd44f3a97d6bc6b8b7e793b5f918dcdd9a0964149e0e15043ae9";
        assert_eq!(published_sha256(format!("{}  deskfolds.exe\n", hash.to_uppercase()).as_bytes()).unwrap(), hash);
        assert!(published_sha256(b"<html>Not Found</html>").is_err());
        assert!(published_sha256(b"").is_err());
    }

    #[test]
    fn sha256_of_a_known_input() {
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    #[ignore = "asks GitHub: cargo test -- --ignored"]
    fn the_latest_installer_matches_its_sha256() {
        let (status, location, _) = request("HEAD", &format!("{REPO}/releases/latest"), false).unwrap();
        assert_eq!(status, 302);
        let (_, tag) = location.rsplit_once("/releases/tag/").expect("a release");
        let url = format!("{REPO}/releases/download/{tag}/deskfolds-Setup-{}.exe", tag.trim_start_matches('v'));
        let expected = published_sha256(&download(&format!("{url}.sha256")).unwrap()).unwrap();
        let setup = download(&url).unwrap();
        assert_eq!(sha256(&setup).unwrap(), expected);
        println!("{tag}: {} bytes, sha256 {expected}", setup.len());
    }
}
