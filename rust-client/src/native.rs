use clipbridge::{Board, Error, Transport, endpoint::Endpoint, safe_local_text};
use std::{
    ffi::c_void,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    slice, thread,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::*,
    Networking::WinHttp::*,
    Security::Cryptography::*,
    System::{DataExchange::*, Memory::*},
};
use zeroize::{Zeroize, Zeroizing};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn dpapi(bytes: &mut [u8], protect: bool) -> io::Result<Zeroizing<Vec<u8>>> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: bytes.len() as u32,
            pbData: bytes.as_mut_ptr(),
        };
        let mut out = std::mem::zeroed();
        let ok = if protect {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if out.pbData.is_null() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let buffer = slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let result = Zeroizing::new(buffer.to_vec());
        buffer.zeroize();
        LocalFree(out.pbData.cast());
        Ok(result)
    }
}

pub fn session() -> io::Result<(File, PathBuf)> {
    let home = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?)
        .join("ClipBridge");
    if !home.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    fs::create_dir_all(&home)?;
    // Keep the lease global, including during first-run configuration.
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(home.join("session.lock"))?;
    Ok((lock, home))
}

pub fn identity(profile: &Path) -> io::Result<Zeroizing<String>> {
    fs::create_dir_all(profile)?;
    let file = profile.join("device.dpapi");
    if !file.try_exists()? {
        let mut raw = Zeroizing::new([0; 32]);
        if unsafe {
            BCryptGenRandom(
                null_mut(),
                raw.as_mut_ptr(),
                32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        } != 0
        {
            return Err(io::Error::other("random"));
        }
        let protected = dpapi(&mut raw[..], true)?;
        let mut out = File::create_new(&file)?;
        out.write_all(&protected)?;
        out.sync_all()?;
    }
    if !(1..=16384).contains(&file.metadata()?.len()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let raw = dpapi(&mut fs::read(file)?, false)?;
    if raw.len() != 32 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    use std::fmt::Write;
    let mut auth = Zeroizing::new(String::with_capacity(64));
    for b in raw.iter() {
        write!(&mut auth, "{b:02x}").unwrap()
    }
    Ok(auth)
}

struct Handle(*mut c_void);
impl Handle {
    fn new(p: *mut c_void) -> Result<Self, Error> {
        if p.is_null() {
            Err(Error::Offline)
        } else {
            Ok(Self(p))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}
#[derive(Clone)]
pub struct Https(pub Endpoint, pub std::sync::Arc<Zeroizing<String>>);
impl Transport for Https {
    fn request(&self, route: &str, body: &[u8]) -> Result<Vec<u8>, Error> {
        Self::send(&self.0, route, body, Some(self.1.as_str()))
    }
}

impl Https {
    pub fn enroll(server: &Endpoint, home: &Path, secret: &str) -> Result<(), Error> {
        Self::health(server)?;
        let key = identity(&server.profile(home)).map_err(|_| Error::Blocked)?;
        let api = Self(server.clone(), std::sync::Arc::new(key));
        // The setup parser permits only base64url characters.
        let body = Zeroizing::new(format!(r#"{{"link":"{secret}"}}"#));
        match api.request("pair/connect", body.as_bytes()) {
            Ok(bytes) if serde_json::from_slice::<serde_json::Value>(&bytes)
                .is_ok_and(|v| v["registered"] == true) => Ok(()),
            Ok(_) => Err(Error::Invalid),
            Err(e @ (Error::Auth | Error::Offline)) => {
                // A reply may be lost after the service committed this identity.
                api.post::<clipbridge::desktop::PairStatus>("pair/status", serde_json::json!({}))
                    .map(|_| ()).map_err(|_| e)
            }
            Err(e) => Err(e),
        }
    }

    pub fn health(server: &Endpoint) -> Result<(), Error> {
        server.verify_health(&Self::send(server, "health", &[], None)?)
    }

    fn send(
        server: &Endpoint,
        route: &str,
        body: &[u8],
        auth: Option<&str>,
    ) -> Result<Vec<u8>, Error> {
        fn check(ok: i32) -> Result<(), Error> {
            if ok == 0 { Err(Error::Offline) } else { Ok(()) }
        }
        unsafe {
            let session = Handle::new(WinHttpOpen(
                wide(concat!("ClipBridge/", env!("CARGO_PKG_VERSION"))).as_ptr(),
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                null(),
                null(),
                0,
            ))?;
            check(WinHttpSetTimeouts(
                session.0,
                5000,
                5000,
                5000,
                if route == "v3/wait" { 26000 } else { 6000 },
            ))?;
            let connect = Handle::new(WinHttpConnect(
                session.0,
                wide(server.host()).as_ptr(),
                server.port(),
                0,
            ))?;
            let req = Handle::new(WinHttpOpenRequest(
                connect.0,
                wide("POST").as_ptr(),
                wide(&format!("/pilot/{route}")).as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE,
            ))?;
            let flags = WINHTTP_DISABLE_COOKIES
                | WINHTTP_DISABLE_REDIRECTS
                | WINHTTP_DISABLE_AUTHENTICATION;
            check(WinHttpSetOption(
                req.0,
                WINHTTP_OPTION_DISABLE_FEATURE,
                (&flags as *const u32).cast(),
                4,
            ))?;
            let headers = Zeroizing::new(auth.map_or_else(String::new, |key| {
                format!("Content-Type: application/json\r\nAuthorization: Bearer {key}\r\n")
            }));
            let header = Zeroizing::new(wide(&headers));
            let size = body.len() as u32;
            check(WinHttpSendRequest(
                req.0,
                if headers.is_empty() {
                    null()
                } else {
                    header.as_ptr()
                },
                (header.len() - 1) as u32,
                if body.is_empty() {
                    null()
                } else {
                    body.as_ptr().cast()
                },
                size,
                size,
                0,
            ))?;
            check(WinHttpReceiveResponse(req.0, null_mut()))?;
            let mut status = 0u32;
            check(WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&mut status as *mut u32).cast(),
                &mut 4,
                null_mut(),
            ))?;
            match status {
                200 => (),
                202 if route == "pair/status" => return Err(Error::PendingApproval),
                401 | 403 => return Err(Error::Auth),
                429 => return Err(Error::Limited),
                400 | 404 if matches!(route, "pair/status" | "health") => {
                    return Err(Error::Upgrade);
                }
                400 | 404 if matches!(route, "v3/state" | "v3/wait" | "v3/boundary") => {
                    return Err(Error::Upgrade);
                }
                413 => return Err(Error::Blocked),
                400 | 409 => return Err(Error::Stale),
                _ => return Err(Error::Offline),
            }
            let mut reply = Vec::new();
            let mut block = [0u8; 4096];
            loop {
                let mut read = 0;
                check(WinHttpReadData(
                    req.0,
                    block.as_mut_ptr().cast(),
                    block.len() as u32,
                    &mut read,
                ))?;
                if read == 0 {
                    return Ok(reply);
                }
                if reply.len() + read as usize > clipbridge::MAX_UPLOAD_BYTES + 4096 {
                    return Err(Error::Invalid);
                }
                reply.extend_from_slice(&block[..read as usize]);
            }
        }
    }
}

pub fn clipboard_link(hwnd: HWND) -> Option<(Endpoint, Zeroizing<String>)> {
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return None;
        }
        let _open = Open;
        let raw = GetClipboardData(TEXT);
        if raw.is_null() {
            return None;
        }
        let words = (GlobalSize(raw) / 2).min(340);
        let p = GlobalLock(raw).cast::<u16>();
        if p.is_null() {
            return None;
        }
        let data = slice::from_raw_parts(p, words);
        let value = data.iter().position(|c| *c == 0)
            .and_then(|end| String::from_utf16(&data[..end]).ok())
            .map(Zeroizing::new);
        GlobalUnlock(raw);
        Endpoint::from_link(&value?)
    }
}

struct Open;
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}
struct Memory(HGLOBAL);
impl Memory {
    fn alloc(words: &[u16]) -> Result<Self, Error> {
        unsafe {
            let size = std::mem::size_of_val(words);
            let raw = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size);
            if raw.is_null() {
                return Err(Error::Busy);
            }
            let mem = Self(raw);
            let p = GlobalLock(raw).cast::<u16>();
            if p.is_null() {
                return Err(Error::Busy);
            }
            p.copy_from_nonoverlapping(words.as_ptr(), words.len());
            GlobalUnlock(raw);
            Ok(mem)
        }
    }
    fn give(self, kind: u32) -> Result<(), Error> {
        if unsafe { SetClipboardData(kind, self.0) }.is_null() {
            return Err(Error::Busy);
        }
        std::mem::forget(self);
        Ok(())
    }
}
impl Drop for Memory {
    fn drop(&mut self) {
        unsafe {
            GlobalFree(self.0);
        }
    }
}

pub struct Clipboard<'a> {
    pub hwnd: isize,
    pub credential: &'a str,
}
const TEXT: u32 = 13; // CF_UNICODETEXT
impl Clipboard<'_> {
    fn open(&self, seq: u32) -> Result<Open, Error> {
        for _ in 0..10 {
            if unsafe { OpenClipboard(self.hwnd as HWND) } != 0 {
                let lock = Open;
                if seq == 0 || self.sequence() != seq {
                    return Err(Error::Changed);
                }
                return Ok(lock);
            }
            thread::sleep(Duration::from_millis(15));
        }
        Err(Error::Busy)
    }
    fn formats() -> Result<[u32; 4], Error> {
        let ids = [
            "ExcludeClipboardContentFromMonitorProcessing",
            "CanIncludeInClipboardHistory",
            "CanUploadToCloudClipboard",
            "ClipBridge.LocalOnly",
        ]
        .map(|name| unsafe { RegisterClipboardFormatW(wide(name).as_ptr()) });
        if ids.contains(&0) {
            Err(Error::Blocked)
        } else {
            Ok(ids)
        }
    }
}
impl Board for Clipboard<'_> {
    fn sequence(&self) -> u32 {
        unsafe { GetClipboardSequenceNumber() }
    }
    fn read(&self, seq: u32) -> Result<String, Error> {
        let _lock = self.open(seq)?;
        let formats = Self::formats()?;
        unsafe {
            // Treat any privacy hint as a veto, including malformed/delayed data.
            if formats
                .iter()
                .any(|id| IsClipboardFormatAvailable(*id) != 0)
                || [2, 8, 15, 17]
                    .iter()
                    .any(|id| IsClipboardFormatAvailable(*id) != 0)
                || IsClipboardFormatAvailable(TEXT) == 0
            {
                return Err(Error::Blocked);
            }
            let raw = GetClipboardData(TEXT);
            if raw.is_null() {
                return Err(Error::Busy);
            }
            let words = (GlobalSize(raw) / 2).min(clipbridge::MAX_UPLOAD_BYTES + 1);
            let p = GlobalLock(raw).cast::<u16>();
            if p.is_null() {
                return Err(Error::Busy);
            }
            let data = slice::from_raw_parts(p, words);
            let value = data
                .iter()
                .position(|c| *c == 0)
                .and_then(|end| String::from_utf16(&data[..end]).ok());
            GlobalUnlock(raw);
            value.filter(|s| safe_local_text(s, self.credential)).ok_or(Error::Blocked)
        }
    }
    fn write(&self, seq: u32, text: &str) -> Result<u32, Error> {
        self.write_local(seq, text, false)
    }
}

impl Clipboard<'_> {
    pub fn write_local(&self, seq: u32, text: &str, recall: bool) -> Result<u32, Error> {
        let formats = Self::formats()?;
        let value = Memory::alloc(&wide(text))?;
        let markers = [
            Memory::alloc(&[1, 0])?,
            Memory::alloc(&[0, 0])?,
            Memory::alloc(&[0, 0])?,
            Memory::alloc(&[1, 0])?,
        ];
        let _lock = self.open(seq)?;
        if !recall && crate::ui::PAUSED.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(Error::Changed);
        }
        if unsafe { EmptyClipboard() } == 0 {
            return Err(Error::Busy);
        }
        for (marker, kind) in markers.into_iter().zip(formats) {
            marker.give(kind)?;
        }
        value.give(TEXT)?;
        Ok(self.sequence())
    }
}
