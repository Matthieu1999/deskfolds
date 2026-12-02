//! Updating deskfolds from its GitHub releases, as ShojiScreens and Corelume
//! do: nothing here runs on its own, only the button in Settings > About &
//! advanced calls it. Updating runs the release's installer, which closes
//! deskfolds, replaces it and starts it again, and only if the release key
//! built into deskfolds signed it.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DISABLE_FEATURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption,
};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALG_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptDestroyKey, BCryptHash,
    BCryptImportKeyPair, BCryptVerifySignature,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::util::wide;

const REPO: &str = "/Matthieu1999/deskfolds";

/// The public release key: the X and Y of a point on the P-256 curve, in hexadecimal.
/// `scripts/sign-release.ps1` signs installers with its private half, which stays with the owner.
const RELEASE_KEY: &str = include_str!("../installer/release-key.pub");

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

/// Downloads the installer of this release and its signature, checks the
/// signature against the release key, saves the installer in the temporary
/// folder and starts it, with its usual steps. It closes deskfolds itself
/// before updating it.
pub fn install(version: &str) -> Result<(), String> {
    let name = format!("deskfolds-Setup-{version}.exe");
    let url = format!("{REPO}/releases/download/v{version}/{name}");
    let signature = match request("GET", &format!("{url}.sig"), true)? {
        (200, _, body) => body,
        (404, _, _) => return Err("this version's installer is not signed: download it from GitHub by hand".into()),
        (status, _, _) => return Err(format!("the download answered with status {status}")),
    };
    let setup = download(&url)?;
    if !signed_by(&release_key()?, &setup, &signature)? {
        return Err("the installer is not signed with the deskfolds release key".into());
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

/// The key installers must be signed with. Debug builds only:
/// DESKFOLDS_UPDATE_KEY replaces it, to test updates with a throwaway key.
fn release_key() -> Result<Vec<u8>, String> {
    let test = if cfg!(debug_assertions) { std::env::var("DESKFOLDS_UPDATE_KEY").ok() } else { None };
    from_hex(test.as_deref().unwrap_or(RELEASE_KEY).trim())
        .filter(|key| key.len() == 64)
        .ok_or_else(|| "the release key built into deskfolds is not valid".into())
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.is_ascii() || !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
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

/// Whether `signature` is the ECDSA P-256 signature of the SHA-256 of `data` by `public_key`
/// (X then Y, 64 bytes). The signature is R then S, 64 bytes, as .NET and Windows write it.
fn signed_by(public_key: &[u8], data: &[u8], signature: &[u8]) -> Result<bool, String> {
    if public_key.len() != 64 || signature.len() != 64 {
        return Ok(false);
    }
    // A BCRYPT_ECCKEY_BLOB: the P-256 public key magic and the size of a coordinate, then X and Y.
    let mut blob = Vec::with_capacity(72);
    blob.extend_from_slice(&0x3153_4345u32.to_le_bytes());
    blob.extend_from_slice(&32u32.to_le_bytes());
    blob.extend_from_slice(public_key);
    let digest = sha256(data)?;
    unsafe {
        let mut key = null_mut();
        if BCryptImportKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, null_mut(), BCRYPT_ECCPUBLIC_BLOB, &mut key, blob.as_ptr(), 72, 0) < 0 {
            return Err("the release key built into deskfolds is not valid".into());
        }
        let valid = BCryptVerifySignature(key, null(), digest.as_ptr(), 32, signature.as_ptr(), 64, 0) == 0;
        BCryptDestroyKey(key);
        Ok(valid)
    }
}

fn sha256(bytes: &[u8]) -> Result<[u8; 32], String> {
    let mut digest = [0u8; 32];
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, null(), 0, bytes.as_ptr(), bytes.len() as u32, digest.as_mut_ptr(), 32) };
    if status < 0 {
        return Err("cannot compute the SHA-256 of the download".into());
    }
    Ok(digest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Security::Cryptography::BCRYPT_KEY_HANDLE;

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

    /// A key pair made by Windows, as the release key's private half would be.
    fn key_pair() -> (BCRYPT_KEY_HANDLE, Vec<u8>) {
        use windows_sys::Win32::Security::Cryptography::{BCryptExportKey, BCryptFinalizeKeyPair, BCryptGenerateKeyPair};
        unsafe {
            let mut key = null_mut();
            assert_eq!(BCryptGenerateKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, &mut key, 256, 0), 0);
            assert_eq!(BCryptFinalizeKeyPair(key, 0), 0);
            let (mut blob, mut len) = ([0u8; 72], 0u32);
            assert_eq!(BCryptExportKey(key, null_mut(), BCRYPT_ECCPUBLIC_BLOB, blob.as_mut_ptr(), 72, &mut len, 0), 0);
            assert_eq!(len, 72);
            (key, blob[8..].to_vec())
        }
    }

    fn sign(key: BCRYPT_KEY_HANDLE, data: &[u8]) -> Vec<u8> {
        use windows_sys::Win32::Security::Cryptography::BCryptSignHash;
        let (mut signature, mut len, digest) = ([0u8; 64], 0u32, sha256(data).unwrap());
        let status = unsafe { BCryptSignHash(key, null(), digest.as_ptr(), 32, signature.as_mut_ptr(), 64, &mut len, 0) };
        assert_eq!(status, 0);
        signature[..len as usize].to_vec()
    }

    #[test]
    fn installers_must_be_signed_with_the_release_key() {
        let (key, public) = key_pair();
        let (other, other_public) = key_pair();
        let installer = b"deskfolds-Setup-9.9.9.exe";
        let signature = sign(key, installer);
        assert_eq!(signed_by(&public, installer, &signature), Ok(true));
        assert_eq!(signed_by(&public, b"something else", &signature), Ok(false));
        assert_eq!(signed_by(&other_public, installer, &signature), Ok(false));
        assert_eq!(signed_by(&public, installer, &sign(other, installer)), Ok(false));
        assert_eq!(signed_by(&public, installer, &signature[..63]), Ok(false));
        unsafe {
            BCryptDestroyKey(key);
            BCryptDestroyKey(other);
        }
    }

    #[test]
    fn the_built_in_release_key_is_a_curve_point() {
        let key = from_hex(RELEASE_KEY.trim()).unwrap();
        assert_eq!(key.len(), 64);
        // Windows refuses a point that is not on the curve.
        assert!(signed_by(&key, b"", &[1; 64]).is_ok());
        assert_eq!(from_hex("0g"), None);
        assert_eq!(from_hex("abc"), None);
    }

    #[test]
    fn sha256_of_a_known_input() {
        let expected = from_hex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad").unwrap();
        assert_eq!(sha256(b"abc").unwrap().to_vec(), expected);
    }

    #[test]
    #[ignore = "asks GitHub: cargo test -- --ignored"]
    fn the_latest_installer_is_signed_with_the_release_key() {
        let (status, location, _) = request("HEAD", &format!("{REPO}/releases/latest"), false).unwrap();
        assert_eq!(status, 302);
        let (_, tag) = location.rsplit_once("/releases/tag/").expect("a release");
        let url = format!("{REPO}/releases/download/{tag}/deskfolds-Setup-{}.exe", tag.trim_start_matches('v'));
        let setup = download(&url).unwrap();
        let signature = download(&format!("{url}.sig")).unwrap();
        // The built-in key, never the debug override.
        assert_eq!(signed_by(&from_hex(RELEASE_KEY.trim()).unwrap(), &setup, &signature), Ok(true));
        println!("{tag}: {} bytes, signed with the release key", setup.len());
    }
}
