//! Win32 window and tray. Clipboard reads and network requests run off the UI thread.
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, Ordering},
};
pub static PAUSED: AtomicBool = AtomicBool::new(true);
pub enum Command {
    Copy,
    RecallHistory { sequence: u32, text: String },
    Pause(bool),
    Swap(u32),
    Send(u32),
    Pull(u32),
    Pair,
    PairStatus,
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
    HistoryText(String),
    HistoryStatus(String),
    InviteFailed(String),
    PairState(Result<clipbridge::desktop::PairStatus, clipbridge::Error>),
}

mod win32 {
    use super::*;
    use clipbridge::{
        Error,
        desktop::{InviteState, Viewport, pair_error},
        endpoint::Endpoint,
    };
    use qrcode::QrCode;
    use std::{
        collections::VecDeque,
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
    pub(crate) const fn rgb(r: u32, g: u32, b: u32) -> u32 {
        r | (g << 8) | (b << 16)
    }
    const WM_TRAY: u32 = WM_APP + 1;
    const WM_NOTICE: u32 = WM_APP + 42;
    const TRAY_ID: u32 = 7;
    const MENU_SHOW: u32 = 100;
    const MENU_PAUSE: u32 = 101;
    const MENU_PAIR: u32 = 102;
    const MENU_REVOKE: u32 = 103;
    const MENU_EXPORT: u32 = 104;
    const MENU_AUTOSTART: u32 = 105;
    const MENU_EXIT: u32 = 106;
    const MENU_HISTORY: u32 = 110;
    const MENU_PAIR_STATUS: u32 = 111;
    const MENU_SERVER: u32 = 112;

    struct State {
        command_tx: Sender<Command>,
        notice_rx: Receiver<Notice>,
        fingerprint: String,
        home: PathBuf,
        server: Endpoint,
        configuring: bool,
        paused: bool,
        autostart: bool,
        status: String,
        connection: String,
        taskbar: u32,
        invite: Option<InviteView>,
        awaiting_pair_result: bool,
        paired: Option<bool>,
        pair_checked: bool,
        pair_error: Option<Error>,
        pair_feedback: String,
        last_pair_check: std::time::Instant,
        copy_queued: Arc<AtomicU32>,
        font_dpi: i32,
        fonts: [HFONT; 12],
        history: VecDeque<String>,
        checking: bool,
        requesting: bool,
        focus: u32,
        hover: u32,
        buffer: Buffer,
        history_scroll: usize,
        history_status: String,
    }

    struct InviteView {
        pin: String,
        until: std::time::Instant,
        qr: Option<QrView>,
    }

    struct QrView {
        width: i32,
        pixels: Vec<u32>,
    }

    pub fn run<F>(home: PathBuf, server: Endpoint, fingerprint: String, start: F)
    where
        F: FnOnce(isize, Receiver<Command>, Sender<Notice>, Sender<Command>, Arc<AtomicU32>)
            + Send
            + 'static,
    {
        let (command_tx, command_rx) = mpsc::channel();
        let (worker_notice_tx, ui_notice_rx) = mpsc::channel();
        let copy_queued = Arc::new(AtomicU32::new(0));
        let pause_flag = server.pause_flag();
        let paused = state_flag(&pause_flag).unwrap_or_else(|| {
            let body = format!(
                "服务器：{}\n\n将自动上传新复制的普通短文本，并用手机新消息更新剪贴板。中转可读正文，五分钟有效。最近 20 条普通文本保留在本机内存，退出清空。规则不能识别所有隐私内容。手动发送会提交当前短文本。\n\n启用自动同步？选择“否”将暂停。",
                server.origin()
            );
            let paused = message_box(null_mut(), &body, "剪桥 · 隐私说明", MB_YESNO | MB_DEFBUTTON2 | MB_ICONINFORMATION) != IDYES;
            !write_dword(&pause_flag, paused as u32) || paused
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
            home,
            server,
            configuring: false,
            paused,
            autostart,
            status: "正在启动".to_string(),
            connection: "连接状态未知".to_string(),
            taskbar: unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) },
            invite: None,
            awaiting_pair_result: false,
            paired: None,
            pair_checked: false,
            pair_error: None,
            pair_feedback: String::new(),
            last_pair_check: std::time::Instant::now(),
            copy_queued: copy_queued.clone(),
            font_dpi: 0,
            fonts: [null_mut(); 12],
            history: VecDeque::new(),
            checking: true,
            requesting: false,
            focus: 0,
            hover: 0,
            buffer: Buffer::default(),
            history_scroll: 0,
            history_status: String::new(),
        });
        unsafe {
            let instance = GetModuleHandleW(null());
            let class_name = wide("ClipBridge.NativeWindow");
            let wnd = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                hIcon: app_icon(instance, 32 * GetDpiForSystem() as i32 / 96),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                lpszClassName: class_name.as_ptr(),
                ..zeroed()
            };
            RegisterClassW(&wnd);
            let scale = GetDpiForSystem().max(96) as i32;
            let style = WS_OVERLAPPEDWINDOW;
            let mut frame = RECT {
                left: 0,
                top: 0,
                right: 820 * scale / 96,
                bottom: 526 * scale / 96,
            };
            AdjustWindowRectExForDpi(&mut frame, style, 0, 0, scale as u32);
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                wide("剪桥 · ClipBridge").as_ptr(),
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                frame.right - frame.left,
                frame.bottom - frame.top,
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
            SetTimer(hwnd, 2, 1000, None);
            let _ = state.command_tx.send(Command::PairStatus);
            start(
                hwnd as isize,
                command_rx,
                worker_notice_tx,
                state.command_tx.clone(),
                copy_queued,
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
            drop_fonts(&mut state);
        }
    }

    pub(crate) unsafe fn app_icon(
        instance: windows_sys::Win32::Foundation::HINSTANCE,
        size: i32,
    ) -> windows_sys::Win32::UI::WindowsAndMessaging::HICON {
        unsafe {
            let icon = LoadImageW(
                instance,
                101usize as *const u16,
                IMAGE_ICON,
                size,
                size,
                LR_SHARED,
            );
            if icon.is_null() {
                LoadIconW(null_mut(), IDI_APPLICATION)
            } else {
                icon.cast()
            }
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

                WM_GETMINMAXINFO => {
                    let dpi = GetDpiForWindow(hwnd).max(96);
                    let mut frame = RECT {
                        left: 0,
                        top: 0,
                        right: 680 * dpi as i32 / 96,
                        bottom: 436 * dpi as i32 / 96,
                    };
                    AdjustWindowRectExForDpi(&mut frame, WS_OVERLAPPEDWINDOW, 0, 0, dpi);
                    let info = &mut *(lparam as *mut MINMAXINFO);
                    info.ptMinTrackSize.x = frame.right - frame.left;
                    info.ptMinTrackSize.y = frame.bottom - frame.top;
                    0
                }

                WM_TIMER if wparam == 2 => {
                    let interval = if (*ptr).pair_error == Some(Error::Limited) {
                        60
                    } else if (*ptr).awaiting_pair_result {
                        3
                    } else {
                        30
                    };
                    if (*ptr).last_pair_check.elapsed().as_secs() >= interval {
                        check_pair(&mut *ptr);
                    }
                    0
                }

                WM_TIMER if wparam == 1 => {
                    if (*ptr)
                        .invite
                        .as_ref()
                        .is_some_and(|i| i.until <= std::time::Instant::now())
                    {
                        (*ptr).invite = None;
                        (*ptr).status = "二维码已过期，请重新生成".into();
                        KillTimer(hwnd, 1);
                        check_pair(&mut *ptr);
                        refresh(hwnd, &mut *ptr);
                    } else if (*ptr).invite.is_some() {
                        let view = viewport(hwnd);
                        let mut rect = bounds(TIMER, view.scale);
                        OffsetRect(&mut rect, view.x, view.y);
                        InvalidateRect(hwnd, &rect, 0);
                    } else {
                        KillTimer(hwnd, 1);
                    }
                    0
                }
                WM_NOTICE => {
                    drain_notices(hwnd, &mut *ptr);
                    0
                }

                WM_CLIPBOARDUPDATE => {
                    if !(*ptr).paused && !(*ptr).configuring {
                        let seq = GetClipboardSequenceNumber();
                        if seq != 0 && (*ptr).copy_queued.swap(seq, Ordering::AcqRel) == 0 {
                            let _ = (*ptr).command_tx.send(Command::Copy);
                        }
                    }
                    0
                }
                WM_COMMAND => {
                    handle_menu(hwnd, ptr, (wparam & 65535) as u32);
                    0
                }

                WM_MOUSEMOVE => {
                    let id = hit(hwnd, &*ptr, lparam);
                    if id != (*ptr).hover {
                        (*ptr).hover = id;
                        let mut track = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        TrackMouseEvent(&mut track);
                        refresh(hwnd, &mut *ptr);
                    }
                    if id != 0 {
                        SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                    }
                    0
                }
                0x02a3 => {
                    // WM_MOUSELEAVE
                    (*ptr).hover = 0;
                    refresh(hwnd, &mut *ptr);
                    0
                }
                WM_MOUSEWHEEL => {
                    scroll(
                        hwnd,
                        &mut *ptr,
                        if (wparam >> 16) as i16 > 0 { -1 } else { 1 },
                    );
                    0
                }
                WM_KEYDOWN => {
                    let ids = controls(&*ptr);
                    let index = ids.iter().position(|&id| id == (*ptr).focus);
                    match wparam as u16 {
                        VK_TAB => {
                            let n = ids.len();
                            (*ptr).focus = if GetKeyState(VK_SHIFT as i32) < 0 {
                                ids[index.map_or(n - 1, |i| (i + n - 1) % n)]
                            } else {
                                ids[index.map_or(0, |i| (i + 1) % n)]
                            };
                            refresh(hwnd, &mut *ptr);
                        }
                        VK_RETURN | VK_SPACE if index.is_some() => {
                            activate(hwnd, ptr, (*ptr).focus)
                        }
                        VK_UP => scroll(hwnd, &mut *ptr, -1),
                        VK_DOWN => scroll(hwnd, &mut *ptr, 1),
                        _ => {}
                    }
                    0
                }
                WM_LBUTTONDOWN => {
                    (*ptr).focus = hit(hwnd, &*ptr, lparam);
                    refresh(hwnd, &mut *ptr);
                    0
                }
                WM_LBUTTONUP => {
                    let id = hit(hwnd, &*ptr, lparam);
                    if id != 0 && id == (*ptr).focus {
                        (*ptr).focus = 0;
                        activate(hwnd, ptr, id);
                    }
                    0
                }
                WM_SIZE if wparam as u32 == SIZE_MINIMIZED => {
                    ShowWindow(hwnd, SW_HIDE);
                    0
                }
                WM_SIZE => {
                    refresh(hwnd, &mut *ptr);
                    0
                }
                WM_CLOSE => {
                    ShowWindow(hwnd, SW_HIDE);
                    0
                }
                WM_TRAY if !(*ptr).configuring => {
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
                WM_ERASEBKGND => 1,
                WM_PAINT => {
                    paint(hwnd, &mut *ptr);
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

        while let Ok(notice) = state.notice_rx.try_recv() {
            match notice {
                Notice::Status(s) if s == state.status => continue,
                Notice::Connection(s) if s == state.connection => continue,
                Notice::Status(s) => state.status = s,
                Notice::Connection(s) => state.connection = s,
                Notice::InviteFailed(s) => {
                    state.requesting = false;
                    state.status = s;
                }
                Notice::HistoryText(text) => {
                    if state.paused || state.history.front() == Some(&text) {
                        continue;
                    }
                    state.focus = 0;
                    state.history_status.clear();
                    state.history.retain(|item| item != &text);
                    state.history.push_front(text);
                    state.history.truncate(20);
                    state.history_scroll = 0;
                }
                Notice::HistoryStatus(s) => state.history_status = s,
                Notice::PairState(paired) => {
                    state.checking = false;
                    let previous = state.paired;
                    let previous_error = state.pair_error;
                    state.paired = paired.as_ref().ok().map(|p| p.paired);
                    state.pair_error = paired.as_ref().err().copied();
                    let ended =
                        paired.as_ref().is_ok_and(|p| !p.inviting) && state.awaiting_pair_result;
                    if ended {
                        state.awaiting_pair_result = false;
                        state.invite = None;
                        unsafe { KillTimer(hwnd, 1) };
                        let pair = paired.as_ref().unwrap();
                        state.pair_feedback = if pair.completed() {
                            show_notification(
                                hwnd,
                                "配对成功",
                                "手机授权已生成，请保存 iphone.access 并用于快捷指令。",
                            );
                            "手机配对成功，已返回同步界面"
                        } else if pair.invite_state == Some(InviteState::Expired) {
                            "二维码已过期，请重新生成"
                        } else if pair.invite_state == Some(InviteState::Cancelled) {
                            "配对邀请已取消，请重新生成"
                        } else {
                            "邀请已结束，配对状态已更新"
                        }
                        .into();
                        state.status = state.pair_feedback.clone();
                    } else if state.pair_checked
                        && previous == state.paired
                        && previous_error == state.pair_error
                    {
                        continue;
                    }
                    state.pair_checked = true;
                }
                Notice::Invite {
                    ticket,
                    pin,
                    seconds,
                } => {
                    state.requesting = false;
                    state.pair_feedback = "请扫码并在手机输入确认码，完成后会自动返回".into();
                    state.awaiting_pair_result = true;
                    let url = state.server.pair_url(&ticket);
                    let qr = QrCode::new(url.as_bytes()).ok().map(|code| QrView {
                        width: code.width() as i32,
                        pixels: code
                            .to_colors()
                            .into_iter()
                            .map(|color| {
                                if color == qrcode::Color::Dark {
                                    0x122f3a
                                } else {
                                    0xffffff
                                }
                            })
                            .collect(),
                    });
                    state.invite = Some(InviteView {
                        pin,
                        until: std::time::Instant::now()
                            + std::time::Duration::from_secs(seconds.max(1) as u64),
                        qr,
                    });
                    unsafe {
                        SetTimer(hwnd, 1, 1000, None);
                    }
                }
            }
            changed = true;
        }
        if changed {
            refresh(hwnd, state);
        }
    }
    fn check_pair(state: &mut State) {
        if !state.checking {
            state.checking = state.command_tx.send(Command::PairStatus).is_ok();
            state.last_pair_check = std::time::Instant::now();
        }
    }
    fn handle_menu(hwnd: HWND, ptr: *mut State, id: u32) {
        unsafe {
            if (*ptr).configuring {
                return;
            }
            match id {
                MENU_SERVER => {
                    // The worker and its outstanding wait never change origin.
                    // Drop pending copies and ignore clipboard changes in the dialog.
                    (*ptr).configuring = true;
                    PAUSED.store(true, Ordering::SeqCst);
                    (*ptr).copy_queued.store(0, Ordering::Release);
                    let _ = (*ptr).command_tx.send(Command::Pause(true));
                    let home = (*ptr).home.clone();
                    let server = (*ptr).server.clone();
                    if crate::setup::configure(hwnd, &home, Some(&server)).is_some() {
                        DestroyWindow(hwnd);
                        return;
                    }
                    (*ptr).configuring = false;
                    if !(*ptr).paused {
                        PAUSED.store(false, Ordering::SeqCst);
                        let _ = (*ptr).command_tx.send(Command::Pause(false));
                    }
                }
                MENU_PAIR_STATUS => {
                    let text = if let Some(error) = (*ptr).pair_error {
                        pair_error(error)
                    } else if (*ptr).paired == Some(true) {
                        "手机已配对。运行手机快捷指令上传后，电脑可直接 Ctrl+V。"
                    } else {
                        "尚未配对手机，请点击「扫码配对手机」完成配对。"
                    };
                    check_pair(&mut *ptr);
                    let details = format!("{}\n\n{text}", (*ptr).server.origin());
                    message_box(
                        hwnd,
                        &details,
                        "剪桥 · 配对状态",
                        MB_OK | MB_ICONINFORMATION,
                    );
                }
                MENU_SHOW => {
                    check_pair(&mut *ptr);
                    ShowWindow(hwnd, SW_RESTORE);
                    SetForegroundWindow(hwnd);
                }
                MENU_PAUSE => {
                    let paused = !(*ptr).paused;
                    PAUSED.store(paused, Ordering::SeqCst);
                    (*ptr).paused = paused;
                    (*ptr).copy_queued.store(0, Ordering::Release);
                    let _ = (*ptr).command_tx.send(Command::Pause(paused));
                    if !write_dword(&(*ptr).server.pause_flag(), paused as u32) {
                        message_box(
                            hwnd,
                            "同步状态只在本次运行生效。",
                            "剪桥",
                            MB_OK | MB_ICONWARNING,
                        );
                    }
                }
                MENU_PAIR if !(*ptr).requesting => {
                    (*ptr).invite = None;
                    (*ptr).requesting = (*ptr).command_tx.send(Command::Pair).is_ok();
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
                MENU_HISTORY => {
                    (*ptr).history_scroll = 0;
                    handle_menu(hwnd, ptr, MENU_SHOW);
                }
                MENU_EXPORT => export_fingerprint(
                    hwnd,
                    (*ptr).server.profile(&(*ptr).home).join("windows.id"),
                    &(*ptr).fingerprint.clone(),
                ),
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
            refresh(hwnd, &mut *ptr);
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
                MENU_SERVER as usize,
                wide("服务器设置…").as_ptr(),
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
            AppendMenuW(
                menu,
                MF_STRING,
                MENU_HISTORY as usize,
                wide("剪贴板历史").as_ptr(),
            );
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, MENU_EXIT as usize, wide("退出").as_ptr());
            let mut point = POINT { x: 0, y: 0 };
            GetCursorPos(&mut point);
            SetForegroundWindow(hwnd);
            TrackPopupMenu(menu, TPM_RIGHTBUTTON, point.x, point.y, 0, hwnd, null());
            DestroyMenu(menu);
        }
    }

    const ROW: u32 = 200;
    const VISIBLE: usize = 5;
    const TIMER: u32 = 120;
    fn bounds(id: u32, dpi: i32) -> RECT {
        let (x, y, w, h) = match id {
            MENU_SERVER => (252, 21, 266, 36),
            MENU_PAIR_STATUS => (534, 21, 114, 36),
            MENU_PAUSE => (666, 21, 128, 36),
            MENU_PAIR => (44, 386, 230, 44),
            107 => (44, 270, 230, 44),
            108 => (44, 326, 109, 42),
            109 => (165, 326, 109, 42),
            TIMER => (44, 354, 230, 28),
            _ => (324, 145 + (id as i32 - ROW as i32) * 54, 454, 50),
        };
        RECT {
            left: x * dpi / 96,
            top: y * dpi / 96,
            right: (x + w) * dpi / 96,
            bottom: (y + h) * dpi / 96,
        }
    }
    fn controls(s: &State) -> Vec<u32> {
        let mut ids = vec![MENU_SERVER, MENU_PAIR_STATUS, MENU_PAUSE];
        if s.invite.is_none() && !s.paused {
            ids.extend([107, 108, 109]);
        }
        if !s.requesting {
            ids.push(MENU_PAIR);
        }
        ids.extend(
            ROW..ROW
                + s.history
                    .len()
                    .saturating_sub(s.history_scroll)
                    .min(VISIBLE) as u32,
        );
        ids
    }
    fn hit(hwnd: HWND, s: &State, lp: LPARAM) -> u32 {
        let view = viewport(hwnd);
        let (x, y) = (lp as i16 as i32 - view.x, (lp >> 16) as i16 as i32 - view.y);
        controls(s)
            .into_iter()
            .find(|&id| {
                let r = bounds(id, view.scale);
                (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)
            })
            .unwrap_or(0)
    }
    fn scroll(hwnd: HWND, s: &mut State, by: isize) {
        let index = s
            .history_scroll
            .saturating_add_signed(by)
            .min(s.history.len().saturating_sub(VISIBLE));
        if index != s.history_scroll {
            s.history_scroll = index;
            s.focus = 0;
            refresh(hwnd, s);
        }
    }
    fn activate(hwnd: HWND, ptr: *mut State, id: u32) {
        if id < ROW {
            handle_menu(hwnd, ptr, id);
            return;
        }
        unsafe {
            let s = &mut *ptr;
            if let Some(text) = s
                .history
                .get(s.history_scroll + (id - ROW) as usize)
                .cloned()
            {
                let sequence = GetClipboardSequenceNumber();
                s.history_status = if s
                    .command_tx
                    .send(Command::RecallHistory { sequence, text })
                    .is_ok()
                {
                    "正在复制…"
                } else {
                    "复制失败"
                }
                .into();
                refresh(hwnd, s);
            }
        }
    }

    #[derive(Default)]
    struct Buffer {
        dc: HDC,
        bitmap: HBITMAP,
        previous: HGDIOBJ,
        size: (i32, i32, i32),
        dirty: bool,
    }
    impl Drop for Buffer {
        fn drop(&mut self) {
            unsafe {
                if !self.dc.is_null() {
                    SelectObject(self.dc, self.previous);
                    DeleteObject(self.bitmap);
                    DeleteDC(self.dc);
                }
            }
        }
    }
    impl Buffer {
        fn new(screen: HDC, size: (i32, i32, i32)) -> Self {
            unsafe {
                let dc = CreateCompatibleDC(screen);
                if dc.is_null() {
                    return Self::default();
                }
                let bitmap = CreateCompatibleBitmap(screen, size.0, size.1);
                if bitmap.is_null() {
                    DeleteDC(dc);
                    return Self::default();
                }
                let previous = SelectObject(dc, bitmap);
                Self {
                    dc,
                    bitmap,
                    previous,
                    size,
                    dirty: true,
                }
            }
        }
    }
    fn refresh(hwnd: HWND, s: &mut State) {
        s.buffer.dirty = true;
        unsafe {
            InvalidateRect(hwnd, null(), 0);
        }
    }
    fn paint(hwnd: HWND, s: &mut State) {
        unsafe {
            let mut ps: PAINTSTRUCT = zeroed();
            let screen = BeginPaint(hwnd, &mut ps);
            let view = viewport(hwnd);
            let dpi = view.scale;
            let mut client: RECT = zeroed();
            GetClientRect(hwnd, &mut client);
            let size = (client.right, client.bottom, dpi);
            if s.buffer.size != size {
                s.buffer = Buffer::new(screen, size);
            }
            ensure_fonts(s, dpi);
            let dc = s.buffer.dc;
            if dc.is_null() {
                let bg = CreateSolidBrush(rgb(241, 246, 247));
                FillRect(screen, &client, bg);
                DeleteObject(bg);
                SetViewportOrgEx(screen, view.x, view.y, null_mut());
                render(screen, s, dpi);
                SetViewportOrgEx(screen, 0, 0, null_mut());
            } else {
                if s.buffer.dirty {
                    let bg = CreateSolidBrush(rgb(241, 246, 247));
                    FillRect(dc, &client, bg);
                    DeleteObject(bg);
                    SetViewportOrgEx(dc, view.x, view.y, null_mut());
                    render(dc, s, dpi);
                    s.buffer.dirty = false;
                } else if s.invite.is_some() {
                    SetViewportOrgEx(dc, view.x, view.y, null_mut());
                    countdown(dc, s, dpi);
                }
                SetViewportOrgEx(dc, 0, 0, null_mut());
                let r = ps.rcPaint;
                BitBlt(
                    screen,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    dc,
                    r.left,
                    r.top,
                    SRCCOPY,
                );
            }
            EndPaint(hwnd, &ps);
        }
    }
    fn viewport(hwnd: HWND) -> Viewport {
        let mut client: RECT = unsafe { zeroed() };
        unsafe {
            GetClientRect(hwnd, &mut client);
        }
        Viewport::new(client.right, client.bottom)
    }
    const SIZES: [i32; 6] = [13, 14, 15, 16, 20, 26];
    fn ensure_fonts(s: &mut State, dpi: i32) {
        if s.font_dpi == dpi {
            return;
        }
        drop_fonts(s);
        for (i, font) in s.fonts.iter_mut().enumerate() {
            *font = unsafe {
                CreateFontW(
                    -SIZES[i % 6] * dpi / 96,
                    0,
                    0,
                    0,
                    if i < 6 { 400 } else { 600 },
                    0,
                    0,
                    0,
                    1,
                    0,
                    0,
                    5,
                    0,
                    wide("Microsoft YaHei UI").as_ptr(),
                )
            };
        }
        s.font_dpi = dpi;
    }
    fn drop_fonts(s: &mut State) {
        for f in &mut s.fonts {
            if !f.is_null() {
                unsafe {
                    DeleteObject(*f);
                }
                *f = null_mut();
            }
        }
        s.font_dpi = 0;
    }
    const SEA: u32 = rgb(17, 54, 65);
    const PALE: u32 = rgb(196, 223, 226);
    pub(crate) const MINT: u32 = rgb(99, 234, 207);
    pub(crate) const INK: u32 = rgb(24, 48, 58);
    pub(crate) const TEAL: u32 = rgb(0, 113, 109);
    pub(crate) const MUTED: u32 = rgb(85, 108, 118);
    pub(crate) const WHITE: u32 = 0xffffff;
    fn countdown(dc: HDC, s: &State, dpi: i32) {
        unsafe {
            if let Some(i) = &s.invite {
                let seconds = i
                    .until
                    .saturating_duration_since(std::time::Instant::now())
                    .as_secs();
                let mut r = bounds(TIMER, dpi);
                let bg = CreateSolidBrush(SEA);
                FillRect(dc, &r, bg);
                DeleteObject(bg);
                let old = SelectObject(dc, s.fonts[1]);
                SetTextColor(dc, PALE);
                DrawTextW(
                    dc,
                    wide(&format!("二维码剩余 {seconds} 秒")).as_ptr(),
                    -1,
                    &mut r,
                    DT_CENTER | DT_SINGLELINE | DT_VCENTER,
                );
                SelectObject(dc, old);
            }
        }
    }
    fn draw_qr(dc: HDC, dpi: i32, qr: &QrView) {
        unsafe {
            let side = qr.width * (186 * dpi / 96 / (qr.width + 8));
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = qr.width;
            info.bmiHeader.biHeight = -qr.width;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            SetStretchBltMode(dc, COLORONCOLOR);
            StretchDIBits(
                dc,
                159 * dpi / 96 - side / 2,
                198 * dpi / 96 - side / 2,
                side,
                side,
                0,
                0,
                qr.width,
                qr.width,
                qr.pixels.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }
    fn render(dc: HDC, s: &State, dpi: i32) {
        unsafe {
            let px = |x: i32| x * dpi / 96;
            let box_at = |x: i32, y: i32, w: i32, h: i32, r: i32, color: u32| {
                let old = SelectObject(dc, GetStockObject(DC_BRUSH));
                let pen = SelectObject(dc, GetStockObject(NULL_PEN));
                SetDCBrushColor(dc, color);
                RoundRect(
                    dc,
                    px(x),
                    px(y),
                    px(x + w) + 1,
                    px(y + h) + 1,
                    px(r * 2),
                    px(r * 2),
                );
                SelectObject(dc, pen);
                SelectObject(dc, old);
            };
            SetBkMode(dc, TRANSPARENT as i32);
            let label = |x: i32,
                         y: i32,
                         w: i32,
                         h: i32,
                         font: usize,
                         color: u32,
                         text: &str,
                         align: u32| {
                let old = SelectObject(dc, s.fonts[font]);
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
                    align | DT_NOPREFIX | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                );
                SelectObject(dc, old);
            };
            let button = |id: u32, text: &str, bg: u32, fg: u32| {
                let r = bounds(id, 96);
                let (x, y, w, h) = (r.left, r.top, r.right - r.left, r.bottom - r.top);
                if s.hover == id || s.focus == id {
                    box_at(
                        x - 2,
                        y - 2,
                        w + 4,
                        h + 4,
                        13,
                        if id == MENU_PAUSE { TEAL } else { MINT },
                    );
                }
                box_at(x, y, w, h, 11, bg);
                label(x, y, w, h, 8, fg, text, DT_CENTER);
            };
            let cloud = rgb(241, 246, 247);
            let mist = rgb(222, 246, 241);
            box_at(0, 0, 821, 527, 0, cloud);
            DrawIconEx(
                dc,
                px(24),
                px(15),
                app_icon(GetModuleHandleW(null()), px(48)),
                px(48),
                px(48),
                0,
                null_mut(),
                DI_NORMAL,
            );
            label(84, 18, 70, 40, 11, INK, "剪桥", DT_LEFT);
            label(149, 21, 100, 38, 9, MUTED, "ClipBridge", DT_LEFT);
            button(MENU_SERVER, &s.server.origin(), WHITE, TEAL);
            let (pair, fg, bg) = match (s.paired, s.pair_checked) {
                (Some(true), _) => ("已配对", TEAL, mist),
                (Some(false), _) => ("未配对", MUTED, WHITE),
                (None, true) => (
                    if s.pair_error == Some(Error::Upgrade) {
                        "服务待升级"
                    } else {
                        "查询失败"
                    },
                    rgb(146, 81, 20),
                    rgb(255, 239, 214),
                ),
                _ => ("检查中", MUTED, WHITE),
            };
            box_at(534, 21, 114, 36, 18, bg);
            box_at(550, 35, 8, 8, 4, fg);
            label(561, 21, 83, 36, 6, fg, pair, DT_CENTER);
            if s.focus == MENU_PAIR_STATUS || s.hover == MENU_PAIR_STATUS {
                let old = SelectObject(dc, GetStockObject(DC_BRUSH));
                let pen = SelectObject(dc, GetStockObject(DC_PEN));
                SetDCPenColor(dc, TEAL);
                SelectObject(dc, GetStockObject(NULL_BRUSH));
                RoundRect(dc, px(532), px(19), px(650), px(59), px(36), px(36));
                SelectObject(dc, pen);
                SelectObject(dc, old);
            }
            let pair_detail = s.pair_error.map(pair_error).unwrap_or(&s.pair_feedback);
            label(308, 59, 488, 20, 0, fg, pair_detail, DT_RIGHT);
            button(
                MENU_PAUSE,
                if s.paused {
                    "恢复同步"
                } else {
                    "暂停同步"
                },
                WHITE,
                INK,
            );

            box_at(24, 80, 270, 378, 20, SEA);
            let dim = rgb(43, 81, 92);
            if let Some(invite) = &s.invite {
                box_at(66, 105, 186, 186, 14, WHITE);
                if let Some(qr) = &invite.qr {
                    draw_qr(dc, dpi, qr);
                } else {
                    label(66, 105, 186, 186, 2, INK, "二维码生成失败", DT_CENTER);
                }
                label(35, 297, 248, 24, 0, PALE, "请核对上方服务器地址", DT_CENTER);
                label(35, 324, 132, 28, 1, WHITE, "在手机输入", DT_RIGHT);
                label(176, 322, 110, 32, 10, MINT, &invite.pin, DT_LEFT);
                countdown(dc, s, dpi);
            } else {
                label(46, 104, 226, 26, 7, PALE, "跨设备剪贴板", DT_LEFT);
                label(
                    46,
                    135,
                    226,
                    40,
                    11,
                    WHITE,
                    if s.paused {
                        "同步已暂停"
                    } else {
                        "自动同步中"
                    },
                    DT_LEFT,
                );
                // A desktop and phone connected by the transfer path.
                box_at(49, 198, 54, 35, 5, PALE);
                box_at(52, 201, 48, 29, 3, SEA);
                box_at(70, 233, 12, 6, 0, PALE);
                box_at(62, 239, 28, 3, 1, PALE);
                box_at(235, 191, 27, 51, 5, PALE);
                box_at(238, 194, 21, 45, 3, SEA);
                box_at(245, 234, 8, 2, 1, PALE);
                for x in [116, 126, 136, 193, 203, 213] {
                    box_at(x, 215, 4, 4, 2, PALE);
                }
                DrawIconEx(
                    dc,
                    px(145),
                    px(197),
                    app_icon(GetModuleHandleW(null()), px(40)),
                    px(40),
                    px(40),
                    0,
                    null_mut(),
                    DI_NORMAL,
                );
                if s.paused {
                    label(40, 265, 238, 36, 2, PALE, "暂停期间不记录新内容", DT_CENTER);
                    label(40, 305, 238, 36, 2, PALE, "仍可复制本机历史", DT_CENTER);
                } else {
                    button(107, "双向交换", MINT, SEA);
                    button(108, "仅发送", dim, WHITE);
                    button(109, "仅接收", dim, WHITE);
                }
            }
            button(
                MENU_PAIR,
                if s.requesting {
                    "正在获取二维码…"
                } else if s.invite.is_some() {
                    "刷新二维码"
                } else if s.paired == Some(true) {
                    "重新配对手机"
                } else {
                    "扫码配对手机"
                },
                dim,
                WHITE,
            );

            box_at(308, 80, 488, 378, 20, WHITE);
            label(332, 98, 170, 36, 10, INK, "剪贴板历史", DT_LEFT);
            label(
                490,
                98,
                282,
                36,
                1,
                TEAL,
                if s.history_status.is_empty() {
                    "点击一条即可复制"
                } else {
                    &s.history_status
                },
                DT_RIGHT,
            );
            if s.history.is_empty() {
                for (x, y, color) in [(519, 220, TEAL), (532, 233, rgb(239, 136, 57))] {
                    box_at(x, y, 50, 56, 9, color);
                    box_at(x + 3, y + 3, 44, 50, 6, WHITE);
                    for offset in [16, 26, 36] {
                        box_at(
                            x + 11,
                            y + offset,
                            if offset == 36 { 19 } else { 28 },
                            3,
                            1,
                            color,
                        );
                    }
                }
                label(330, 302, 444, 30, 9, INK, "还没有复制记录", DT_CENTER);
                label(
                    330,
                    335,
                    444,
                    28,
                    1,
                    MUTED,
                    if s.paused {
                        "恢复同步后开始记录"
                    } else {
                        "在电脑上复制普通短文本，内容会出现在这里"
                    },
                    DT_CENTER,
                );
            }
            for (i, item) in s
                .history
                .iter()
                .skip(s.history_scroll)
                .take(VISIBLE)
                .enumerate()
            {
                let id = ROW + i as u32;
                let y = bounds(id, 96).top;
                if s.hover == id || s.focus == id {
                    box_at(324, y, 454, 50, 10, mist);
                } else if i > 0 {
                    box_at(334, y - 2, 438, 1, 0, cloud);
                }
                label(
                    334,
                    y,
                    35,
                    50,
                    7,
                    TEAL,
                    &format!("{:02}", i + 1 + s.history_scroll),
                    DT_LEFT,
                );
                let preview: String = item
                    .chars()
                    .take(80)
                    .map(|c| if c.is_whitespace() { ' ' } else { c })
                    .collect();
                label(373, y, 340, 50, 2, INK, &preview, DT_LEFT);
                label(718, y, 46, 50, 7, TEAL, "复制", DT_RIGHT);
            }
            if s.history.len() > VISIBLE {
                let total = s.history.len() as i32;
                box_at(783, 145, 4, 266, 2, cloud);
                box_at(
                    783,
                    145 + 266 * s.history_scroll as i32 / total,
                    4,
                    266 * VISIBLE as i32 / total,
                    2,
                    TEAL,
                );
            }
            label(
                333,
                418,
                440,
                26,
                0,
                MUTED,
                "仅本机保留最近 20 条普通文本，退出后清空",
                DT_LEFT,
            );
            let status = if s.paused {
                "暂停期间的复制不会补发"
            } else {
                &s.status
            };
            label(
                28,
                464,
                765,
                28,
                1,
                INK,
                &format!("{}   ·   {}", s.connection, status),
                DT_LEFT,
            );
            label(
                28,
                491,
                780,
                24,
                0,
                MUTED,
                "自动发送与接收 · 中转可读正文，五分钟有效",
                DT_LEFT,
            );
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
            data.hIcon = app_icon(GetModuleHandleW(null()), GetSystemMetrics(SM_CXSMICON));
            let tip = wide("剪桥 ClipBridge");
            data.szTip[..tip.len()].copy_from_slice(&tip);
            Shell_NotifyIconW(NIM_ADD, &data) != 0
        }
    }

    fn show_notification(hwnd: HWND, title: &str, text: &str) {
        unsafe {
            let mut data: NOTIFYICONDATAW = zeroed();
            data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = hwnd;
            data.uID = TRAY_ID;
            data.uFlags = NIF_INFO;
            data.dwInfoFlags = NIIF_INFO;
            let title = wide(title);
            let text = wide(text);
            data.szInfoTitle[..title.len()].copy_from_slice(&title);
            data.szInfo[..text.len()].copy_from_slice(&text);
            Shell_NotifyIconW(NIM_MODIFY, &data);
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

    fn export_fingerprint(hwnd: HWND, path: PathBuf, fingerprint: &str) {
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
pub(crate) use win32::{INK, MINT, MUTED, TEAL, WHITE, app_icon, rgb};
