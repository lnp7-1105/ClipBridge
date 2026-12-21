//! App dialogs use real buttons so Tab, Enter and Escape work on Windows.
use crate::{
    native::wide,
    setup::{CLOUD, MIST, draw_item, label, make_fonts, panel, text},
    ui::{INK, MUTED, TEAL, WHITE, app_icon},
};
use std::{
    mem::zeroed,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::DRAWITEMSTRUCT, HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

struct Prompt<'a> {
    title: &'a str,
    detail: &'a str,
    rows: &'a [(&'a str, &'a str)],
    accept: &'a str,
    cancel: &'a str,
    fonts: [HFONT; 4],
    lines: Vec<String>,
}

pub fn ask(
    owner: HWND,
    title: &str,
    detail: &str,
    rows: &[(&str, &str)],
    accept: &str,
    cancel: &str,
) -> bool {
    let mut prompt = Prompt {
        title,
        detail,
        rows,
        accept,
        cancel,
        fonts: [null_mut(); 4],
        lines: Vec::new(),
    };
    unsafe {
        let result = DialogBoxParamW(
            GetModuleHandleW(null()),
            103usize as *const u16,
            owner,
            Some(proc),
            (&mut prompt as *mut Prompt) as isize,
        );
        for f in prompt.fonts {
            if !f.is_null() {
                DeleteObject(f);
            }
        }
        result == IDOK as isize
    }
}

pub fn info(owner: HWND, title: &str, detail: &str) {
    ask(owner, title, detail, &[], "知道了", "");
}

unsafe fn layout(hwnd: HWND, p: *mut Prompt, suggested: Option<RECT>) {
    unsafe {
        let dpi = GetDpiForWindow(hwnd) as i32;
        let px = |v: i32| v * dpi / 96;
        let mut fonts = make_fonts(dpi);
        if (*p).detail.contains('\\') {
            DeleteObject(fonts[1]);
            fonts[1] = crate::setup::ui_font(16, false, dpi, true);
        }
        for f in std::mem::replace(&mut (*p).fonts, fonts) {
            if !f.is_null() {
                DeleteObject(f);
            }
        }
        // Wrap even an unbroken origin or export path. Never ellipsize a trust decision.
        let dc = GetDC(hwnd);
        let prev = SelectObject(dc, fonts[1]);
        let mut lines = Vec::new();
        for paragraph in (*p).detail.lines() {
            let mut line = String::new();
            for c in paragraph.chars() {
                line.push(c);
                let mut size: SIZE = zeroed();
                let buf = wide(&line);
                GetTextExtentPoint32W(dc, buf.as_ptr(), buf.len() as i32 - 1, &mut size);
                if size.cx > px(458) {
                    line.pop();
                    lines.push(std::mem::take(&mut line));
                    line.push(c);
                }
            }
            lines.push(line);
        }
        SelectObject(dc, prev);
        ReleaseDC(hwnd, dc);
        (*p).lines = lines;
        let h = 194 + (*p).lines.len() as i32 * 24 + (&(*p).rows).len() as i32 * 62;
        let mut wr = zeroed();
        let mut cr: RECT = zeroed();
        GetWindowRect(hwnd, &mut wr);
        GetClientRect(hwnd, &mut cr);
        let w = px(548) + wr.right - wr.left - cr.right;
        let height = px(h) + wr.bottom - wr.top - cr.bottom;
        let center = suggested.unwrap_or(wr);
        SetWindowPos(
            hwnd,
            null_mut(),
            (center.left + center.right - w) / 2,
            (center.top + center.bottom - height) / 2,
            w,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        for (id, x, width) in [(IDCANCEL, 252, 114), (IDOK, 378, 146)] {
            SetWindowPos(
                GetDlgItem(hwnd, id),
                null_mut(),
                px(x),
                px(h - 64),
                px(width),
                px(42),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    unsafe {
        if msg == WM_INITDIALOG {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, lp);
        }
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Prompt;
        if p.is_null() {
            return 0;
        }
        match msg {
            WM_INITDIALOG => {
                SetWindowTextW(hwnd, wide(&format!("剪桥 · {}", (*p).title)).as_ptr());
                text(hwnd, IDOK, (*p).accept);
                let single = (&(*p).cancel).is_empty();
                if single {
                    ShowWindow(GetDlgItem(hwnd, IDCANCEL), SW_HIDE);
                } else {
                    text(hwnd, IDCANCEL, (*p).cancel);
                }
                layout(hwnd, p, None);
                SendMessageW(
                    hwnd,
                    DM_SETDEFID,
                    if single { IDOK } else { IDCANCEL } as usize,
                    0,
                );
            }
            WM_DPICHANGED => layout(hwnd, p, Some(*(lp as *const RECT))),
            WM_COMMAND if matches!((wp & 65535) as i32, IDOK | IDCANCEL) => {
                EndDialog(hwnd, (wp & 65535) as isize);
            }
            WM_CLOSE => {
                EndDialog(hwnd, IDCANCEL as isize);
            }
            WM_ERASEBKGND => return 1,
            WM_DRAWITEM => draw_item(&*(lp as *const DRAWITEMSTRUCT), (*p).fonts),
            WM_PAINT => {
                let mut ps = zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                let p = &*p;
                let dpi = GetDpiForWindow(hwnd) as i32;
                let px = |v: i32| v * dpi / 96;
                let rect = |x, y, w, h| RECT {
                    left: px(x),
                    top: px(y),
                    right: px(x + w),
                    bottom: px(y + h),
                };
                let mut client = zeroed();
                GetClientRect(hwnd, &mut client);
                panel(dc, client, 0, CLOUD);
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
                label(dc, rect(76, 16, 440, 44), p.fonts[3], INK, p.title, DT_LEFT);
                let detail_h = 32 + p.lines.len() as i32 * 24;
                panel(dc, rect(24, 76, 500, detail_h), px(28), MIST);
                for (i, line) in p.lines.iter().enumerate() {
                    label(
                        dc,
                        rect(44, 92 + i as i32 * 24, 462, 24),
                        p.fonts[1],
                        TEAL,
                        line,
                        DT_LEFT,
                    );
                }
                let y = 76 + detail_h;
                if !p.rows.is_empty() {
                    panel(
                        dc,
                        rect(24, y + 8, 500, p.rows.len() as i32 * 62),
                        px(28),
                        WHITE,
                    );
                    for (i, (title, body)) in p.rows.iter().enumerate() {
                        let top = y + 16 + i as i32 * 62;
                        label(dc, rect(44, top, 460, 22), p.fonts[2], INK, title, DT_LEFT);
                        label(
                            dc,
                            rect(44, top + 23, 460, 22),
                            p.fonts[0],
                            MUTED,
                            body,
                            DT_LEFT,
                        );
                    }
                }
                EndPaint(hwnd, &ps);
            }
            _ => return 0,
        }
        1
    }
}
