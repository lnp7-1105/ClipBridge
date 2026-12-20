//! Platform-independent desktop state used by the Win32 UI and worker.
use crate::{Error, State};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum InviteState {
    None,
    Pending,
    Completed,
    Expired,
    Cancelled,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PairStatus {
    pub paired: bool,
    pub inviting: bool,
    pub invite_state: Option<InviteState>,
}

impl PairStatus {
    pub fn completed(self) -> bool {
        self.paired && !self.inviting && self.invite_state == Some(InviteState::Completed)
    }
}

pub fn pair_error(error: Error) -> &'static str {
    match error {
        Error::Upgrade => {
            "配对状态需要升级服务端，同步服务可能仍可使用。请更新包含 pair/status 的服务包，无需重新配对。"
        }
        Error::Auth => "配对状态查询未获授权，请核对电脑指纹登记。",
        Error::Limited => "配对状态查询被限流，将在一分钟后重试。",
        Error::Invalid => "配对状态响应格式异常，请核对服务端版本。",
        _ => "无法查询配对状态，请检查网络和证书。程序会自动重试，也可点击此处重试。",
    }
}

/// Tracks local copies independently from the upload filter.
pub struct ReceiveState {
    pub baseline: u32,
    pub protected: bool,
    skipped_before: Option<State>,
}
impl ReceiveState {
    pub fn new(sequence: u32) -> Self {
        Self {
            baseline: sequence,
            protected: false,
            skipped_before: None,
        }
    }

    pub fn copied(&mut self, sequence: u32) {
        self.baseline = sequence;
        self.protected = true;
    }

    pub fn upload_finished(&mut self, result: Result<bool, Error>) {
        if result.is_ok() {
            self.protected = false;
            self.skipped_before = None;
        }
    }

    pub fn upload_skipped(&mut self, boundary: State) {
        self.skipped_before = Some(boundary);
        self.protected = false;
    }

    pub fn can_receive(&self, sequence: u32, state: &State, written: Option<&State>) -> bool {
        written.is_some_and(|previous| previous.same(state))
            || (!self.protected
                && !state.conflict
                && sequence == self.baseline
                && !self.skipped_before.as_ref().is_some_and(|boundary| {
                    boundary.epoch == state.epoch && state.id <= boundary.id
                }))
    }
}

/// Fits the original layout while preserving its aspect ratio and hit targets.
#[derive(Clone, Copy, Debug)]
pub struct Viewport {
    pub scale: i32,
    pub x: i32,
    pub y: i32,
}
impl Viewport {
    pub fn new(width: i32, height: i32) -> Self {
        let scale = (width * 96 / 820).min(height * 96 / 526).max(1);
        Self {
            scale,
            x: (width - 820 * scale / 96) / 2,
            y: (height - 526 * scale / 96) / 2,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skipped_upload_allows_a_later_phone_value() {
        let mut local = ReceiveState::new(8);
        local.copied(8);
        let phone = State {
            epoch: "0".repeat(36),
            id: 42,
            conflict: false,
        };
        assert!(!local.can_receive(8, &phone, None));
        local.upload_finished(Err(Error::Blocked));
        assert!(!local.can_receive(8, &phone, None));
        local.upload_skipped(State {
            id: 41,
            ..phone.clone()
        });
        assert!(local.can_receive(8, &phone, None));
        assert!(!local.can_receive(9, &phone, None));
        assert!(!local.can_receive(
            8,
            &State {
                conflict: true,
                ..phone.clone()
            },
            None
        ));
        local.protected = true;
        local.upload_finished(Err(Error::Offline));
        assert!(!local.can_receive(8, &phone, None));
        assert!(local.can_receive(9, &phone, Some(&phone)));
    }

    #[test]
    fn delayed_phone_notice_cannot_overwrite_a_later_skipped_copy() {
        let old_phone = State {
            epoch: "0".repeat(36),
            id: 42,
            conflict: false,
        };
        let mut local = ReceiveState::new(8);
        // Phone published 42, but its wait response has not reached the worker.
        local.copied(9);
        local.upload_finished(Err(Error::Blocked));
        assert!(!local.can_receive(9, &old_phone, None));
        // A read-only boundary includes values hidden behind pending delivery.
        local.upload_skipped(old_phone.clone());
        assert!(!local.can_receive(9, &old_phone, None));
        let later_phone = State {
            id: 43,
            ..old_phone.clone()
        };
        assert!(local.can_receive(9, &later_phone, None));
        assert!(!local.can_receive(10, &later_phone, None));
        local.copied(10);
        local.upload_finished(Err(Error::Offline));
        assert!(!local.can_receive(10, &later_phone, None));
        local.upload_finished(Ok(true));
        assert!(local.can_receive(10, &later_phone, None));
    }

    #[test]
    fn lost_ack_does_not_hide_an_older_message_from_the_boundary() {
        let pending = State {
            epoch: "0".repeat(36),
            id: 42,
            conflict: false,
        };
        let head = State {
            id: 43,
            ..pending.clone()
        };
        let mut local = ReceiveState::new(8);
        local.copied(9);
        local.upload_finished(Err(Error::Blocked));
        local.upload_skipped(head.clone());
        assert!(local.can_receive(9, &pending, Some(&pending)));
        assert!(!local.can_receive(9, &head, Some(&pending)));
        let newer = State {
            id: 44,
            ..pending.clone()
        };
        assert!(local.can_receive(9, &newer, Some(&pending)));
    }

    #[test]
    fn pairing_completion_is_distinct_from_expiry_and_old_pairing() {
        for outcome in ["completed", "expired", "cancelled", "none"] {
            let status: PairStatus = serde_json::from_value(serde_json::json!({
                "paired": true, "inviting": false, "inviteState": outcome
            }))
            .unwrap();
            assert_eq!(status.completed(), outcome == "completed");
        }
        let old: PairStatus = serde_json::from_str(r#"{"paired":true,"inviting":false}"#).unwrap();
        assert!(!old.completed());
        assert!(pair_error(Error::Upgrade).contains("无需重新配对"));
    }

    #[test]
    fn viewport_fits_resizes_and_high_dpi() {
        for (width, height) in [
            (820, 526),
            (680, 436),
            (1200, 800),
            (1640, 1052),
            (2560, 1440),
        ] {
            let view = Viewport::new(width, height);
            assert!(view.x >= 0 && view.y >= 0);
            assert!(view.x + 820 * view.scale / 96 <= width);
            assert!(view.y + 526 * view.scale / 96 <= height);
            let button = 44 * view.scale / 96 + view.x;
            assert_eq!(button - view.x, 44 * view.scale / 96);
        }
        assert_eq!(Viewport::new(1640, 1052).scale, 192);
    }
}
