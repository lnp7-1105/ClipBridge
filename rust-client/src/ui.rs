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
    InviteFailed(clipbridge::Error),
    Revoked(bool),
    PairState(Result<clipbridge::desktop::PairStatus, clipbridge::Error>),
}

mod win32 {
    use super::*;
    use clipbridge::{
        Error,
        desktop::{InviteState, Startup, Viewport, startup},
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
    const WM_CONSENT: u32 = WM_APP + 43;
    const MENU_RETRY: u32 = 113;
    const MENU_REFRESH: u32 = 114;
    const MENU_BACK: u32 = 115;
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
        preference: Option<bool>,
        auto_invite: bool,
        revoke_failed: bool,
        consent_pending: bool,
        replacing: bool,
        paused: bool,
        autostart: bool,
        status: String,
        connection: String,
        taskbar: u32,
        invite: Option<InviteView>,
        awaiting_pair_result: bool,
        paired: Option<bool>,
        pair_error: Option<Error>,
        pair_feedback: String,
        last_pair_check: std::time::Instant,
        copy_queued: Arc<AtomicU32>,
        font_dpi: i32,
        fonts: [HFONT; 13],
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
        qr: QrView,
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
        let preference = state_flag(&server.pause_flag());
        let paused = true;
        let autostart = state_flag("AutoStart").unwrap_or(true);
        if !set_autostart(autostart) {
            crate::prompt::info(null_mut(), "登录自启设置失败", "请检查注册表权限。");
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
            preference,
            auto_invite: true,
            revoke_failed: false,
            consent_pending: false,
            replacing: false,
            paused,
            autostart,
            status: "正在启动".to_string(),
            connection: "连接状态未知".to_string(),
            taskbar: unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) },
            invite: None,
            awaiting_pair_result: false,
            paired: None,
            pair_error: None,
            pair_feedback: String::new(),
            last_pair_check: std::time::Instant::now(),
            copy_queued: copy_queued.clone(),
            font_dpi: 0,
            fonts: [null_mut(); 13],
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
                crate::prompt::info(null_mut(), "窗口创建失败", "请重新打开剪桥。");
                return;
            }
            if AddClipboardFormatListener(hwnd) == 0 {
                crate::prompt::info(hwnd, "剪贴板监听不可用", "请退出后重试。");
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
                    } else if (*ptr).pair_error == Some(Error::PendingApproval) {
                        5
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
                        KillTimer(hwnd, 1);
                        (*ptr).pair_feedback = "二维码已过期".into();
                        check_pair(&mut *ptr);
                        refresh(hwnd, &mut *ptr);
                    } else if (*ptr).invite.is_some() && pairing(&*ptr) {
                        let view = viewport(hwnd);
                        let mut rect = bounds(TIMER, view.scale);
                        OffsetRect(&mut rect, view.x, view.y);
                        InvalidateRect(hwnd, &rect, 0);
                    } else if (*ptr).invite.is_none() {
                        KillTimer(hwnd, 1);
                    }
                    0
                }
                WM_CONSENT => {
                    if (*ptr).paired == Some(true)
                        && (*ptr).preference.is_none()
                        && !(*ptr).configuring
                        && IsWindowVisible(hwnd) != 0
                    {
                        let origin = (*ptr).server.origin();
                        let paused = !crate::prompt::ask(
                            hwnd,
                            "开启自动同步？",
                            &origin,
                            &[
                                (
                                    "电脑与手机双向同步",
                                    "自动上传新复制的纯文本和链接，接收手机文本到剪贴板。",
                                ),
                                (
                                    "请留意敏感内容",
                                    "密码和验证码也会上传。私密标记内容与本机授权串会跳过。",
                                ),
                                (
                                    "服务器可以读取正文",
                                    "最近 20 条交换记录最多保留 30 天。可随时暂停自动同步。",
                                ),
                            ],
                            "开启自动同步",
                            "暂不开启",
                        );
                        if (*ptr).paired == Some(true) {
                            save_preference(hwnd, ptr, paused);
                        }
                    }
                    (*ptr).consent_pending = false;
                    refresh(hwnd, &mut *ptr);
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
                        WM_RBUTTONUP | WM_CONTEXTMENU => show_tray_menu(
                            hwnd,
                            (*ptr).paused,
                            (*ptr).autostart,
                            (*ptr).paired == Some(true) && (*ptr).preference.is_some(),
                        ),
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
                    state.pair_error = Some(s);
                    if s == Error::Auth {
                        state.paired = None;
                        state.replacing = false;
                        state.auto_invite = true;
                        set_paused(state, true);
                    }
                    state.pair_feedback.clear();
                    state.awaiting_pair_result = false;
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
                Notice::Revoked(ok) => {
                    state.invite = None;
                    state.awaiting_pair_result = false;
                    state.revoke_failed = !ok;
                    state.pair_feedback = if ok {
                        "已撤销配对"
                    } else {
                        "撤销未确认"
                    }
                    .into();
                    if ok {
                        state.paired = Some(false);
                        state.pair_error = None;
                        state.replacing = false;
                        state.history.clear();
                        state.history_scroll = 0;
                        state.history_status.clear();
                    } else {
                        state.replacing = false;
                        check_pair(state);
                    }
                }
                Notice::PairState(paired) => {
                    state.checking = false;
                    let previous = state.paired;
                    state.paired = paired.as_ref().ok().map(|p| p.paired);
                    state.pair_error = paired.as_ref().err().copied();
                    if matches!(state.pair_error, Some(Error::Auth | Error::PendingApproval)) {
                        state.invite = None;
                        state.replacing = false;
                        state.awaiting_pair_result = false;
                        state.auto_invite = true;
                    }
                    if let Ok(pair) = paired {
                        if !pair.paired {
                            state.revoke_failed = false;
                        }
                        if !pair.inviting && state.awaiting_pair_result {
                            state.awaiting_pair_result = false;
                            state.invite = None;
                            unsafe {
                                KillTimer(hwnd, 1);
                            }
                            state.pair_feedback = match pair.invite_state {
                                _ if pair.completed() => {
                                    state.replacing = false;
                                    if unsafe { IsWindowVisible(hwnd) } == 0 {
                                        show_notification(
                                            hwnd,
                                            "配对成功",
                                            "请在手机保存 iphone.access 并用于快捷指令。",
                                        );
                                    }
                                    "配对成功，请在手机保存 iphone.access"
                                }
                                Some(InviteState::Expired) => "二维码已过期",
                                Some(InviteState::Cancelled) => "邀请已取消",
                                _ => "本次邀请已结束",
                            }
                            .into();
                        }
                        if !pair.paired && (previous == Some(true) || !state.history.is_empty()) {
                            state.replacing = false;
                            state.history.clear();
                            state.history_scroll = 0;
                            state.history_status.clear();
                        }
                    }
                    match startup(state.paired, state.auto_invite, state.preference) {
                        Startup::Invite => {
                            set_paused(state, true);
                            if !state.configuring && unsafe { IsWindowVisible(hwnd) } != 0 {
                                request_invite(state);
                            }
                        }
                        Startup::Consent => {
                            if !state.consent_pending
                                && !state.configuring
                                && unsafe { IsWindowVisible(hwnd) } != 0
                            {
                                state.consent_pending =
                                    unsafe { PostMessageW(hwnd, WM_CONSENT, 0, 0) } != 0;
                            }
                        }
                        Startup::Ready { paused } => set_paused(state, paused || state.configuring),
                        Startup::Wait => set_paused(state, true),
                    }
                }
                Notice::Invite {
                    ticket,
                    pin,
                    seconds,
                } => {
                    state.requesting = false;
                    state.pair_feedback.clear();
                    state.pair_error = None;
                    state.awaiting_pair_result = true;
                    let url = state.server.pair_url(&ticket);
                    let Ok(code) = QrCode::new(url.as_bytes()) else {
                        state.awaiting_pair_result = false;
                        state.pair_feedback = "无法生成二维码".into();
                        refresh(hwnd, state);
                        continue;
                    };
                    let qr = QrView {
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
                    };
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
    fn set_paused(state: &mut State, paused: bool) {
        if state.paused == paused {
            return;
        }
        state.paused = paused;
        PAUSED.store(paused, Ordering::SeqCst);
        state.copy_queued.store(0, Ordering::Release);
        let _ = state.command_tx.send(Command::Pause(paused));
    }
    fn request_invite(s: &mut State) {
        if s.requesting {
            return;
        }
        s.auto_invite = false;
        s.invite = None;
        s.awaiting_pair_result = false;
        s.pair_feedback.clear();
        s.requesting = s.command_tx.send(Command::Pair).is_ok();
        if !s.requesting {
            s.pair_error = Some(Error::Offline);
        }
    }
    fn check_pair(state: &mut State) {
        if !state.checking {
            state.checking = state.command_tx.send(Command::PairStatus).is_ok();
            state.last_pair_check = std::time::Instant::now();
        }
    }
    unsafe fn save_preference(hwnd: HWND, ptr: *mut State, paused: bool) {
        unsafe {
            let saved = write_dword(&(*ptr).server.pause_flag(), paused as u32);
            (*ptr).preference = Some(paused);
            set_paused(&mut *ptr, paused);
            if !saved {
                crate::prompt::info(hwnd, "未保存同步偏好", "同步状态仅在本次运行生效。");
            }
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
                    set_paused(&mut *ptr, true);
                    let home = (*ptr).home.clone();
                    let server = (*ptr).server.clone();
                    if crate::setup::configure(hwnd, &home, Some(&server)).is_some() {
                        DestroyWindow(hwnd);
                        return;
                    }
                    (*ptr).configuring = false;
                    check_pair(&mut *ptr);
                }
                MENU_PAIR_STATUS | MENU_RETRY => {
                    if (*ptr).paired != Some(true) && (*ptr).invite.is_none() {
                        (*ptr).auto_invite = true;
                    }
                    check_pair(&mut *ptr);
                }
                MENU_BACK => {
                    (*ptr).replacing = false;
                }
                MENU_SHOW => {
                    check_pair(&mut *ptr);
                    ShowWindow(hwnd, SW_RESTORE);
                    SetForegroundWindow(hwnd);
                }
                MENU_PAUSE if (*ptr).paired == Some(true) && (*ptr).preference.is_some() => {
                    save_preference(hwnd, ptr, !(*ptr).paused);
                }
                MENU_PAUSE => handle_menu(hwnd, ptr, MENU_SHOW),
                MENU_PAIR | MENU_REFRESH if !(*ptr).requesting => {
                    ShowWindow(hwnd, SW_RESTORE);
                    SetForegroundWindow(hwnd);
                    (*ptr).replacing = (*ptr).paired == Some(true);
                    if (*ptr).paired.is_none()
                        || ((*ptr).pair_error.is_some() && (*ptr).paired != Some(true))
                    {
                        (*ptr).auto_invite = true;
                        check_pair(&mut *ptr);
                    } else if id == MENU_REFRESH || (*ptr).invite.is_none() {
                        request_invite(&mut *ptr);
                    }
                }
                MENU_REVOKE => {
                    if crate::prompt::ask(
                        hwnd,
                        "撤销手机配对？",
                        &(*ptr).server.origin(),
                        &[(
                            "此操作会中断手机访问",
                            "当前手机和待用二维码都会失效。再次连接需要重新扫码。",
                        )],
                        "撤销配对",
                        "保留配对",
                    ) {
                        (*ptr).invite = None;
                        (*ptr).auto_invite = false;
                        (*ptr).awaiting_pair_result = false;
                        (*ptr).pair_feedback = "正在撤销配对…".into();
                        if (*ptr).preference.is_some() {
                            save_preference(hwnd, ptr, true);
                        } else {
                            set_paused(&mut *ptr, true);
                        }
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
                        crate::prompt::info(hwnd, "登录自启设置失败", "请检查注册表权限。");
                    }
                }
                MENU_EXIT => {
                    PAUSED.store(true, Ordering::SeqCst);
                    DestroyWindow(hwnd);
                    return;
                }
                _ => {}
            }
            refresh(hwnd, &mut *ptr);
        }
    }
    fn show_tray_menu(hwnd: HWND, paused: bool, autostart: bool, ready: bool) {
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
                if ready { MF_STRING } else { MF_GRAYED },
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
                wide("扫码配对手机").as_ptr(),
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
            MENU_BACK => (666, 21, 128, 36),
            MENU_REFRESH | MENU_RETRY => (592, 390, 168, 46),
            MENU_EXPORT => (394, 390, 180, 46),
            TIMER => (50, 404, 268, 32),
            _ => (324, 145 + (id as i32 - ROW as i32) * 54, 454, 50),
        };
        RECT {
            left: x * dpi / 96,
            top: y * dpi / 96,
            right: (x + w) * dpi / 96,
            bottom: (y + h) * dpi / 96,
        }
    }
    fn registration_needed(s: &State) -> bool {
        s.pair_error == Some(Error::PendingApproval)
    }
    fn pairing(s: &State) -> bool {
        s.paired != Some(true) || s.replacing
    }
    fn controls(s: &State) -> Vec<u32> {
        if pairing(s) {
            let mut ids = vec![MENU_SERVER];
            if s.replacing && s.paired == Some(true) {
                ids.push(MENU_BACK);
            }
            if s.invite.is_some() {
                ids.push(MENU_REFRESH);
            } else if !s.requesting {
                if !registration_needed(s) {
                    ids.push(MENU_EXPORT);
                }
                if !s.checking {
                    ids.push(if s.pair_error.is_some() || s.paired.is_none() {
                        MENU_RETRY
                    } else {
                        MENU_REFRESH
                    });
                }
            }
            return ids;
        }
        let mut ids = vec![MENU_SERVER, MENU_PAIR_STATUS, MENU_PAUSE];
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
                } else if pairing(s) && s.invite.is_some() {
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
    const SIZES: [i32; 6] = [14, 15, 16, 17, 21, 26];
    fn ensure_fonts(s: &mut State, dpi: i32) {
        if s.font_dpi == dpi {
            return;
        }
        drop_fonts(s);
        for (i, font) in s.fonts.iter_mut().enumerate() {
            *font = crate::setup::ui_font(
                if i == 12 { 16 } else { SIZES[i % 6] },
                (6..12).contains(&i),
                dpi,
                i == 12,
            );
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
    const PALE: u32 = rgb(213, 238, 239);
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
            let side = qr.width * (264 * dpi / 96 / (qr.width + 8));
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = qr.width;
            info.bmiHeader.biHeight = -qr.width;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            SetStretchBltMode(dc, COLORONCOLOR);
            StretchDIBits(
                dc,
                184 * dpi / 96 - side / 2,
                258 * dpi / 96 - side / 2,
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
                label(
                    x,
                    y,
                    w,
                    h,
                    if id == MENU_SERVER { 7 } else { 8 },
                    fg,
                    text,
                    DT_CENTER,
                );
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
            label(151, 21, 98, 38, 8, MUTED, "ClipBridge", DT_LEFT);
            let directions = |cx: i32, top: i32| {
                for (i, (a, b)) in [("电脑复制", "手机接收"), ("手机临传", "电脑粘贴")]
                    .into_iter()
                    .enumerate()
                {
                    let y = top + i as i32 * 40;
                    label(cx - 114, y, 87, 32, 8, WHITE, a, DT_RIGHT);
                    label(cx + 27, y, 87, 32, 8, WHITE, b, DT_LEFT);
                    box_at(cx - 11, y + 15, 22, 2, 1, MINT);
                    for j in 0..7 {
                        for dir in [-1, 1] {
                            box_at(cx + 9 - j, y + 15 + j * dir, 2, 2, 1, MINT);
                        }
                    }
                }
            };
            button(MENU_SERVER, &s.server.origin(), WHITE, TEAL);
            if pairing(s) {
                let orange = rgb(158, 76, 19);
                if s.replacing && s.paired == Some(true) {
                    button(MENU_BACK, "返回同步", WHITE, TEAL);
                } else {
                    box_at(650, 21, 146, 36, 18, mist);
                    label(
                        650,
                        21,
                        146,
                        36,
                        7,
                        TEAL,
                        if registration_needed(s) {
                            "等待电脑登记"
                        } else {
                            "等待手机配对"
                        },
                        DT_CENTER,
                    );
                }
                box_at(24, 80, 320, 384, 20, SEA);
                box_at(358, 80, 438, 384, 20, WHITE);
                let step = |i: i32, y: i32, title: &str, detail: &str| {
                    box_at(394, y, 28, 28, 14, mist);
                    label(394, y, 28, 28, 7, TEAL, &i.to_string(), DT_CENTER);
                    label(434, y, 330, 28, 9, INK, title, DT_LEFT);
                    label(434, y + 31, 336, 25, 1, MUTED, detail, DT_LEFT);
                };
                if let Some(invite) = &s.invite {
                    label(40, 91, 288, 29, 8, PALE, "使用 iPhone 相机扫描", DT_CENTER);
                    box_at(52, 126, 264, 264, 14, WHITE);
                    draw_qr(dc, dpi, &invite.qr);
                    countdown(dc, s, dpi);
                    label(394, 102, 360, 44, 11, INK, "扫码配对手机", DT_LEFT);
                    step(
                        1,
                        164,
                        "核对手机上的域名和端口",
                        "点击上方地址，可查看完整域名和端口。",
                    );
                    step(2, 236, "在手机上输入确认码", "");
                    box_at(434, 271, 164, 44, 10, mist);
                    label(
                        434,
                        271,
                        164,
                        44,
                        11,
                        TEAL,
                        &format!("{}  {}", &invite.pin[..3], &invite.pin[3..]),
                        DT_CENTER,
                    );
                    step(
                        3,
                        326,
                        "保存 iphone.access",
                        "在快捷指令中选择这份授权文件。",
                    );
                    label(394, 390, 190, 46, 1, MUTED, "正在等待手机确认…", DT_LEFT);
                    button(MENU_REFRESH, "刷新二维码", mist, TEAL);
                } else {
                    let busy = s.requesting || (s.checking && !registration_needed(s));
                    let (title, summary) = if s.requesting {
                        ("正在生成二维码", "正在向服务器申请限时邀请。")
                    } else if s.checking && !registration_needed(s) {
                        ("正在检查连接", "正在确认这台电脑的登记状态。")
                    } else {
                        match s.pair_error {
                            Some(error) => (
                                match error {
                                    Error::PendingApproval => "等待服务器确认",
                                    Error::Auth => "请检查电脑登记",
                                    Error::Upgrade => "请更新服务器",
                                    Error::Limited => "请求过于频繁",
                                    Error::Invalid => "服务响应异常",
                                    _ => "暂时无法连接",
                                },
                                clipbridge::desktop::pair_error(error),
                            ),
                            None if !s.pair_feedback.is_empty() => (
                                s.pair_feedback.as_str(),
                                "请生成新的二维码，再用 iPhone 相机扫描。",
                            ),
                            _ => ("连接你的手机", "生成二维码后，使用 iPhone 相机扫描。"),
                        }
                    };
                    label(52, 111, 264, 30, 7, MINT, "跨设备剪贴板", DT_LEFT);
                    label(52, 143, 264, 50, 11, WHITE, "连接 iPhone", DT_LEFT);
                    box_at(66, 238, 76, 50, 7, PALE);
                    box_at(70, 242, 68, 42, 4, SEA);
                    box_at(96, 288, 16, 9, 0, PALE);
                    box_at(85, 297, 38, 4, 2, PALE);
                    box_at(264, 231, 35, 68, 7, PALE);
                    box_at(268, 235, 27, 60, 4, SEA);
                    box_at(276, 288, 11, 3, 1, PALE);
                    for x in [155, 168, 221, 234, 247] {
                        box_at(x, 262, 5, 5, 3, MINT);
                    }
                    DrawIconEx(
                        dc,
                        px(178),
                        px(244),
                        app_icon(GetModuleHandleW(null()), px(40)),
                        px(40),
                        px(40),
                        0,
                        null_mut(),
                        DI_NORMAL,
                    );
                    directions(184, 351);
                    label(394, 110, 380, 44, 11, INK, title, DT_LEFT);
                    label(
                        394,
                        160,
                        382,
                        28,
                        1,
                        if registration_needed(s) {
                            TEAL
                        } else if busy || s.pair_error.is_none() {
                            MUTED
                        } else {
                            orange
                        },
                        summary,
                        DT_LEFT,
                    );
                    if registration_needed(s) {
                        let id = &s.fingerprint[5..17];
                        box_at(394, 211, 366, 103, 15, mist);
                        label(416, 222, 320, 26, 1, TEAL, "本机编号", DT_LEFT);
                        label(
                            416,
                            251,
                            320,
                            46,
                            11,
                            INK,
                            &format!("{}  {}  {}", &id[..4], &id[4..8], &id[8..]),
                            DT_LEFT,
                        );
                        label(
                            394,
                            332,
                            375,
                            32,
                            2,
                            INK,
                            "确认后会自动显示手机配对二维码。",
                            DT_LEFT,
                        );
                    } else if matches!(s.pair_error, Some(Error::Auth | Error::Offline)) {
                        step(
                            1,
                            214,
                            "核对服务器地址",
                            "点击上方地址检查域名、端口和 HTTPS 连接。",
                        );
                        step(
                            2,
                            292,
                            "检查登记服务",
                            "请管理员启动新版服务，旧版可手动导出指纹。",
                        );
                    } else {
                        step(
                            1,
                            214,
                            "在电脑上获取二维码",
                            "电脑通过服务器验证后才能生成邀请。",
                        );
                        step(
                            2,
                            292,
                            "用 iPhone 扫码",
                            "输入电脑上的确认码，保存手机授权文件。",
                        );
                    }
                    if registration_needed(s) {
                        box_at(395, 410, 8, 8, 4, TEAL);
                        label(414, 390, 173, 46, 1, MUTED, "正在自动检查", DT_LEFT);
                    } else if !s.requesting {
                        button(MENU_EXPORT, "导出本机指纹", mist, TEAL);
                    }
                    if !busy {
                        if s.pair_error.is_some() || s.paired.is_none() {
                            button(
                                MENU_RETRY,
                                if s.checking {
                                    "检查中…"
                                } else {
                                    if registration_needed(s) {
                                        "立即检查"
                                    } else {
                                        "重新连接"
                                    }
                                },
                                mist,
                                TEAL,
                            );
                        } else {
                            button(MENU_REFRESH, "生成二维码", TEAL, WHITE);
                        }
                    }
                }
                let note = if s.revoke_failed {
                    "未确认撤销，旧手机可能仍可访问。同步已暂停，请检查连接后重试撤销。"
                } else if registration_needed(s) {
                    "有专属地址？点击顶部服务器地址，选择「粘贴专属地址」即可连接。"
                } else if s.invite.is_some() && s.pair_error.is_some() {
                    "暂时无法确认配对状态，正在重试…"
                } else if s.replacing {
                    "新手机配对成功后，原手机的授权将失效。"
                } else {
                    "配对前不会同步剪贴板。点击上方地址可修改服务器设置。"
                };
                label(28, 474, 764, 32, 1, MUTED, note, DT_LEFT);
                return;
            }
            button(
                MENU_PAIR_STATUS,
                if s.checking {
                    "确认中…"
                } else {
                    "已配对"
                },
                mist,
                TEAL,
            );
            label(
                308,
                59,
                488,
                20,
                0,
                if s.revoke_failed {
                    rgb(158, 76, 19)
                } else {
                    TEAL
                },
                if s.revoke_failed {
                    "撤销未确认，旧手机可能仍可访问。请重试撤销。"
                } else {
                    &s.pair_feedback
                },
                DT_RIGHT,
            );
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
            {
                label(46, 104, 226, 26, 7, MINT, "跨设备剪贴板", DT_LEFT);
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
                    directions(159, 267);
                }
            }
            button(
                MENU_PAIR,
                if s.requesting {
                    "正在获取二维码…"
                } else if s.invite.is_some() {
                    "查看配对二维码"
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
                label(373, y, 340, 50, 12, INK, &preview, DT_LEFT);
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
        if result.is_err() {
            crate::prompt::info(hwnd, "无法导出指纹", "请检查本机用户目录的写入权限。");
        } else if crate::prompt::ask(
            hwnd,
            "本机指纹已导出",
            &path.display().to_string(),
            &[(
                "只需要 windows.id",
                "将它放到服务端登记目录。不要发送设备身份文件。",
            )],
            "打开文件夹",
            "完成",
        ) {
            let dir = wide(&path.parent().unwrap().to_string_lossy());
            if unsafe {
                ShellExecuteW(
                    hwnd,
                    wide("open").as_ptr(),
                    dir.as_ptr(),
                    null(),
                    null(),
                    SW_SHOWNORMAL,
                )
            } as isize
                <= 32
            {
                crate::prompt::info(hwnd, "请手动打开文件夹", &path.display().to_string());
            }
        }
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
