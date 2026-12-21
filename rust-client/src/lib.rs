//! Portable clipboard policy and protocol checks. No clipboard data is logged.
use sha2::{Digest, Sha256};
pub mod desktop;
pub mod endpoint;

pub fn fingerprint(credential: &str) -> String {
    format!("cbw1-{:x}", Sha256::digest(credential.as_bytes()))
}

pub const MAX_UPLOAD_BYTES: usize = 1024 * 1024;

pub fn short(s: &str) -> bool {
    !s.is_empty() && !s.contains('\0') && s.len() <= MAX_UPLOAD_BYTES
}

pub fn changed_while_paused(before: u32, after: u32) -> bool {
    before == 0 || after == 0 || before != after
}

// The local history keeps its conservative display policy independently of transfer.
pub fn safe_local_text(text: &str, credential: &str) -> bool {
    short(text) && !text.contains(credential) && !text.contains("#cb-connect=")
}

pub fn ordinary(s: &str) -> bool {
    if !short(s) || s.contains('.') || [12, 15, 18, 21, 24].contains(&s.split_whitespace().count())
    {
        return false;
    }
    let lower = s.to_lowercase();
    if [
        "pass",
        "secret",
        "token",
        "credential",
        "private",
        "key",
        "auth",
        "login",
        "otp",
        "code",
        "pin",
        "seed",
        "recovery",
        "mnemonic",
        "bearer",
        "cookie",
        "account",
        "verification",
        "wallet",
        "confidential",
        "密语",
        "口令",
        "密钥",
        "私钥",
        "公钥",
        "验证码",
        "动态码",
        "校验码",
        "授权",
        "秘密",
        "机密",
        "助记",
        "恢复词",
        "账号",
        "账户",
        "身份证",
        "银行卡",
        "登录",
        "令牌",
        "凭据",
        "敏感",
        "隐私",
        "保密",
        "密码",
        "口訣",
        "密碼",
        "驗證",
        "金鑰",
    ]
    .iter()
    .any(|w| lower.contains(w))
    {
        return false;
    }
    let mut han = 0;
    let mut words = 0;
    for word in s
        .split(|ch: char| {
            if ('\u{4e00}'..='\u{9fff}').contains(&ch) {
                han += 1;
                true
            } else {
                " \n\r\t，。！、？；,?!".contains(ch)
            }
        })
        .filter(|s| !s.is_empty())
    {
        if word.len() > 18
            || !word.bytes().all(|c| c.is_ascii_alphabetic())
            || word[1..].bytes().any(|c| c.is_ascii_uppercase())
        {
            return false;
        }
        words += 1;
    }
    han >= 2 || (words >= 2 && ![12, 15, 18, 21, 24].contains(&words))
}

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Offline,
    Auth,
    PendingApproval,
    Limited,
    Upgrade,
    Invalid,
    Stale,
    Busy,
    Changed,
    Blocked,
}
impl Error {
    pub fn retry(self) -> bool {
        matches!(self, Self::Offline | Self::Limited | Self::Busy)
    }
    pub fn delay(self, n: u32) -> Duration {
        Duration::from_secs(match self {
            Self::Limited | Self::Auth | Self::Upgrade => 60,
            _ => 1 << n.min(5),
        })
    }
    pub fn message(self) -> &'static str {
        match self {
            Self::Offline => "网络或证书异常，正在重连",
            Self::PendingApproval => "正在等待管理员确认电脑编号",
            Self::Auth => "授权失效，请核对电脑指纹登记",
            Self::Limited => "服务限流，一分钟后重试",
            Self::Upgrade => "需升级常驻服务端，自动同步不可用",
            Self::Stale => "会话或内容已变化，请重新操作",
            Self::Invalid => "响应格式异常，已停止本次同步",
            Self::Busy => "剪贴板正忙，稍后重试",
            Self::Changed => "已保留本机新复制的内容",
            Self::Blocked => "已跳过不适合上传的内容",
        }
    }
}

pub trait Transport {
    fn request(&self, route: &str, body: &[u8]) -> Result<Vec<u8>, Error>;
    fn post<T: DeserializeOwned>(&self, route: &str, body: Value) -> Result<T, Error> {
        let encoded = Zeroizing::new(serde_json::to_vec(&body).map_err(|_| Error::Invalid)?);
        if encoded.len() > MAX_UPLOAD_BYTES {
            return Err(Error::Blocked);
        }
        let result = Zeroizing::new(self.request(route, &encoded)?);
        serde_json::from_slice(&result).map_err(|_| Error::Invalid)
    }
    fn state(&self, wait: Option<&State>) -> Result<State, Error> {
        let state: State = match wait {
            Some(cursor) => self.post("v3/wait", json!(cursor))?,
            None => self.post("v3/state", json!({}))?,
        };
        state.validated()
    }
    fn receive_boundary(&self) -> Result<State, Error> {
        self.post::<State>("v3/boundary", json!({}))?.validated()
    }
}
pub trait Board {
    fn sequence(&self) -> u32;
    fn read(&self, seq: u32) -> Result<String, Error>;
    fn write(&self, seq: u32, text: &str) -> Result<u32, Error>;
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub epoch: String,
    pub id: u64,
    pub conflict: bool,
}
impl State {
    fn validated(self) -> Result<Self, Error> {
        if self.epoch.len() != 36
            || !self
                .epoch
                .bytes()
                .all(|c| c.is_ascii_hexdigit() || c == b'-')
            || self.id > 9007199254740991
        {
            return Err(Error::Invalid);
        }
        Ok(self)
    }
    fn target(&self) -> Value {
        json!({"epoch":self.epoch,"id":self.id})
    }
    pub fn same(&self, other: &Self) -> bool {
        self.epoch == other.epoch && self.id == other.id
    }
}
#[derive(Deserialize)]
struct Permit {
    session: String,
}
#[derive(Deserialize)]
struct Sent {
    published: bool,
}
#[derive(Deserialize)]
struct Delivery {
    id: u64,
    text: String,
    #[serde(rename = "remainingMs")]
    remaining_ms: u64,
}
#[derive(Deserialize)]
struct Ack {
    accepted: bool,
}

pub struct Upload {
    pub seq: u32,
    pub auto: bool,
    started: Instant,
    epoch: Option<String>,
    permit: Option<String>,
}
impl Upload {
    pub fn new(seq: u32, auto: bool, epoch: Option<String>) -> Self {
        Self {
            seq,
            auto,
            started: Instant::now(),
            epoch,
            permit: None,
        }
    }
    fn valid(&self, b: &impl Board, paused: &impl Fn() -> bool) -> Result<(), Error> {
        if self.started.elapsed() >= Duration::from_secs(300)
            || self.seq == 0
            || b.sequence() != self.seq
            || paused()
        {
            Err(Error::Changed)
        } else {
            Ok(())
        }
    }
    pub fn send(
        &mut self,
        b: &impl Board,
        api: &impl Transport,
        paused: impl Fn() -> bool,
    ) -> Result<bool, Error> {
        self.valid(b, &paused)?;
        let before = Zeroizing::new(b.read(self.seq)?);
        if !short(&before) {
            return Err(Error::Blocked);
        }
        if self.epoch.is_none() {
            self.epoch = Some(api.state(None)?.epoch)
        }
        if self.permit.is_none() {
            let ready: Permit = api.post("v3/ready", json!({"epoch":self.epoch}))?;
            if ready.session.len() != 32 || !ready.session.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(Error::Invalid);
            }
            self.permit = Some(ready.session);
        }
        self.valid(b, &paused)?;
        if b.read(self.seq)? != *before {
            return Err(Error::Changed);
        }
        self.valid(b, &paused)?;
        let result: Sent = api.post(
            "v3/send",
            json!({"epoch":self.epoch,"session":self.permit,"text":before.as_str()}),
        )?;
        Ok(result.published)
    }
}

#[derive(Default)]
pub struct DeliveryGuard {
    pub own: Option<u32>,
    pub written: Option<State>,
}
impl DeliveryGuard {
    pub fn receive(
        &mut self,
        b: &impl Board,
        api: &impl Transport,
        state: &State,
        seq: u32,
        manual: bool,
        paused: impl Fn() -> bool,
    ) -> Result<(), Error> {
        if state.id == 0 {
            return Err(Error::Stale);
        }
        if !self.written.as_ref().is_some_and(|s| s.same(state)) {
            if !manual && state.conflict {
                return Err(Error::Changed);
            }
            if paused() || seq == 0 || b.sequence() != seq {
                return Err(Error::Changed);
            }
            let start = Instant::now();
            let delivery: Delivery = api.post(
                if manual {
                    "v3/receive"
                } else {
                    "v3/auto-receive"
                },
                state.target(),
            )?;
            if delivery.id != state.id || !short(&delivery.text) || delivery.remaining_ms > 300000 {
                return Err(Error::Invalid);
            }
            if start.elapsed() >= Duration::from_millis(delivery.remaining_ms) {
                return Err(Error::Stale);
            }
            if paused() || b.sequence() != seq {
                return Err(Error::Changed);
            }
            self.own = Some(b.write(seq, &delivery.text)?);
            self.written = Some(state.clone());
        }
        let ack: Ack = api.post("v3/ack", state.target())?;
        if !ack.accepted {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    struct TestBoard {
        seq: Cell<u32>,
        writes: Cell<u32>,
        text: &'static str,
    }
    impl Board for TestBoard {
        fn sequence(&self) -> u32 {
            self.seq.get()
        }
        fn read(&self, _: u32) -> Result<String, Error> {
            Ok(self.text.into())
        }
        fn write(&self, seq: u32, text: &str) -> Result<u32, Error> {
            assert_eq!(seq, self.sequence());
            assert_eq!(text, "手机新内容");
            self.writes.set(self.writes.get() + 1);
            self.seq.set(seq + 1);
            Ok(seq + 1)
        }
    }
    fn board() -> TestBoard {
        TestBoard {
            seq: Cell::new(8),
            writes: Cell::new(0),
            text: "电脑新内容",
        }
    }
    fn state() -> State {
        State {
            epoch: "0".repeat(36),
            id: 42,
            conflict: false,
        }
    }
    struct Mock<F>(F);
    impl<F: Fn(&str, Value) -> Result<Value, Error>> Transport for Mock<F> {
        fn request(&self, path: &str, body: &[u8]) -> Result<Vec<u8>, Error> {
            (self.0)(path, serde_json::from_slice(body).unwrap())
                .map(|v| serde_json::to_vec(&v).unwrap())
        }
    }
    fn mock(f: impl Fn(&str, Value) -> Result<Value, Error>) -> impl Transport {
        Mock(f)
    }
    #[test]
    fn oversized_json_never_reaches_transport() {
        let api = mock(|_, _| panic!("oversized request reached the network"));
        for text in ["a".repeat(MAX_UPLOAD_BYTES), "\n".repeat(MAX_UPLOAD_BYTES / 2)] {
            assert!(short(&text));
            let result: Result<Value, Error> = api.post("v3/send", json!({"text": text}));
            assert_eq!(result, Err(Error::Blocked));
            assert!(!Error::Blocked.retry());
        }
    }
    #[test]
    fn local_authorization_is_never_sent() {
        let key = "a".repeat(64);
        assert!(!safe_local_text(&key, &key));
        assert!(!safe_local_text(&format!("before {key} after"), &key));
        assert!(safe_local_text(&"b".repeat(64), &key));
    }
    #[test]
    fn conservative_prose() {
        assert!(!ordinary("internal.example.com"));
        assert!(!ordinary(&"云 ".repeat(12)));
        for s in ["明天一起开会", "Hello world", "普通文本\r\n下一行"] {
            assert!(ordinary(s))
        }
        for s in [
            "",
            "    ",
            "123456",
            "验证码",
            "☂",
            "a\0b",
            "password",
            "密钥内容",
            "auth header",
            "aBcdE",
            "账号",
            "ABCD-1234",
            "ssh-rsa",
            "https://example.org",
            "a@b.com",
            "hello\u{200b} world",
            "word ".repeat(12).as_str(),
        ] {
            assert!(!ordinary(s))
        }
        assert!(short(&"🌉".repeat(1000)));
        assert!(short(&"🌉".repeat(24000)));
        assert!(!short(&"a".repeat(MAX_UPLOAD_BYTES + 1)));
    }
    #[test]
    fn resume_requires_stable_revision() {
        assert!(changed_while_paused(3, 4));
        assert!(changed_while_paused(0, 0));
        assert!(!changed_while_paused(3, 3));
    }
    #[test]
    fn expired_paused_or_unknown_never_upload() {
        let b = board();
        let api = mock(|_, _| panic!("unexpected network"));
        let mut upload = Upload::new(8, true, None);
        assert_eq!(upload.send(&b, &api, || true), Err(Error::Changed));
        upload.started -= Duration::from_secs(300);
        assert_eq!(upload.send(&b, &api, || false), Err(Error::Changed));
        let blocked = TestBoard {
            text: "invalid\0text",
            ..board()
        };
        assert_eq!(
            Upload::new(8, true, None).send(&blocked, &api, || false),
            Err(Error::Blocked)
        );
    }
    #[test]
    fn automatic_upload_includes_numbers_links_and_code() {
        for text in ["123456", "https://example.org", "let value = 1;", "hello"] {
            let b = TestBoard { text, ..board() };
            let api = mock(|path, body| match path {
                "v3/ready" => Ok(json!({"session":"b".repeat(32)})),
                "v3/send" => {
                    assert_eq!(body["text"], text);
                    Ok(json!({"published": true}))
                }
                _ => panic!("unexpected route"),
            });
            assert_eq!(Upload::new(8, true, Some(state().epoch)).send(&b, &api, || false), Ok(true));
        }
    }
    #[test]
    fn changed_during_preflight() {
        let b = board();
        let api = mock(|path, _| {
            assert_eq!(path, "v3/ready");
            b.seq.set(9);
            Ok(json!({"session":"b".repeat(32)}))
        });
        assert_eq!(
            Upload::new(8, true, Some(state().epoch)).send(&b, &api, || false),
            Err(Error::Changed)
        );
    }
    #[test]
    fn retry_reuses_permit_and_never_pulls() {
        let b = board();
        let calls = RefCell::new(vec![]);
        let api = mock(|path, body| {
            let mut trace = calls.borrow_mut();
            trace.push(path.to_string());
            match path {
                "v3/state" => Ok(json!(state())),
                "v3/ready" => Ok(json!({"session":"c".repeat(32)})),
                "v3/send" => {
                    assert!(body["session"] == "c".repeat(32) && body["text"] == b.text);
                    if trace.len() == 3 {
                        Err(Error::Offline)
                    } else {
                        Ok(json!({"published":true}))
                    }
                }
                _ => panic!("unexpected receive"),
            }
        });
        let mut u = Upload::new(8, true, None);
        assert_eq!(u.send(&b, &api, || false), Err(Error::Offline));
        assert!(u.send(&b, &api, || false).unwrap());
        assert_eq!(
            calls.borrow().as_slice(),
            ["v3/state", "v3/ready", "v3/send", "v3/send"]
        );
        assert_eq!(Error::Offline.delay(99).as_secs(), 32);
        assert_eq!(Error::Limited.delay(0).as_secs(), 60);
    }
    #[test]
    fn lost_ack_never_rewrites_or_echoes() {
        let b = board();
        let acks = Cell::new(0);
        let api = mock(|path, body| {
            assert!(body == state().target());
            match path {
                "v3/auto-receive" => {
                    assert_eq!(b.writes.get(), 0);
                    Ok(json!({"id":42,"remainingMs":300000,"text":"手机新内容"}))
                }
                "v3/ack" => {
                    assert_eq!(b.writes.get(), 1);
                    acks.set(acks.get() + 1);
                    if acks.get() == 1 {
                        Err(Error::Offline)
                    } else {
                        Ok(json!({"accepted":true}))
                    }
                }
                _ => panic!("unexpected operation"),
            }
        });
        let mut g = DeliveryGuard::default();
        assert_eq!(
            g.receive(&b, &api, &state(), 8, false, || false),
            Err(Error::Offline)
        );
        assert_eq!(g.own, Some(9));
        b.seq.set(10);
        g.receive(&b, &api, &state(), 10, false, || false).unwrap();
        assert_eq!((b.writes.get(), acks.get()), (1, 2))
    }
    #[test]
    fn phone_text_is_not_filtered_by_the_desktop_upload_rules() {
        struct IncomingBoard(Cell<u32>);
        impl Board for IncomingBoard {
            fn sequence(&self) -> u32 {
                self.0.get()
            }
            fn read(&self, _: u32) -> Result<String, Error> {
                Err(Error::Blocked)
            }
            fn write(&self, seq: u32, text: &str) -> Result<u32, Error> {
                assert_eq!(seq, self.sequence());
                assert!(!ordinary(text));
                self.0.set(seq + 1);
                Ok(seq + 1)
            }
        }
        for text in [
            "Hello world.",
            "会议时间 14:30",
            "https://example.org",
            "你好🙂",
        ] {
            let b = IncomingBoard(Cell::new(8));
            let mut local = desktop::ReceiveState::new(8);
            local.copied(8);
            local.upload_finished(Err(Error::Blocked));
            local.upload_skipped(State { id: 0, ..state() });
            assert!(local.can_receive(8, &state(), None));
            let api = mock(|path, _| match path {
                "v3/auto-receive" => Ok(json!({"id":42,"remainingMs":300000,"text":text})),
                "v3/ack" => Ok(json!({"accepted":true})),
                _ => panic!("incoming text must never be uploaded"),
            });
            let mut guard = DeliveryGuard::default();
            guard
                .receive(&b, &api, &state(), 8, false, || false)
                .unwrap();
            assert_eq!(guard.own, Some(9));
        }
    }
    #[test]
    fn copy_blocked_probe_then_delayed_wait_preserves_the_new_local_copy() {
        let b = TestBoard {
            text: "invalid\0text",
            ..board()
        };
        let old_phone = state();
        let later_phone = State { id: 43, ..state() };
        let api = mock(|path, _| match path {
            "v3/boundary" => Ok(json!(state())),
            "v3/auto-receive" => Ok(json!({"id":43,"remainingMs":300000,"text":"手机新内容"})),
            "v3/ack" => Ok(json!({"accepted":true})),
            _ => panic!("filtered desktop copy must never be uploaded"),
        });
        let mut local = desktop::ReceiveState::new(7);
        local.copied(8);
        let result = Upload::new(8, true, Some(state().epoch)).send(&b, &api, || false);
        assert_eq!(result, Err(Error::Blocked));
        local.upload_finished(result);
        local.upload_skipped(api.receive_boundary().unwrap());
        assert!(!local.can_receive(b.sequence(), &old_phone, None));
        assert_eq!(b.writes.get(), 0);
        assert!(local.can_receive(b.sequence(), &later_phone, None));
        DeliveryGuard::default()
            .receive(&b, &api, &later_phone, 8, false, || false)
            .unwrap();
        assert_eq!(b.writes.get(), 1);
    }
    #[test]
    fn no_ack_or_write_on_conflict_expiry_pause_or_change() {
        for case in 0..5 {
            let b = board();
            let mut s = state();
            s.conflict = case == 0;
            let api = mock(|path, _| {
                assert!(case != 0 && case != 1);
                assert_eq!(path, "v3/auto-receive");
                if case == 2 {
                    b.seq.set(9)
                }
                Ok(
                    json!({"id":if case==3{43}else{42},"text":"手机新内容","remainingMs":if case==4{0}else{300000}}),
                )
            });
            assert!(
                DeliveryGuard::default()
                    .receive(&b, &api, &s, 8, false, || case == 1)
                    .is_err()
            );
            assert_eq!(b.writes.get(), 0);
        }
    }
}
