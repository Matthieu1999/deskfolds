//! Updating deskfolds from its GitHub releases. Nothing here runs on its own:
//! only the button in Settings > About & advanced calls it. deskfolds is one
//! file, so updating replaces that file and starts it again.

use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DISABLE_FEATURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption,
};
use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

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

/// Downloads deskfolds.exe of this release, checks it against the SHA-256
/// published with it, and puts it in place of the running file. Windows lets
/// a running program be renamed, not replaced: the running file becomes
/// deskfolds.exe.old, removed at the next start. Same place and name, so
/// what deskfolds added to Windows keeps opening it.
pub fn install(version: &str) -> Result<(), String> {
    let url = format!("{REPO}/releases/download/v{version}/deskfolds.exe");
    let expected = published_sha256(&download(&format!("{url}.sha256"))?)?;
    let exe = download(&url)?;
    if sha256(&exe)? != expected {
        return Err("the download does not match its SHA-256 on GitHub".into());
    }
    let current = std::env::current_exe().map_err(|e| format!("cannot find deskfolds.exe: {e}"))?;
    let (new, old) = (with_suffix(&current, ".new"), with_suffix(&current, ".old"));
    let folder = current.parent().unwrap_or(&current).display().to_string();
    if let Err(e) = std::fs::write(&new, &exe) {
        let _ = std::fs::remove_file(&new);
        return Err(format!("cannot write in {folder}: {e}"));
    }
    if let Err(e) = std::fs::rename(&current, &old) {
        let _ = std::fs::remove_file(&new);
        return Err(format!("cannot rename deskfolds.exe in {folder}: {e}"));
    }
    if let Err(e) = std::fs::rename(&new, &current) {
        let _ = std::fs::rename(&old, &current);
        let _ = std::fs::remove_file(&new);
        return Err(format!("cannot put the new deskfolds.exe in {folder}: {e}"));
    }
    Ok(())
}

/// Removes the deskfolds.exe.old an update left. The version that just quit
/// may still be closing, so it tries again for a few seconds, on its own thread.
pub fn remove_old() {
    let Ok(old) = std::env::current_exe().map(|exe| with_suffix(&exe, ".old")) else { return };
    if !old.exists() {
        return;
    }
    std::thread::spawn(move || {
        for _ in 0..20 {
            if std::fs::remove_file(&old).is_ok() || !old.exists() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    });
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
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

/// A request to github.com through WinHTTP, which uses the system proxy and,
/// when `follow`, follows redirects (never from https to http), as downloads
/// need. Returns the status code, the Location header ("" if none) and the body.
fn request(verb: &str, path: &str, follow: bool) -> Result<(u32, String, Vec<u8>), String> {
    let fail = |step: &str| format!("network error ({step}): {}", std::io::Error::last_os_error());
    let agent = wide(&format!("deskfolds/{}", env!("CARGO_PKG_VERSION")));
    let (host, path, verb) = (wide("github.com"), wide(path), wide(verb));
    unsafe {
        let session = Handle(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0));
        let connect = Handle(WinHttpConnect(session.0, host.as_ptr(), 443, 0));
        let request = Handle(WinHttpOpenRequest(connect.0, verb.as_ptr(), path.as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE));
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
    fn the_latest_release_matches_its_sha256() {
        let (status, location, _) = request("HEAD", &format!("{REPO}/releases/latest"), false).unwrap();
        assert_eq!(status, 302);
        let (_, tag) = location.rsplit_once("/releases/tag/").expect("a release");
        let url = format!("{REPO}/releases/download/{tag}/deskfolds.exe");
        let expected = published_sha256(&download(&format!("{url}.sha256")).unwrap()).unwrap();
        let exe = download(&url).unwrap();
        assert_eq!(sha256(&exe).unwrap(), expected);
        println!("{tag}: {} bytes, sha256 {expected}", exe.len());
    }
}
