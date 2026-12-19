#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
mod native;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod worker;

#[cfg(not(windows))]
fn main() {
    eprintln!("剪桥客户端适用于 Windows 10/11 x64。");
}

#[cfg(windows)]
fn main() {
    use native::wide;
    use std::{ptr::null_mut, sync::Arc};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    std::panic::set_hook(Box::new(|_| {}));
    let Ok((_lease, key)) = native::identity() else {
        unsafe {
            MessageBoxW(
                null_mut(),
                wide("请确认剪桥（含旧版）已退出，当前账户可读取原有设备授权。").as_ptr(),
                wide("剪桥 · 无法启动").as_ptr(),
                MB_OK | MB_ICONWARNING,
            );
        }
        return;
    };
    let id = clipbridge::fingerprint(&key);
    ui::run(id, move |hwnd, rx, tx, wake| {
        std::thread::spawn(move || worker::run(hwnd, native::Https(Arc::new(key)), rx, tx, wake));
    });
}
