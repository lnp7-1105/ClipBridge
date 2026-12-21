//! Modal configuration. A health test never spends the enrollment link.
use crate::native::{Https, wide};
use crate::ui::{INK, MINT, MUTED, TEAL, WHITE, app_icon, rgb};
use clipbridge::{Error, endpoint::Endpoint};
use std::{
    mem::zeroed,
    path::Path,
    ptr::{null, null_mut},
    thread,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, RECT, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::{
            DRAWITEMSTRUCT, EM_EMPTYUNDOBUFFER, EM_SETCUEBANNER, ODS_DISABLED, ODS_FOCUS,
            ODS_SELECTED,
        },
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{EnableWindow, GetFocus},
        WindowsAndMessaging::*,
    },
};
use zeroize::Zeroizing;

const ADDRESS: i32 = 1001;
const STATUS: i32 = 1002;
const HELP: i32 = 1003;
const TEST: i32 = 1004;
const LABEL: i32 = 1005;
const PORT_LABEL: i32 = 1006;
const PORT: i32 = 1007;
const PASTE: i32 = 1008;
const TIP: &str = "测试连接时不会发送设备授权或剪贴板内容。";
pub(crate) const CLOUD: u32 = rgb(241, 246, 247);
pub(crate) const MIST: u32 = rgb(222, 246, 241);
const ERROR: u32 = rgb(176, 68, 22);

struct Dialog<'a> {
    home: &'a Path,
    current: Option<&'a Endpoint>,
    saved: Option<Endpoint>,
    check: Option<thread::JoinHandle<(Endpoint, Result<(), Error>)>>,
    verified: Option<Endpoint>,
    link: Option<(Endpoint, Zeroizing<String>)>,
    connecting: bool,
    fonts: [HFONT; 4],
}

pub fn configure(owner: HWND, home: &Path, current: Option<&Endpoint>) -> Option<Endpoint> {
    let mut dialog = Dialog {
        home,
        current,
        saved: None,
        check: None,
        verified: None,
        link: None,
        connecting: false,
        fonts: [null_mut(); 4],
    };
    unsafe {
        let result = DialogBoxParamW(
            GetModuleHandleW(null()),
            102usize as *const u16,
            owner,
            Some(dialog_proc),
            (&mut dialog as *mut Dialog) as isize,
        );
        if result == -1 {
            crate::prompt::info(owner, "无法打开服务器设置", "请关闭剪桥后重新打开。");
        }
    }
    for font in dialog.fonts {
        if !font.is_null() {
            unsafe {
                DeleteObject(font);
            }
        }
    }
    dialog.saved
}

pub(crate) fn text(hwnd: HWND, id: i32, value: &str) {
    unsafe {
        SetDlgItemTextW(hwnd, id, wide(value).as_ptr());
        InvalidateRect(GetDlgItem(hwnd, id), null(), 0);
    }
}

// Windows keeps memory fonts private to this process and releases them on exit.
pub(crate) fn ui_font(size: i32, bold: bool, dpi: i32, dynamic: bool) -> HFONT {
    static FAMILY: std::sync::OnceLock<&str> = std::sync::OnceLock::new();
    let family = FAMILY.get_or_init(|| {
        for data in [
            include_bytes!("../assets/ClipBridgeSans-Regular.otf").as_slice(),
            include_bytes!("../assets/ClipBridgeSans-Bold.otf").as_slice(),
        ] {
            let mut count = 0;
            if unsafe {
                AddFontMemResourceEx(data.as_ptr().cast(), data.len() as u32, null(), &mut count)
            }
            .is_null()
            {
                return "Microsoft YaHei UI";
            }
        }
        "ClipBridge Sans"
    });
    // The subset covers fixed labels. Let Windows select glyphs for user content.
    let face = if dynamic {
        "Microsoft YaHei UI"
    } else {
        *family
    };
    unsafe {
        CreateFontW(
            -(size * dpi + 48) / 96,
            0,
            0,
            0,
            if bold { 700 } else { 400 },
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            0,
            wide(face).as_ptr(),
        )
    }
}

pub(crate) fn make_fonts(dpi: i32) -> [HFONT; 4] {
    [
        ui_font(15, false, dpi, false),
        ui_font(16, false, dpi, false),
        ui_font(15, true, dpi, false),
        ui_font(22, true, dpi, false),
    ]
}

// Use physical dimensions derived from the monitor DPI, independent of dialog
// font substitution. Keep standard Edit/Button controls for keyboard and IME.
unsafe fn layout(hwnd: HWND, dialog: *mut Dialog, suggested: Option<RECT>) {
    unsafe {
        let dpi = GetDpiForWindow(hwnd) as i32;
        let px = |v: i32| v * dpi / 96;
        let mut window: RECT = zeroed();
        let mut client: RECT = zeroed();
        GetWindowRect(hwnd, &mut window);
        GetClientRect(hwnd, &mut client);
        let width = px(526) + window.right - window.left - client.right;
        let height = px(334) + window.bottom - window.top - client.bottom;
        let center = suggested.unwrap_or(window);
        SetWindowPos(
            hwnd,
            null_mut(),
            (center.left + center.right - width) / 2,
            (center.top + center.bottom - height) / 2,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        // Window operations can reenter dialog_proc. Do not hold a reference
        // into the dialog across a message send.
        let fonts = make_fonts(dpi);
        let old = std::mem::replace(&mut (*dialog).fonts, fonts);
        SendDlgItemMessageW(hwnd, ADDRESS, WM_SETFONT, fonts[1] as usize, 1);
        SendDlgItemMessageW(hwnd, PORT, WM_SETFONT, fonts[1] as usize, 1);
        for f in old {
            if !f.is_null() {
                DeleteObject(f);
            }
        }
        for (id, x, y, w, h) in [
            (PASTE, 270, 18, 136, 40),
            (LABEL, 44, 93, 132, 24),
            (ADDRESS, 57, 137, 300, 24),
            (PORT_LABEL, 384, 93, 98, 24),
            (PORT, 397, 137, 72, 24),
            (STATUS, 44, 181, 438, 26),
            (HELP, 28, 229, 470, 26),
            (TEST, 24, 272, 116, 40),
            (IDCANCEL, 288, 272, 88, 40),
            (IDOK, 388, 272, 114, 40),
        ] {
            SetWindowPos(
                GetDlgItem(hwnd, id),
                null_mut(),
                px(x),
                px(y),
                px(w),
                px(h),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        InvalidateRect(hwnd, null(), 0);
    }
}

pub(crate) fn panel(dc: HDC, r: RECT, diameter: i32, fill: u32) {
    unsafe {
        let brush = SelectObject(dc, GetStockObject(DC_BRUSH));
        let pen = SelectObject(dc, GetStockObject(NULL_PEN));
        SetDCBrushColor(dc, fill);
        RoundRect(
            dc,
            r.left,
            r.top,
            r.right + 1,
            r.bottom + 1,
            diameter,
            diameter,
        );
        SelectObject(dc, pen);
        SelectObject(dc, brush);
    }
}

pub(crate) fn label(dc: HDC, mut r: RECT, font: HFONT, color: u32, value: &str, align: u32) {
    unsafe {
        let old = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, color);
        DrawTextW(
            dc,
            wide(value).as_ptr(),
            -1,
            &mut r,
            align | DT_NOPREFIX | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
        );
        SelectObject(dc, old);
    }
}

fn paint(hwnd: HWND, fonts: [HFONT; 4]) {
    unsafe {
        let mut ps = zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let dpi = GetDpiForWindow(hwnd) as i32;
        let px = |v: i32| v * dpi / 96;
        let rect = |x, y, w, h| RECT {
            left: px(x),
            top: px(y),
            right: px(x + w),
            bottom: px(y + h),
        };
        panel(dc, rect(0, 0, 526, 334), 0, CLOUD);
        DrawIconEx(
            dc,
            px(24),
            px(18),
            app_icon(GetModuleHandleW(null()), px(40)),
            px(40),
            px(40),
            0,
            null_mut(),
            DI_NORMAL,
        );
        label(
            dc,
            rect(76, 16, 244, 44),
            fonts[3],
            INK,
            "服务器设置",
            DT_LEFT,
        );
        panel(dc, rect(419, 24, 83, 28), px(28), MIST);
        label(
            dc,
            rect(419, 24, 83, 28),
            fonts[2],
            TEAL,
            "HTTPS",
            DT_CENTER,
        );
        panel(dc, rect(24, 76, 478, 144), px(32), WHITE);
        for (id, x, width) in [(ADDRESS, 44, 326), (PORT, 384, 98)] {
            let focus = GetFocus() == GetDlgItem(hwnd, id);
            panel(
                dc,
                rect(x, 126, width, 46),
                px(20),
                if focus { TEAL } else { rgb(184, 205, 209) },
            );
            let n = if focus { 2 } else { 1 };
            panel(
                dc,
                rect(x + n, 126 + n, width - 2 * n, 46 - 2 * n),
                px(20 - 2 * n),
                WHITE,
            );
        }
        EndPaint(hwnd, &ps);
    }
}

pub(crate) fn draw_item(item: &DRAWITEMSTRUCT, fonts: [HFONT; 4]) {
    unsafe {
        let dc = item.hDC;
        let mut r = item.rcItem;
        let id = item.CtlID as i32;
        let mut buf = [0; 160];
        let n = GetWindowTextW(item.hwndItem, buf.as_mut_ptr(), buf.len() as i32);
        let title = String::from_utf16_lossy(&buf[..n as usize]);
        let dpi = GetDpiForWindow(item.hwndItem) as i32;
        let px = |v: i32| v * dpi / 96;
        let bg = if matches!(id, LABEL | PORT_LABEL | STATUS) {
            WHITE
        } else {
            CLOUD
        };
        panel(dc, r, 0, bg);
        match id {
            LABEL | PORT_LABEL => label(dc, r, fonts[2], INK, &title, DT_LEFT),
            HELP => label(dc, r, fonts[0], MUTED, &title, DT_LEFT),
            STATUS => {
                let color = if title == TIP {
                    MUTED
                } else if title.starts_with("连接成功")
                    || title.starts_with("正在")
                    || title.starts_with("已识别")
                {
                    TEAL
                } else {
                    ERROR
                };
                let y = (r.bottom - px(8)) / 2;
                panel(
                    dc,
                    RECT {
                        left: px(1),
                        top: y,
                        right: px(9),
                        bottom: y + px(8),
                    },
                    px(8),
                    color,
                );
                r.left += px(18);
                label(dc, r, fonts[0], color, &title, DT_LEFT);
            }
            _ => {
                let (fill, fg) = if item.itemState & ODS_DISABLED != 0 {
                    (WHITE, MUTED)
                } else if item.itemState & ODS_SELECTED != 0 {
                    (INK, WHITE)
                } else {
                    match id {
                        IDOK => (TEAL, WHITE),
                        PASTE => (MIST, TEAL),
                        _ => (WHITE, INK),
                    }
                };
                if item.itemState & ODS_FOCUS != 0 {
                    panel(dc, r, px(24), MINT);
                    InflateRect(&mut r, -px(2), -px(2));
                }
                panel(dc, r, px(20), fill);
                label(dc, r, fonts[2], fg, &title, DT_CENTER);
            }
        }
    }
}

fn address_text(hwnd: HWND) -> Option<Zeroizing<String>> {
    let mut buf = Zeroizing::new([0u16; 340]);
    let len = unsafe { GetDlgItemTextW(hwnd, ADDRESS, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16(&buf[..len as usize])
        .ok()
        .map(Zeroizing::new)
}

fn input(hwnd: HWND) -> Option<Endpoint> {
    let address = address_text(hwnd)?;
    let mut buf = [0u16; 7];
    let len = unsafe { GetDlgItemTextW(hwnd, PORT, buf.as_mut_ptr(), buf.len() as i32) };
    Endpoint::from_setup(&address, &String::from_utf16(&buf[..len as usize]).ok()?)
}

unsafe fn apply_link(hwnd: HWND, ptr: *mut Dialog, parsed: Option<(Endpoint, Zeroizing<String>)>) {
    unsafe {
        (*ptr).link = None;
        (*ptr).verified = None;
        text(
            hwnd,
            ADDRESS,
            parsed.as_ref().map_or("", |(ep, _)| ep.host()),
        );
        SendDlgItemMessageW(hwnd, ADDRESS, EM_EMPTYUNDOBUFFER, 0, 0);
        if let Some((endpoint, secret)) = parsed {
            text(hwnd, PORT, &endpoint.port().to_string());
            (*ptr).link = Some((endpoint, secret));
            text(hwnd, IDOK, "连接");
            text(hwnd, STATUS, "已识别专属地址，请核对域名和端口后连接。");
        } else {
            text(hwnd, STATUS, "请复制完整的专属连接地址，再点击粘贴。");
        }
    }
}

unsafe fn busy(hwnd: HWND, active: bool) {
    for id in [ADDRESS, PORT, PASTE, TEST, IDOK, IDCANCEL] {
        unsafe {
            EnableWindow(GetDlgItem(hwnd, id), (!active) as i32);
        }
    }
}

unsafe extern "system" fn dialog_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    unsafe {
        if msg == WM_INITDIALOG {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, lp);
        }
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Dialog;
        if ptr.is_null() {
            return 0;
        }
        let id = (wp & 0xffff) as i32;
        match msg {
            WM_INITDIALOG => {
                layout(hwnd, ptr, None);
                SendMessageW(hwnd, DM_SETDEFID, IDOK as usize, 0);
                SendDlgItemMessageW(
                    hwnd,
                    ADDRESS,
                    EM_SETCUEBANNER,
                    1,
                    wide("粘贴专属地址或输入域名").as_ptr() as isize,
                );
                SendDlgItemMessageW(
                    hwnd,
                    PORT,
                    EM_SETCUEBANNER,
                    1,
                    wide("443").as_ptr() as isize,
                );
                if let Some(current) = (*ptr).current {
                    text(hwnd, ADDRESS, current.host());
                    if current.port() != 443 {
                        text(hwnd, PORT, &current.port().to_string());
                    }
                    text(hwnd, HELP, "同步已暂停。更换地址后，请重新打开剪桥。");
                    text(hwnd, IDOK, "完成");
                } else {
                    text(
                        hwnd,
                        HELP,
                        "首次连接请粘贴部署时生成的专属地址，端口会自动填写。",
                    );
                }
                text(hwnd, STATUS, TIP);
            }
            WM_DPICHANGED => layout(hwnd, ptr, Some(*(lp as *const RECT))),
            WM_ERASEBKGND => return 1,
            WM_PAINT => paint(hwnd, (*ptr).fonts),
            WM_DRAWITEM => draw_item(&*(lp as *const DRAWITEMSTRUCT), (*ptr).fonts),
            WM_CTLCOLOREDIT => {
                SetTextColor(wp as HDC, INK);
                SetBkColor(wp as HDC, WHITE);
                return GetStockObject(WHITE_BRUSH) as isize;
            }
            WM_COMMAND
                if matches!(id, ADDRESS | PORT)
                    && matches!((wp >> 16) as u32, EN_SETFOCUS | EN_KILLFOCUS) =>
            {
                InvalidateRect(hwnd, null(), 0);
            }
            WM_CLOSE | WM_COMMAND if (*ptr).connecting => return 1,
            WM_CLOSE => {
                EndDialog(hwnd, 0);
            }
            WM_COMMAND if id == IDCANCEL => {
                EndDialog(hwnd, 0);
            }
            WM_COMMAND if id == PASTE => {
                apply_link(hwnd, ptr, crate::native::clipboard_link(hwnd));
            }
            WM_COMMAND if matches!(id, ADDRESS | PORT) && (wp >> 16) as u32 == EN_CHANGE => {
                (*ptr).verified = None;
                (*ptr).link = None;
                if id == ADDRESS
                    && let Some(raw) = address_text(hwnd)
                    && raw.contains('#')
                {
                    // Replace the paste before painting, and discard the edit undo history.
                    apply_link(hwnd, ptr, Endpoint::from_link(&raw));
                    return 1;
                }
                if let Some(current) = (*ptr).current {
                    let unchanged = input(hwnd).as_ref() == Some(current);
                    text(
                        hwnd,
                        IDOK,
                        if unchanged {
                            "完成"
                        } else {
                            "保存并退出"
                        },
                    );
                } else {
                    text(hwnd, IDOK, "保存");
                }
                text(hwnd, STATUS, TIP);
            }
            WM_COMMAND if id == IDOK || id == TEST => {
                let Some(endpoint) = input(hwnd) else {
                    text(hwnd, STATUS, "请输入有效域名，端口填 1–65535 或留空。");
                    return 1;
                };
                if id == TEST || (*ptr).link.is_some() {
                    if (*ptr).check.is_some() {
                        return 1;
                    }
                    (*ptr).verified = None;
                    let secret = if id == IDOK {
                        let Some((bound, secret)) = (*ptr).link.as_ref() else {
                            return 1;
                        };
                        if *bound != endpoint {
                            return 1;
                        }
                        Some(secret.clone())
                    } else {
                        None
                    };
                    let connecting = secret.is_some();
                    let home = (*ptr).home.to_path_buf();
                    if SetTimer(hwnd, 1, 100, None) == 0 {
                        text(hwnd, STATUS, "无法启动连接，请重试。");
                        return 1;
                    }
                    let task = thread::Builder::new().spawn(move || {
                        let result = if let Some(secret) = secret {
                            Https::enroll(&endpoint, &home, &secret)
                        } else {
                            Https::health(&endpoint)
                        };
                        (endpoint, result)
                    });
                    if let Ok(task) = task {
                        (*ptr).check = Some(task);
                        (*ptr).connecting = connecting;
                        if connecting {
                            busy(hwnd, true);
                            text(hwnd, STATUS, "正在验证服务器并登记这台电脑…");
                        } else {
                            EnableWindow(GetDlgItem(hwnd, TEST), 0);
                            text(hwnd, STATUS, "正在测试 HTTPS 连接…");
                        }
                    } else {
                        KillTimer(hwnd, 1);
                        text(hwnd, STATUS, "无法启动测试，请重试。");
                    }
                } else if (*ptr).current == Some(&endpoint) {
                    EndDialog(hwnd, 0);
                } else {
                    if (*ptr).verified.as_ref() != Some(&endpoint) {
                        if !crate::prompt::ask(
                            hwnd,
                            "确认服务器地址",
                            &endpoint.origin(),
                            &[
                                (
                                    "还没有验证此服务器",
                                    "请核对域名和端口。仅在你信任此服务器时继续。",
                                ),
                                (
                                    "没有专属地址？",
                                    "可以先保存，再由服务器管理员核对电脑编号。",
                                ),
                            ],
                            "仍然保存",
                            "返回检查",
                        ) {
                            return 1;
                        }
                    }
                    if endpoint.save((*ptr).home).is_ok() {
                        (*ptr).saved = Some(endpoint);
                        EndDialog(hwnd, 1);
                    } else {
                        text(hwnd, STATUS, "无法保存，请检查本机用户目录的写入权限。");
                    }
                }
            }
            WM_TIMER if wp == 1 => {
                if !(*ptr)
                    .check
                    .as_ref()
                    .is_some_and(thread::JoinHandle::is_finished)
                {
                    return 1;
                }
                KillTimer(hwnd, 1);
                let task = (*ptr).check.take().unwrap();
                let connecting = std::mem::take(&mut (*ptr).connecting);
                if connecting {
                    busy(hwnd, false);
                } else {
                    EnableWindow(GetDlgItem(hwnd, TEST), 1);
                }
                let Ok((endpoint, result)) = task.join() else {
                    text(hwnd, STATUS, "测试未完成，请重试。");
                    return 1;
                };
                if input(hwnd).as_ref() == Some(&endpoint) {
                    if connecting && result.is_ok() {
                        (*ptr).link = None;
                        if (*ptr).current == Some(&endpoint) {
                            EndDialog(hwnd, 0);
                        } else if endpoint.save((*ptr).home).is_ok() {
                            (*ptr).saved = Some(endpoint);
                            EndDialog(hwnd, 1);
                        } else {
                            (*ptr).verified = Some(endpoint);
                            text(hwnd, IDOK, "保存");
                            text(
                                hwnd,
                                STATUS,
                                "登记成功，地址保存失败，请检查目录权限后重试。",
                            );
                        }
                        return 1;
                    }
                    text(
                        hwnd,
                        STATUS,
                        match result {
                            Ok(()) => {
                                (*ptr).verified = Some(endpoint);
                                "连接成功，剪桥 1.0 服务与地址一致。"
                            }
                            Err(Error::Invalid) => "响应无效或服务器公布的地址不一致，请核对地址。",
                            Err(Error::Upgrade) => "未找到剪桥 1.0 服务，请检查部署和版本。",
                            Err(Error::Auth) if connecting => {
                                "地址已失效或已绑定其他电脑，请检查部署状态。"
                            }
                            Err(Error::Blocked) if connecting => {
                                "无法读取本机设备身份，请检查目录权限。"
                            }
                            Err(Error::Limited) => "请求过于频繁，请稍后再试。",
                            Err(_) => "连接失败，请检查网络、地址、证书和服务配置。",
                        },
                    );
                }
            }
            _ => return 0,
        }
        1
    }
}
