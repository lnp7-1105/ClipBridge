#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
mod native;
#[cfg(windows)]
mod setup;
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
    use clipbridge::endpoint::Endpoint;
    use native::wide;
    use std::{ptr::null_mut, sync::Arc};
    use windows_sys::Win32::UI::{HiDpi::*, WindowsAndMessaging::*};
    std::panic::set_hook(Box::new(|_| {}));
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let warn = |body: &str| unsafe {
        MessageBoxW(
            null_mut(),
            wide(body).as_ptr(),
            wide("剪桥 · 无法启动").as_ptr(),
            MB_OK | MB_ICONWARNING,
        );
    };
    let Ok((_lease, home)) = native::session() else {
        warn("请确认剪桥（含旧版）已退出，当前账户可写入本机用户目录。");
        return;
    };
    let server = match Endpoint::load(&home) {
        Ok(Some(server)) => server,
        Ok(None) => {
            let Some(server) = setup::configure(null_mut(), &home, None) else {
                return;
            };
            server
        }
        Err(_) => {
            warn("无法读取服务器地址，请检查本机用户目录权限。");
            return;
        }
    };
    let Ok(key) = native::identity(&server.profile(&home)) else {
        warn("无法读取或创建设备授权，请检查当前 Windows 账户和该服务器的身份文件。");
        return;
    };
    let id = clipbridge::fingerprint(&key);
    let api = native::Https(server.clone(), Arc::new(key));
    ui::run(home, server, id, move |hwnd, rx, tx, wake, copy_queued| {
        std::thread::spawn(move || worker::run(hwnd, api, rx, tx, wake, copy_queued));
    });
}
