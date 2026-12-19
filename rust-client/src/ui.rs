//! Win32 window and tray. Clipboard reads and network requests run off the UI thread.
use std::sync::atomic::{AtomicBool, Ordering};
pub static PAUSED: AtomicBool = AtomicBool::new(true);
pub enum Command {
    Copy(u32),
    Pause(bool),
    Swap(u32),
    Send(u32),
    Pull(u32),
    Pair,
    Revoke,
    Wake(Result<clipbridge::State, clipbridge::Error>),
}

#[derive(Clone)]
pub enum Notice {
    Status(String),
    Connection(String),
    Invite {
        ticket: String,
        pin: String,
        seconds: u32,
    },
}

mod win32 {
    use super::*;
    use qrcode::QrCode;
    use std::{
        fs,
        mem::{size_of, zeroed},
        path::PathBuf,
        ptr::{null, null_mut},
        sync::mpsc::{self, Receiver, Sender},
    };
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::{DataExchange::*, LibraryLoader::GetModuleHandleW, Registry::*},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    };
    const fn rgb(r: u32, g: u32, b: u32) -> u32 {
        r | (g << 8) | (b << 16)
    }
    const WM_TRAY: u32 = WM_APP + 1;
    const WM_NOTICE: u32 = WM_APP + 42;
    const TRAY_ID: u32 = 7;
    const HOTKEY_SWAP: usize = 21;
    const HOTKEY_SEND: usize = 22;
    const HOTKEY_PULL: usize = 23;
    const MENU_SHOW: u32 = 100;
    const MENU_PAUSE: u32 = 101;
    const MENU_PAIR: u32 = 102;
    const MENU_REVOKE: u32 = 103;
    const MENU_EXPORT: u32 = 104;
    const MENU_AUTOSTART: u32 = 105;
    const MENU_EXIT: u32 = 106;

    struct State {
        command_tx: Sender<Command>,
        notice_rx: Receiver<Notice>,
        fingerprint: String,
        paused: bool,
        autostart: bool,
        status: String,
        connection: String,
        taskbar: u32,
        invite: Option<InviteView>,
    }

    struct InviteView {
        pin: String,
        url: String,
        until: std::time::Instant,
    }

    pub fn run<F>(fingerprint: String, start: F)
    where
        F: FnOnce(isize, Receiver<Command>, Sender<Notice>, Sender<Command>) + Send + 'static,
    {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let (command_tx, command_rx) = mpsc::channel();
        let (worker_notice_tx, ui_notice_rx) = mpsc::channel();
        let paused=state_flag("Paused").unwrap_or_else(||{
          let paused=message_box(null_mut(),"将自动上传新复制的普通短文本，并用手机新消息更新剪贴板。中转可读正文，五分钟有效。规则不能识别所有隐私内容。手动发送会提交当前短文本。\n\n启用自动同步？选择“否”将暂停。","剪桥 · 隐私说明",MB_YESNO|MB_ICONINFORMATION)!=IDYES;
          if !write_dword("Paused",paused as u32){return true}
          paused
        });
        let autostart = state_flag("AutoStart").unwrap_or(true);
        if !set_autostart(autostart) {
            message_box(
                null_mut(),
                "登录自启设置失败，请检查注册表权限。",
                "剪桥",
                MB_OK | MB_ICONWARNING,
            );
        }
        PAUSED.store(paused, Ordering::SeqCst);
        let _ = command_tx.send(Command::Pause(paused));
        let mut state = Box::new(State {
            command_tx,
            notice_rx: ui_notice_rx,
            fingerprint,
            paused,
            autostart,
            status: "正在启动".to_string(),
            connection: "连接状态未知".to_string(),
            taskbar: unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) },
            invite: None,
        });
        unsafe {
            let instance = GetModuleHandleW(null());
            let class_name = wide("ClipBridge.NativeWindow");
            let wnd = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                hIcon: LoadIconW(null_mut(), IDI_APPLICATION),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                lpszClassName: class_name.as_ptr(),
                ..zeroed()
            };
            RegisterClassW(&wnd);
            let scale = GetDpiForSystem().max(96) as i32;
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                wide("剪桥 · ClipBridge").as_ptr(),
                WS_OVERLAPPED | WS_CAPTION | WS_MINIMIZEBOX | WS_SYSMENU,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                560 * scale / 96,
                476 * scale / 96,
                null_mut(),
                null_mut(),
                instance,
                (&mut *state as *mut State).cast(),
            );
            if hwnd.is_null() {
                message_box(null_mut(), "窗口创建失败。", "剪桥", MB_OK);
                return;
            }
            if AddClipboardFormatListener(hwnd) == 0 {
                message_box(
                    hwnd,
                    "系统剪贴板监听不可用，请退出再试。",
                    "剪桥",
                    MB_OK | MB_ICONERROR,
                );
                return;
            }
            let tray = add_tray(hwnd);
            register_hotkeys(hwnd);
            start(
                hwnd as isize,
                command_rx,
                worker_notice_tx,
                state.command_tx.clone(),
            );
            if !tray || !std::env::args_os().any(|a| a == "--tray") {
                ShowWindow(hwnd, SW_SHOW);
            }
            let mut msg: MSG = zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            RemoveClipboardFormatListener(hwnd);
            remove_tray(hwnd);
            unregister_hotkeys(hwnd);
        }
    }

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe {
            if message == WM_NCCREATE {
                let create = &*(lparam as *const CREATESTRUCTW);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            }
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
            if ptr.is_null() {
                return DefWindowProcW(hwnd, message, wparam, lparam);
            }
            if message != 0 && message == (*ptr).taskbar {
                add_tray(hwnd);
                return 0;
            }
            // Minimize borrows across APIs dispatching nested window messages.
            match message {
                WM_CREATE => 0,
                WM_TIMER if wparam == 1 => {
                    if (*ptr)
                        .invite
                        .as_ref()
                        .is_some_and(|i| i.until <= std::time::Instant::now())
                    {
                        (*ptr).invite = None;
                        KillTimer(hwnd, 1);
                        InvalidateRect(hwnd, null(), 0);
                    }
                    0
                }
                WM_NOTICE => {
                    drain_notices(hwnd, &mut *ptr);
                    0
                }
                WM_CLIPBOARDUPDATE => {
                    if !(*ptr).paused {
                        let _ = (*ptr)
                            .command_tx
                            .send(Command::Copy(GetClipboardSequenceNumber()));
                    }
                    0
                }
                WM_HOTKEY if !(*ptr).paused => {
                    let id = match wparam {
                        HOTKEY_SWAP => 107,
                        HOTKEY_SEND => 108,
                        HOTKEY_PULL => 109,
                        _ => return 0,
                    };
                    handle_menu(hwnd, ptr, id);
                    0
                }
                WM_COMMAND => {
                    handle_menu(hwnd, ptr, (wparam & 65535) as u32);
                    0
                }
                WM_SIZE if wparam as u32 == SIZE_MINIMIZED => {
                    ShowWindow(hwnd, SW_HIDE);
                    0
                }
                WM_CLOSE => {
                    ShowWindow(hwnd, SW_HIDE);
                    0
                }
                WM_TRAY => {
                    match lparam as u32 {
                        WM_LBUTTONDBLCLK => handle_menu(hwnd, ptr, MENU_SHOW),
                        WM_RBUTTONUP | WM_CONTEXTMENU => {
                            show_tray_menu(hwnd, (*ptr).paused, (*ptr).autostart)
                        }
                        _ => {}
                    }
                    0
                }
                WM_DPICHANGED => {
                    let r = &*(lparam as *const RECT);
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    0
                }
                WM_PAINT => {
                    paint(hwnd, &*ptr);
                    0
                }
                WM_DESTROY => {
                    PostQuitMessage(0);
                    0
                }
                _ => DefWindowProcW(hwnd, message, wparam, lparam),
            }
        }
    }

    fn drain_notices(hwnd: HWND, state: &mut State) {
        let mut changed = false;
        for notice in state.notice_rx.try_iter() {
            changed = true;
            match notice {
                Notice::Status(s) => state.status = s,
                Notice::Connection(s) => state.connection = s,
                Notice::Invite {
                    ticket,
                    pin,
                    seconds,
                } => {
                    let url = format!("https://cb.381617.xyz:8443/pilot/pair#{ticket}");
                    state.invite = Some(InviteView {
                        pin,
                        url,
                        until: std::time::Instant::now()
                            + std::time::Duration::from_secs(seconds.max(1) as u64),
                    });
                }
            }
        }
        if changed {
            unsafe {
                if state.invite.is_some() {
                    SetTimer(hwnd, 1, 1000, None);
                }
                InvalidateRect(hwnd, null(), 0);
            }
        }
    }

    fn handle_menu(hwnd: HWND, ptr: *mut State, id: u32) {
        unsafe {
            match id {
                MENU_SHOW => {
                    ShowWindow(hwnd, SW_RESTORE);
                    SetForegroundWindow(hwnd);
                }
                MENU_PAUSE => {
                    let paused = !(*ptr).paused;
                    PAUSED.store(paused, Ordering::SeqCst);
                    (*ptr).paused = paused;
                    let _ = (*ptr).command_tx.send(Command::Pause(paused));
                    if !write_dword("Paused", paused as u32) {
                        message_box(
                            hwnd,
                            "同步状态只在本次运行生效。",
                            "剪桥",
                            MB_OK | MB_ICONWARNING,
                        );
                    }
                }
                MENU_PAIR => {
                    (*ptr).invite = None;
                    let _ = (*ptr).command_tx.send(Command::Pair);
                    handle_menu(hwnd, ptr, MENU_SHOW);
                }
                MENU_REVOKE => {
                    if message_box(
                        hwnd,
                        "撤销后当前手机和待用二维码都将失效。继续吗？",
                        "剪桥",
                        MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
                    ) == IDYES
                    {
                        (*ptr).invite = None;
                        let _ = (*ptr).command_tx.send(Command::Revoke);
                    }
                }
                MENU_EXPORT => export_fingerprint(hwnd, &(*ptr).fingerprint.clone()),
                MENU_AUTOSTART => {
                    let next = !(*ptr).autostart;
                    if set_autostart(next) && write_dword("AutoStart", next as u32) {
                        (*ptr).autostart = next
                    } else {
                        set_autostart(!next);
                        message_box(
                            hwnd,
                            "登录自启设置失败，请检查注册表权限。",
                            "剪桥",
                            MB_OK | MB_ICONWARNING,
                        );
                    }
                }
                MENU_EXIT => {
                    PAUSED.store(true, Ordering::SeqCst);
                    DestroyWindow(hwnd);
                    return;
                }
                107..=109 if !(*ptr).paused => {
                    let seq = GetClipboardSequenceNumber();
                    let _ = (*ptr).command_tx.send(match id {
                        107 => Command::Swap(seq),
                        108 => Command::Send(seq),
                        _ => Command::Pull(seq),
                    });
                }
                _ => {}
            }
            InvalidateRect(hwnd, null(), 0);
        }
    }
    fn show_tray_menu(hwnd: HWND, paused: bool, autostart: bool) {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            AppendMenuW(
                menu,
                MF_STRING,
                MENU_SHOW as usize,
                wide("打开剪桥").as_ptr(),
            );
            AppendMenuW(
                menu,
                MF_STRING,
                MENU_PAUSE as usize,
                wide(if paused {
                    "恢复同步"
                } else {
                    "暂停同步"
                })
                .as_ptr(),
            );
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(
                menu,
                MF_STRING,
                MENU_PAIR as usize,
                wide("显示配对二维码和 PIN").as_ptr(),
            );
            AppendMenuW(
                menu,
                MF_STRING,
                MENU_REVOKE as usize,
                wide("撤销配对").as_ptr(),
            );
            AppendMenuW(
                menu,
                MF_STRING,
                MENU_EXPORT as usize,
                wide("导出本机指纹").as_ptr(),
            );
            AppendMenuW(
                menu,
                MF_STRING,
                MENU_AUTOSTART as usize,
                wide(if autostart {
                    "关闭开机自启"
                } else {
                    "开启开机自启"
                })
                .as_ptr(),
            );
            if !paused {
                for (id, text) in [(107, "双向交换"), (108, "仅发送"), (109, "仅接收")] {
                    AppendMenuW(menu, MF_STRING, id, wide(text).as_ptr());
                }
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, MENU_EXIT as usize, wide("退出").as_ptr());
            let mut point = POINT { x: 0, y: 0 };
            GetCursorPos(&mut point);
            SetForegroundWindow(hwnd);
            TrackPopupMenu(menu, TPM_RIGHTBUTTON, point.x, point.y, 0, hwnd, null());
            DestroyMenu(menu);
        }
    }

    fn paint(hwnd: HWND, state: &State) {
        unsafe {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            let px = |n: i32| n * dpi / 96;
            let mut client: RECT = zeroed();
            GetClientRect(hwnd, &mut client);
            let bg = CreateSolidBrush(rgb(248, 251, 250));
            FillRect(dc, &client, bg);
            DeleteObject(bg);
            SetBkMode(dc, TRANSPARENT as i32);
            let ink = rgb(16, 50, 52);
            let muted = rgb(67, 94, 98);
            let teal = rgb(0, 110, 98);
            let label = |x, y, w, h, size, color, text: &str| {
                let font = CreateFontW(
                    -px(size),
                    0,
                    0,
                    0,
                    if size > 18 { 600 } else { 400 },
                    0,
                    0,
                    0,
                    1,
                    0,
                    0,
                    5,
                    0,
                    wide("Microsoft YaHei UI").as_ptr(),
                );
                let old = SelectObject(dc, font);
                SetTextColor(dc, color);
                let mut r = RECT {
                    left: px(x),
                    top: px(y),
                    right: px(x + w),
                    bottom: px(y + h),
                };
                DrawTextW(
                    dc,
                    wide(text).as_ptr(),
                    -1,
                    &mut r,
                    DT_LEFT | DT_WORDBREAK | DT_NOPREFIX,
                );
                SelectObject(dc, old);
                DeleteObject(font);
            };
            label(26, 20, 350, 46, 28, ink, "剪桥  ·  ClipBridge");
            label(
                422,
                29,
                110,
                32,
                16,
                teal,
                if state.paused {
                    "已暂停"
                } else {
                    "自动同步"
                },
            );
            label(28, 78, 490, 32, 18, teal, &state.connection);
            label(28, 116, 490, 59, 16, ink, &state.status);
            if let Some(i) = &state.invite {
                draw_qr(dc, px(28), px(178), px(228), &i.url);
                label(282, 192, 230, 34, 17, ink, "用 iPhone 相机扫码");
                label(282, 242, 230, 50, 28, teal, &i.pin);
                label(
                    282,
                    308,
                    225,
                    80,
                    15,
                    muted,
                    "核对域名与确认码。二维码短时有效，请勿截图或分享。",
                );
            } else {
                label(28, 194, 480, 40, 20, ink, "备用操作");
                for (i, t) in [
                    "Ctrl + Alt + Space      双向交换",
                    "Ctrl + Alt + X             仅发送",
                    "Ctrl + Alt + C             仅接收",
                ]
                .iter()
                .enumerate()
                {
                    label(28, 238 + 34 * i as i32, 480, 32, 16, muted, t);
                }
                label(
                    28,
                    368,
                    490,
                    60,
                    15,
                    teal,
                    "右键托盘图标管理配对、暂停同步或关闭登录自启。",
                );
            }
            EndPaint(hwnd, &ps);
        }
    }
    fn draw_qr(dc: HDC, left: i32, top: i32, side: i32, url: &str) {
        unsafe {
            let Ok(code) = QrCode::new(url.as_bytes()) else {
                return;
            };
            let width = code.width() as i32;
            let scale = (side / (width + 8)).max(1);
            let actual = scale * (width + 8);
            let white = CreateSolidBrush(rgb(255, 255, 255));
            let black = CreateSolidBrush(rgb(20, 35, 35));
            let bg = RECT {
                left,
                top,
                right: left + actual,
                bottom: top + actual,
            };
            FillRect(dc, &bg, white);
            let left = left + 4 * scale;
            let top = top + 4 * scale;
            let colors = code.to_colors();
            for y in 0..width {
                for x in 0..width {
                    if colors[(y * width + x) as usize] == qrcode::Color::Dark {
                        let r = RECT {
                            left: left + x * scale,
                            top: top + y * scale,
                            right: left + (x + 1) * scale,
                            bottom: top + (y + 1) * scale,
                        };
                        FillRect(dc, &r, black);
                    }
                }
            }
            DeleteObject(white as _);
            DeleteObject(black);
        }
    }

    fn add_tray(hwnd: HWND) -> bool {
        unsafe {
            let mut data: NOTIFYICONDATAW = zeroed();
            data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = hwnd;
            data.uID = TRAY_ID;
            data.uFlags = NIF_MESSAGE | NIF_TIP | NIF_ICON;
            data.uCallbackMessage = WM_TRAY;
            data.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
            let tip = wide("剪桥 ClipBridge");
            data.szTip[..tip.len()].copy_from_slice(&tip);
            Shell_NotifyIconW(NIM_ADD, &data) != 0
        }
    }

    fn remove_tray(hwnd: HWND) {
        unsafe {
            let mut data: NOTIFYICONDATAW = zeroed();
            data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = hwnd;
            data.uID = TRAY_ID;
            Shell_NotifyIconW(NIM_DELETE, &data);
        }
    }

    fn register_hotkeys(hwnd: HWND) {
        unsafe {
            for (id, key, name) in [
                (HOTKEY_SWAP, VK_SPACE, "Space"),
                (HOTKEY_SEND, VK_X, "X"),
                (HOTKEY_PULL, VK_C, "C"),
            ] {
                if RegisterHotKey(
                    hwnd,
                    id as i32,
                    MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                    key as u32,
                ) == 0
                {
                    message_box(
                        hwnd,
                        &format!("Ctrl + Alt + {name} 注册失败，可能已被占用。自动同步仍可用。"),
                        "剪桥快捷键",
                        MB_OK | MB_ICONWARNING,
                    );
                }
            }
        }
    }

    fn unregister_hotkeys(hwnd: HWND) {
        unsafe {
            for id in [HOTKEY_SWAP, HOTKEY_SEND, HOTKEY_PULL] {
                UnregisterHotKey(hwnd, id as i32);
            }
        }
    }

    fn export_fingerprint(hwnd: HWND, fingerprint: &str) {
        let Some(local) = std::env::var_os("LOCALAPPDATA") else {
            message_box(
                hwnd,
                "找不到 LOCALAPPDATA，未能导出指纹。",
                "剪桥",
                MB_OK | MB_ICONWARNING,
            );
            return;
        };
        let path = PathBuf::from(local).join("ClipBridge").join("windows.id");
        let result = (|| -> std::io::Result<()> {
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(&path, fingerprint.as_bytes())
        })();
        match result {
            Ok(()) => message_box(
                hwnd,
                &format!("本机指纹已导出到\n{}", path.display()),
                "剪桥",
                MB_OK | MB_ICONINFORMATION,
            ),
            Err(_) => message_box(hwnd, "写入指纹文件失败。", "剪桥", MB_OK | MB_ICONWARNING),
        };
    }

    fn message_box(hwnd: HWND, body: &str, title: &str, style: u32) -> i32 {
        unsafe { MessageBoxW(hwnd, wide(body).as_ptr(), wide(title).as_ptr(), style) }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn state_flag(name: &str) -> Option<bool> {
        unsafe {
            let key_name = wide("Software\\ClipBridge");
            let value_name = wide(name);
            let mut key: HKEY = null_mut();
            if RegOpenKeyExW(HKEY_CURRENT_USER, key_name.as_ptr(), 0, KEY_READ, &mut key) != 0 {
                return None;
            }
            let mut value = 0u32;
            let mut kind = 0u32;
            let mut size = size_of::<u32>() as u32;
            let result = RegQueryValueExW(
                key,
                value_name.as_ptr(),
                null(),
                &mut kind,
                (&mut value as *mut u32).cast(),
                &mut size,
            );
            RegCloseKey(key);
            if result == 0 && kind == REG_DWORD && size == 4 {
                Some(value != 0)
            } else {
                None
            }
        }
    }

    fn write_dword(name: &str, value: u32) -> bool {
        unsafe {
            let key_name = wide("Software\\ClipBridge");
            let value_name = wide(name);
            let mut key: HKEY = null_mut();
            if RegCreateKeyExW(
                HKEY_CURRENT_USER,
                key_name.as_ptr(),
                0,
                null(),
                0,
                KEY_SET_VALUE,
                null(),
                &mut key,
                null_mut(),
            ) != 0
            {
                return false;
            }
            let result = RegSetValueExW(
                key,
                value_name.as_ptr(),
                0,
                REG_DWORD,
                (&value as *const u32).cast(),
                size_of::<u32>() as u32,
            );
            RegCloseKey(key);
            result == 0
        }
    }

    fn set_autostart(enable: bool) -> bool {
        // Keep this setting under HKCU and avoid shell expansion of untrusted
        // values.  The command is quoted so paths containing spaces work.
        unsafe {
            let key_name = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
            let value_name = wide("ClipBridge");
            let mut key: HKEY = null_mut();
            if RegCreateKeyExW(
                HKEY_CURRENT_USER,
                key_name.as_ptr(),
                0,
                null(),
                0,
                KEY_SET_VALUE,
                null(),
                &mut key,
                null_mut(),
            ) != 0
            {
                return false;
            }
            let result = if enable {
                let Ok(exe) = std::env::current_exe() else {
                    RegCloseKey(key);
                    return false;
                };
                let text = format!("\"{}\" --tray", exe.display());
                let value = wide(&text);
                RegSetValueExW(
                    key,
                    value_name.as_ptr(),
                    0,
                    windows_sys::Win32::System::Registry::REG_SZ,
                    value.as_ptr().cast(),
                    (value.len() * 2) as u32,
                )
            } else {
                windows_sys::Win32::System::Registry::RegDeleteValueW(key, value_name.as_ptr())
            };
            RegCloseKey(key);
            result == 0 || (!enable && result == 2)
        }
    }
}

#[cfg(windows)]
pub use win32::run;
