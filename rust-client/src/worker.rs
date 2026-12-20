use crate::{
    native::{Clipboard, Https},
    ui::{Command, Notice, PAUSED},
};
use clipbridge::desktop::{PairStatus, ReceiveState};
use clipbridge::{Board, DeliveryGuard, Error, State, Transport, Upload, ordinary};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::Ordering,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

fn paused() -> bool {
    PAUSED.load(Ordering::SeqCst)
}

fn invite(api: &Https) -> Result<Notice, Error> {
    let start = Instant::now();
    let v: Value = api.post("pair/invite", json!({}))?;
    let ticket = v["ticket"].as_str().ok_or(Error::Invalid)?;
    let pin = v["pin"].as_str().ok_or(Error::Invalid)?;
    let ms = v["remainingMs"].as_u64().ok_or(Error::Invalid)?;
    if ticket.len() != 32
        || !ticket
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        || pin.len() != 6
        || !pin.bytes().all(|c| c.is_ascii_digit())
        || ms > 90000
        || start.elapsed().as_millis() + 1000 >= ms as u128
    {
        return Err(Error::Invalid);
    }
    Ok(Notice::Invite {
        ticket: ticket.into(),
        pin: pin.into(),
        seconds: ((ms - start.elapsed().as_millis() as u64) / 1000) as u32,
    })
}

pub fn run(
    hwnd: isize,
    api: Https,
    rx: Receiver<Command>,
    tx: Sender<Notice>,
    wake: Sender<Command>,
    copy_queued: Arc<std::sync::atomic::AtomicU32>,
) {
    let notify = |n| {
        if tx.send(n).is_ok() {
            unsafe {
                PostMessageW(hwnd as _, WM_APP + 42, 0, 0);
            }
        }
    };
    let status = |s: &str| notify(Notice::Status(s.into()));
    let connection = |s: &str| notify(Notice::Connection(s.into()));
    let b = Clipboard { hwnd };
    // Only the read-only wait can overlap a mutation. Do not open another wait
    // until the worker has processed the previous result.
    let (watch, requests) = mpsc::channel::<Option<State>>();
    let stream = api.clone();
    thread::spawn(move || {
        for cursor in requests {
            let event = stream.state(cursor.as_ref());
            if wake.send(Command::Wake(event)).is_err() {
                break;
            }
        }
    });
    let mut waiting = false;
    let mut ready = None;
    let mut cursor: Option<State> = None;
    let mut guard = DeliveryGuard::default();
    let mut pending: Option<(Upload, bool)> = None;
    let mut attempts = 0;
    let mut retry = Instant::now();
    let mut next = retry;
    let mut failures = 0;
    let mut local = ReceiveState::new(b.sequence());
    let mut active = false;
    loop {
        let now = Instant::now();
        if active && !paused() && !waiting && ready.is_none() && now >= next {
            if watch.send(cursor.clone()).is_err() {
                break;
            }
            waiting = true;
        }
        // A single command channel also receives wait completions (see below).
        let delay = if active && !waiting && (ready.is_none() || pending.is_none()) {
            next.saturating_duration_since(now)
        } else {
            Duration::from_secs(3600)
        };
        let delay = if pending.is_some() {
            delay.min(retry.saturating_duration_since(now))
        } else {
            delay
        };
        match rx.recv_timeout(delay) {
            Ok(Command::RecallHistory { sequence, text }) => {
                if sequence != b.sequence() || !ordinary(&text) {
                    notify(Notice::HistoryStatus("剪贴板已变化，未覆盖新内容".into()));
                    continue;
                }
                match b.write_local(sequence, &text, true) {
                    Ok(written) => {
                        pending = None;
                        local.baseline = written;
                        guard.own = Some(written);
                        local.protected = true;
                        ready = None;
                        notify(Notice::HistoryStatus("已复制到本机剪贴板".into()));
                    }
                    Err(Error::Changed) => {
                        notify(Notice::HistoryStatus("剪贴板已变化，未覆盖新内容".into()));
                    }
                    Err(_) => notify(Notice::HistoryStatus("复制失败，请重试".into())),
                }
                continue;
            }
            Ok(Command::Copy) => {
                let seq = copy_queued.swap(0, Ordering::AcqRel);
                if !active || paused() {
                    continue;
                }
                if seq != b.sequence() {
                    continue;
                }
                local.baseline = seq;
                if seq == 0 || guard.own == Some(seq) {
                    continue;
                }
                if let Ok(text) = b.read(seq)
                    && ordinary(&text)
                    && !paused()
                    && b.sequence() == seq
                {
                    notify(Notice::HistoryText(text));
                }
                local.copied(seq);
                pending = Some((
                    Upload::new(seq, true, cursor.as_ref().map(|s| s.epoch.clone())),
                    false,
                ));
                retry = Instant::now() + Duration::from_millis(120);
                attempts = 0;
                continue;
            }
            Ok(Command::Pause(p)) => {
                active = !p;
                ready = None;
                pending = None;
                cursor = None;
                local.protected |= clipbridge::changed_while_paused(local.baseline, b.sequence());
                local.baseline = b.sequence();
                next = Instant::now();
                connection(if p { "已暂停" } else { "正在连接…" });
                status(if p {
                    "暂停期间的复制不会补发"
                } else {
                    "等待新的复制"
                });
                continue;
            }
            Ok(Command::Wake(event)) => {
                waiting = false;
                if !active || paused() {
                    continue;
                }
                ready = Some(event);
            }
            Ok(Command::Pair) => {
                match invite(&api) {
                    Ok(n) => notify(n),
                    Err(e) => notify(Notice::InviteFailed(e.message().into())),
                }
                continue;
            }
            Ok(Command::PairStatus) => {
                let paired = api.post::<PairStatus>("pair/status", json!({}));
                notify(Notice::PairState(paired));
                continue;
            }
            Ok(Command::Revoke) => {
                pending = None;
                match api.post::<Value>("pair/revoke", json!({})) {
                    Ok(v) if v["revoked"] == true => {
                        cursor = None;
                        status("已撤销手机授权");
                        notify(Notice::PairState(Ok(PairStatus {
                            paired: false,
                            inviting: false,
                            invite_state: None,
                        })));
                    }
                    _ => {
                        notify(Notice::PairState(Err(Error::Offline)));
                        status("撤销未确认，请检查连接并重试");
                    }
                }
                continue;
            }
            Ok(cmd) if active && !paused() => {
                let seq = match cmd {
                    Command::Swap(s) | Command::Send(s) | Command::Pull(s) => s,
                    _ => unreachable!(),
                };
                if seq != b.sequence() {
                    continue;
                }
                local.baseline = seq;
                if matches!(cmd, Command::Pull(_)) {
                    pending = None;
                    match pull(&b, &api, &mut guard, seq) {
                        Ok(msg) => {
                            status(msg);
                            if let Some(own) = guard.own.filter(|&own| own == b.sequence()) {
                                local.baseline = own;
                                local.protected = false;
                            }
                        }
                        Err(e) => status(e.message()),
                    }
                } else {
                    local.protected = true;
                    pending = Some((
                        Upload::new(seq, false, cursor.as_ref().map(|s| s.epoch.clone())),
                        matches!(cmd, Command::Swap(_)),
                    ));
                    retry = Instant::now();
                    attempts = 0;
                }
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            _ => (),
        }
        if !active || paused() {
            continue;
        }
        if pending.is_some() {
            if Instant::now() < retry {
                continue;
            }
            let (mut upload, swap) = pending.take().unwrap();
            let mut result = upload.send(&b, &api, paused);
            if result == Err(Error::Blocked) && upload.auto {
                // This probe contains no clipboard text. Older delayed notices
                // must not replace a local copy made after the phone published.
                match api.receive_boundary() {
                    Ok(boundary) => local.upload_skipped(boundary),
                    Err(error) => result = Err(error),
                }
            }
            local.upload_finished(result);
            match result {
                Ok(sent) => {
                    if swap {
                        match pull(&b, &api, &mut guard, upload.seq) {
                            Ok(msg) => {
                                status(msg);
                                if let Some(own) = guard.own.filter(|&own| own == b.sequence()) {
                                    local.baseline = own;
                                }
                            }
                            Err(e) => status(e.message()),
                        }
                    } else {
                        status(if sent {
                            "已发送，五分钟内有效"
                        } else {
                            "内容相同，未重复发布"
                        });
                    }
                }
                Err(e) => {
                    status(if e == Error::Blocked && upload.auto {
                        "电脑内容未自动上传，仍可接收手机文本"
                    } else {
                        e.message()
                    });
                    if e.retry() {
                        retry = Instant::now() + e.delay(attempts);
                        attempts += 1;
                        pending = Some((upload, swap));
                    }
                }
            }
            if pending.is_some() {
                continue;
            }
        }
        if let Some(result) = ready.take() {
            let result = result.and_then(|s| {
                connection("已连接");
                if s.id != 0 && cursor.as_ref() != Some(&s) {
                    if !local.can_receive(b.sequence(), &s, guard.written.as_ref()) {
                        status("已保留本机内容，手机文本未覆盖电脑剪贴板；可在窗口中选择“仅接收”");
                    } else {
                        guard.receive(&b, &api, &s, local.baseline, false, paused)?;
                        if guard.own == Some(b.sequence()) {
                            local.baseline = b.sequence();
                            local.protected = false;
                        }
                        status("已接收，可直接粘贴");
                    }
                }
                cursor = Some(s);
                Ok(())
            });
            match result {
                Ok(()) => {
                    next = Instant::now();
                    failures = 0;
                }
                Err(e) => {
                    if e == Error::Changed {
                        status(e.message())
                    } else {
                        connection(e.message())
                    }
                    next = Instant::now() + e.delay(failures);
                    failures += 1;
                    cursor = None;
                }
            }
        }
    }
}

fn pull(
    b: &Clipboard,
    api: &Https,
    guard: &mut DeliveryGuard,
    seq: u32,
) -> Result<&'static str, Error> {
    let state = api.state(None)?;
    if state.id == 0 {
        return Ok("手机没有待接收的内容");
    }
    guard.receive(b, api, &state, seq, true, paused)?;
    Ok("已接收，可直接粘贴")
}
