//! Track an AI-originated command in the selected interactive PTY. Only
//! authenticated shell hook events can confirm that the prompt has returned.
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const RUN_TIMEOUT: Duration = Duration::from_secs(300);
const CANCEL_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RESULTS: usize = 16;

#[derive(Default)]
pub(super) struct VisibleCommands {
    next: u64,
    running: Option<Running>,
    results: VecDeque<(u64, Result<String, String>)>,
}

struct Running {
    token: u64,
    session: u64,
    deadline: Instant,
    busy: bool,
    status: Option<u8>,
    cancelling: bool,
    blocked_input: bool,
}

impl VisibleCommands {
    pub(super) fn active(&self) -> bool {
        self.running.is_some()
    }

    pub(super) fn begin(&mut self, session: u64, now: Instant) -> Result<u64, String> {
        if self.running.is_some() {
            return Err("已有 AI 命令在显式终端运行，请先等待或停止。".into());
        }
        self.next = self.next.checked_add(1).ok_or("命令编号超过限制")?;
        self.running = Some(Running {
            token: self.next,
            session,
            deadline: now + RUN_TIMEOUT,
            busy: false,
            status: None,
            cancelling: false,
            blocked_input: false,
        });
        Ok(self.next)
    }

    pub(super) fn lock_for(&self, session: u64) -> Option<(u64, bool, bool)> {
        self.running
            .as_ref()
            .filter(|r| r.session == session)
            .map(|r| (r.token, r.cancelling, r.blocked_input))
    }

    pub(super) fn block_input(&mut self, session: u64) -> bool {
        if let Some(r) = self.running.as_mut().filter(|r| r.session == session) {
            r.blocked_input = true;
            true
        } else {
            false
        }
    }

    pub(super) fn event(&mut self, session: u64, event: &str) {
        let Some(r) = self.running.as_mut().filter(|r| r.session == session) else {
            return;
        };
        match event {
            ":busy" => {
                r.busy = true;
                r.status = None;
            }
            ":ready" if r.busy => {
                let result = match (r.cancelling, r.status) {
                    (true, Some(code)) => Err(format!("已发送停止请求，终端返回提示符，退出码 {code}。请核对操作是否已产生影响；输出保留在终端。")),
                    (true, None) => Err("已发送停止请求，终端返回提示符；退出状态未知，需核对。".into()),
                    (false, Some(0)) => Ok("退出码 0，命令执行结束；实际输出已在终端显示。此模式未自动捕获完整标准输出，请选择需要分析的终端文本。".into()),
                    (false, Some(code)) => Err(format!("退出码 {code}，命令未成功；实际错误输出已在终端显示，可选择该文本用于进一步诊断。")),
                    (false, None) => Err("终端已返回提示符，但退出状态未收到；请核对结果。".into()),
                };
                self.finish(result);
            }
            value if r.busy => {
                if let Some(code) = value.strip_prefix(":status:") {
                    r.status = code.parse::<u8>().ok();
                }
            }
            _ => {}
        }
    }

    pub(super) fn cancel(&mut self, token: u64, now: Instant) -> Result<Option<u64>, String> {
        let r = self
            .running
            .as_mut()
            .filter(|r| r.token == token)
            .ok_or("该 AI 命令已结束或不存在")?;
        if r.cancelling {
            return Ok(None);
        }
        r.cancelling = true;
        r.deadline = now + CANCEL_TIMEOUT;
        Ok(Some(r.session))
    }

    pub(super) fn expire(&mut self, now: Instant) {
        if let Some(r) = &self.running {
            if now >= r.deadline {
                let result = if r.cancelling {
                    "停止等待超时，输入已解锁；不能确认远端命令已停止，请核对终端。"
                } else {
                    "等待命令完成超时，输入已解锁；不能确认远端命令已结束，请核对终端。"
                };
                self.finish(Err(result.into()));
            }
        }
    }

    pub(super) fn closed(&mut self, session: u64) {
        if self.lock_for(session).is_some() {
            self.finish(Err("终端会话已关闭；远端命令最终状态未知。".into()));
        }
    }

    pub(super) fn fail(&mut self, token: u64, error: String) {
        if self.running.as_ref().is_some_and(|r| r.token == token) {
            self.finish(Err(error));
        }
    }

    pub(super) fn poll(&self, token: u64) -> Option<Result<String, String>> {
        if self.running.as_ref().is_some_and(|r| r.token == token) {
            return None;
        }
        Some(
            self.results
                .iter()
                .find(|(id, _)| *id == token)
                .map(|(_, result)| result.clone())
                .unwrap_or_else(|| Err("AI 命令记录不存在或已过期。".into())),
        )
    }

    fn finish(&mut self, result: Result<String, String>) {
        if let Some(r) = self.running.take() {
            self.results.push_back((r.token, result));
            while self.results.len() > MAX_RESULTS {
                self.results.pop_front();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_command_requires_matching_busy_status_and_ready() {
        let now = Instant::now();
        let mut ops = VisibleCommands::default();
        let token = ops.begin(1, now).unwrap();
        assert!(ops.begin(2, now).is_err());
        assert!(!ops.block_input(2));
        assert!(ops.block_input(1));
        assert_eq!(ops.lock_for(1), Some((token, false, true)));
        ops.event(1, ":status:0");
        ops.event(1, ":ready");
        assert!(ops.poll(token).is_none());
        ops.event(2, ":busy");
        ops.event(2, ":ready");
        assert!(ops.poll(token).is_none());
        ops.event(1, ":busy");
        ops.event(1, ":status:7");
        ops.event(1, ":ready");
        assert!(ops.poll(token).unwrap().unwrap_err().contains("7"));
        assert!(!ops.active());
        let second = ops.begin(1, now).unwrap();
        assert_ne!(token, second);
        ops.event(1, ":ready");
        assert!(ops.poll(second).is_none());
        ops.event(1, ":busy");
        ops.event(1, ":status:0");
        ops.event(1, ":ready");
        assert!(ops.poll(second).unwrap().is_ok());
    }

    #[test]
    fn visible_command_cancel_timeout_and_close_release_input() {
        let now = Instant::now();
        let mut ops = VisibleCommands::default();
        let first = ops.begin(1, now).unwrap();
        assert_eq!(ops.cancel(first, now).unwrap(), Some(1));
        assert_eq!(ops.cancel(first, now).unwrap(), None);
        assert!(ops.block_input(1));
        ops.expire(now + CANCEL_TIMEOUT);
        assert!(ops.poll(first).unwrap().is_err());
        assert!(!ops.block_input(1));
        let second = ops.begin(3, now).unwrap();
        ops.closed(3);
        assert!(ops.poll(second).unwrap().is_err());
        let third = ops.begin(3, now).unwrap();
        ops.expire(now + RUN_TIMEOUT);
        assert!(ops.poll(third).unwrap().is_err());
        assert!(!ops.block_input(3));
    }

    #[test]
    fn missing_status_is_not_reported_as_success() {
        let mut ops = VisibleCommands::default();
        let token = ops.begin(1, Instant::now()).unwrap();
        ops.event(1, ":busy");
        ops.event(1, ":ready");
        assert!(ops.poll(token).unwrap().is_err());
        assert!(!ops.active());
    }
}
