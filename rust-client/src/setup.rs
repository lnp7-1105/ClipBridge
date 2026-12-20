//! Modal configuration. The test thread owns only a candidate address.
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
        Controls::{DRAWITEMSTRUCT, EM_SETCUEBANNER, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED},
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{EnableWindow, GetFocus},
        WindowsAndMessaging::*,
    },
};

const ADDRESS: i32 = 1001;
const STATUS: i32 = 1002;
const HELP: i32 = 1003;
const TEST: i32 = 1004;
const LABEL: i32 = 1005;
const TIP: &str = "测试连接时不会发送设备授权或剪贴板内容。";
const CLOUD: u32 = rgb(241, 246, 247);
const MIST: u32 = rgb(222, 246, 241);
const ERROR: u32 = rgb(176, 68, 22);

struct Dialog<'a> {
    home: &'a Path,
    current: Option<&'a Endpoint>,
    saved: Option<Endpoint>,
    check: Option<thread::JoinHandle<(Endpoint, Result<(), Error>)>>,
    verified: Option<Endpoint>,
    fonts: [HFONT; 4],
}

pub fn configure(owner: HWND, home: &Path, current: Option<&Endpoint>) -> Option<Endpoint> {
    let mut dialog = Dialog {
        home,
        current,
        saved: None,
        check: None,
        verified: None,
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
            MessageBoxW(
                owner,
                wide("无法打开服务器设置。").as_ptr(),
                wide("剪桥").as_ptr(),
                MB_ICONERROR,
            );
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

fn text(hwnd: HWND, id: i32, value: &str) {
    unsafe {
        SetDlgItemTextW(hwnd, id, wide(value).as_ptr());
        InvalidateRect(GetDlgItem(hwnd, id), null(), 0);
    }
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
        let mut fonts = [null_mut(); 4];
        for (font, (size, weight)) in
            fonts
                .iter_mut()
                .zip([(14, 400), (16, 400), (15, 600), (22, 600)])
        {
            *font = CreateFontW(
                -px(size),
                0,
                0,
                0,
                weight,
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
        }
        let old = std::mem::replace(&mut (*dialog).fonts, fonts);
        SendDlgItemMessageW(hwnd, ADDRESS, WM_SETFONT, fonts[1] as usize, 1);
        for f in old {
            if !f.is_null() {
                DeleteObject(f);
            }
        }
        for (id, x, y, w, h) in [
            (LABEL, 44, 93, 132, 24),
            (ADDRESS, 57, 137, 412, 24),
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

fn panel(dc: HDC, r: RECT, diameter: i32, fill: u32) {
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

fn label(dc: HDC, mut r: RECT, font: HFONT, color: u32, value: &str, align: u32) {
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
        label(
            dc,
            rect(176, 93, 306, 24),
            fonts[0],
            MUTED,
            "示例  https://sync.example.org:8443",
            DT_RIGHT,
        );
        let focus = GetFocus() == GetDlgItem(hwnd, ADDRESS);
        panel(
            dc,
            rect(44, 126, 438, 46),
            px(20),
            if focus { TEAL } else { rgb(184, 205, 209) },
        );
        let n = if focus { 2 } else { 1 };
        panel(
            dc,
            rect(44 + n, 126 + n, 438 - 2 * n, 46 - 2 * n),
            px(20 - 2 * n),
            WHITE,
        );
        EndPaint(hwnd, &ps);
    }
}

fn draw_item(item: &DRAWITEMSTRUCT, fonts: [HFONT; 4]) {
    unsafe {
        let dc = item.hDC;
        let mut r = item.rcItem;
        let id = item.CtlID as i32;
        let mut buf = [0; 160];
        let n = GetWindowTextW(item.hwndItem, buf.as_mut_ptr(), buf.len() as i32);
        let title = String::from_utf16_lossy(&buf[..n as usize]);
        let dpi = GetDpiForWindow(item.hwndItem) as i32;
        let px = |v: i32| v * dpi / 96;
        let bg = if matches!(id, LABEL | STATUS) {
            WHITE
        } else {
            CLOUD
        };
        panel(dc, r, 0, bg);
        match id {
            LABEL => label(dc, r, fonts[2], INK, &title, DT_LEFT),
            HELP => label(dc, r, fonts[0], MUTED, &title, DT_LEFT),
            STATUS => {
                let color = if title == TIP {
                    MUTED
                } else if title.starts_with("连接成功") || title.starts_with("正在") {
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
                        TEST => (MIST, TEAL),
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

fn input(hwnd: HWND) -> Option<Endpoint> {
    // One extra character beyond the longest legal URL, plus the terminator.
    let mut buf = [0; 270];
    let len = unsafe { GetDlgItemTextW(hwnd, ADDRESS, buf.as_mut_ptr(), buf.len() as i32) };
    Endpoint::parse(&String::from_utf16(&buf[..len as usize]).ok()?)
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
                    wide("输入 HTTPS 地址，端口可选").as_ptr() as isize,
                );
                if let Some(current) = (*ptr).current {
                    text(hwnd, ADDRESS, &current.origin());
                    text(hwnd, HELP, "同步已暂停。更换地址后，请重新打开剪桥。");
                    text(hwnd, IDOK, "完成");
                } else {
                    text(hwnd, HELP, "首次部署可先保存，再从托盘菜单导出电脑指纹。");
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
                if id == ADDRESS && matches!((wp >> 16) as u32, EN_SETFOCUS | EN_KILLFOCUS) =>
            {
                InvalidateRect(hwnd, null(), 0);
            }
            WM_CLOSE => {
                EndDialog(hwnd, 0);
            }
            WM_COMMAND if id == IDCANCEL => {
                EndDialog(hwnd, 0);
            }
            WM_COMMAND if id == ADDRESS && (wp >> 16) as u32 == EN_CHANGE => {
                (*ptr).verified = None;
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
                }
                text(hwnd, STATUS, TIP);
            }
            WM_COMMAND if id == IDOK || id == TEST => {
                let Some(endpoint) = input(hwnd) else {
                    text(hwnd, STATUS, "请输入 HTTPS 域名，去掉路径、空格和参数。");
                    return 1;
                };
                if id == TEST {
                    if (*ptr).check.is_some() {
                        return 1;
                    }
                    (*ptr).verified = None;
                    let task = thread::Builder::new().spawn(move || {
                        let result = Https::health(&endpoint);
                        (endpoint, result)
                    });
                    if let Ok(task) = task
                        && SetTimer(hwnd, 1, 100, None) != 0
                    {
                        (*ptr).check = Some(task);
                        EnableWindow(GetDlgItem(hwnd, TEST), 0);
                        text(hwnd, STATUS, "正在测试 HTTPS 连接…");
                    } else {
                        text(hwnd, STATUS, "无法启动测试，请重试。");
                    }
                } else if (*ptr).current == Some(&endpoint) {
                    EndDialog(hwnd, 0);
                } else {
                    if (*ptr).verified.as_ref() != Some(&endpoint) {
                        let warning = format!(
                            "尚未确认此服务可用。只保存你信任的地址。\n\n{}\n\n仍要保存吗？",
                            endpoint.origin()
                        );
                        if MessageBoxW(
                            hwnd,
                            wide(&warning).as_ptr(),
                            wide("剪桥 · 确认地址").as_ptr(),
                            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
                        ) != IDYES
                        {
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
                EnableWindow(GetDlgItem(hwnd, TEST), 1);
                let Ok((endpoint, result)) = task.join() else {
                    text(hwnd, STATUS, "测试未完成，请重试。");
                    return 1;
                };
                if input(hwnd).as_ref() == Some(&endpoint) {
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
