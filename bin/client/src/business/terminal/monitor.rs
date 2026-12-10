use std::time::Instant;

use iced::{
    Element, Fill, Task,
    widget::{column, container, progress_bar, row, scrollable},
};

use super::Message;
use crate::{
    style::{ACCENT, RED, TERMINAL_MONITOR_PANEL, caption, heading, surface, ui_text},
    system::terminal::metrics::{Cpu, Sample, Target, collect},
};

#[derive(Default)]
pub(super) struct Monitor {
    request: u64,
    active: Option<u64>,
    waiting: bool,
    snapshot: Option<(Sample, Instant)>,
    cpu: Option<f32>,
    speed: Option<(f64, f64)>,
    error: Option<String>,
}

impl Monitor {
    pub(super) fn reset(&mut self, active: Option<u64>) {
        self.active = active;
        self.snapshot = None;
        self.cpu = None;
        self.speed = None;
        self.error = None;
    }

    pub(super) fn sync(&mut self, active: Option<u64>) {
        if self.active != active {
            self.reset(active);
        }
    }

    pub(super) fn refresh(
        &mut self,
        id: u64,
        target: Result<Option<Target>, &'static str>,
    ) -> Task<Message> {
        self.sync(Some(id));
        let target = match target {
            Ok(Some(target)) => target,
            Ok(None) => return Task::none(),
            Err(error) => {
                self.error = Some(error.into());
                return Task::none();
            }
        };
        if self.waiting {
            return Task::none();
        }
        self.waiting = true;
        self.request = self.request.wrapping_add(1);
        let request = self.request;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || collect(target))
                    .await
                    .unwrap_or_else(|_| Err("监控采样失败".into()))
            },
            move |result| Message::MonitorSample {
                id,
                request,
                result,
            },
        )
    }

    pub(super) fn receive(&mut self, id: u64, request: u64, result: Result<Sample, String>) {
        if request != self.request {
            return;
        }
        self.waiting = false;
        if self.active != Some(id) {
            return;
        }
        match result {
            Ok(now) => {
                let at = Instant::now();
                let old = self.snapshot;
                self.cpu = match (now.cpu, old.and_then(|(s, _)| s.cpu)) {
                    (Some(Cpu::Percent(p)), _) => Some(p),
                    (Some(Cpu::Ticks { busy, total }), Some(Cpu::Ticks { busy: b, total: t })) => {
                        busy.checked_sub(b)
                            .zip(total.checked_sub(t))
                            .filter(|(used, elapsed)| *elapsed > 0 && used <= elapsed)
                            .map(|(used, elapsed)| 100.0 * used as f32 / elapsed as f32)
                    }
                    _ => None,
                };
                self.speed = old.and_then(|(s, time)| {
                    let (r, t) = now.network?;
                    let (old_r, old_t) = s.network?;
                    let elapsed = at.duration_since(time).as_secs_f64();
                    (elapsed > 0.0).then_some((
                        r.checked_sub(old_r)? as f64 / elapsed,
                        t.checked_sub(old_t)? as f64 / elapsed,
                    ))
                });
                self.snapshot = Some((now, at));
                self.error = None;
            }
            Err(error) => {
                self.snapshot = None;
                self.cpu = None;
                self.speed = None;
                self.error = Some(error);
            }
        }
    }

    pub(super) fn view(&self, id: u64, label: &str) -> Element<'static, Message> {
        let current = self.active == Some(id);
        let data = if current {
            self.snapshot.map(|(s, _)| s)
        } else {
            None
        };
        let cpu = current.then_some(self.cpu).flatten();
        let speed = current.then_some(self.speed).flatten();
        let error = if current { self.error.as_deref() } else { None };
        let status = error.unwrap_or(if data.is_some() {
            "约每 2 秒刷新"
        } else {
            "等待可用采样"
        });
        let mut content = column![
            heading("系统监控"),
            caption(label.to_owned()).wrapping(iced::widget::text::Wrapping::WordOrGlyph),
            caption(status.to_owned()).style(if error.is_some() {
                RED.text_style()
            } else {
                crate::style::MUTED.text_style()
            }),
        ]
        .spacing(5);
        content = content
            .push(metric("CPU", cpu.map(|v| format!("{v:.1}%")), cpu))
            .push(usage("内存", data.and_then(|s| s.memory)))
            .push(usage("系统盘", data.and_then(|s| s.disk)))
            .push(
                column![
                    ui_text("网络速率").style(ACCENT.text_style()),
                    caption(speed.map_or_else(
                        || "接收：暂无数据".into(),
                        |(r, _)| format!("接收：{}/s", size(r))
                    )),
                    caption(speed.map_or_else(
                        || "发送：暂无数据".into(),
                        |(_, s)| format!("发送：{}/s", size(s))
                    )),
                ]
                .spacing(5),
            );
        container(scrollable(content).width(Fill))
            .padding(12)
            .width(244)
            .height(Fill)
            .style(|theme| surface(theme, TERMINAL_MONITOR_PANEL, 8))
            .into()
    }
}

fn metric(
    title: &'static str,
    label: Option<String>,
    percent: Option<f32>,
) -> Element<'static, Message> {
    let mut block = column![row![
        ui_text(title)
            .style(ACCENT.text_style())
            .wrapping(iced::widget::text::Wrapping::None)
            .width(Fill),
        caption(label.unwrap_or_else(|| "暂无数据".into()))
    ]]
    .spacing(5)
    .padding([5, 0]);
    if let Some(percent) = percent {
        block = block.push(progress_bar(0.0..=100.0, percent).girth(4));
    }
    block.into()
}

fn usage(title: &'static str, data: Option<(u64, u64)>) -> Element<'static, Message> {
    metric(
        title,
        data.map(|(used, total)| format!("{} / {}", size(used as f64), size(total as f64))),
        data.map(|(used, total)| 100.0 * used as f32 / total as f32),
    )
}

fn size(bytes: f64) -> String {
    if bytes >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} GiB", bytes / 1073741824.0)
    } else if bytes >= 1048576.0 {
        format!("{:.1} MiB", bytes / 1048576.0)
    } else if bytes >= 1024.0 {
        format!("{:.1} KiB", bytes / 1024.0)
    } else {
        format!("{bytes:.0} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn computes_cpu_and_ignores_results_from_other_tabs() {
        let mut model = Monitor {
            active: Some(1),
            request: 5,
            ..Monitor::default()
        };
        model.receive(
            1,
            5,
            Ok(Sample {
                cpu: Some(Cpu::Ticks {
                    busy: 20,
                    total: 100,
                }),
                ..Sample::default()
            }),
        );
        model.receive(
            1,
            5,
            Ok(Sample {
                cpu: Some(Cpu::Ticks {
                    busy: 50,
                    total: 200,
                }),
                ..Sample::default()
            }),
        );
        assert_eq!(model.cpu, Some(30.0));
        model.sync(Some(2));
        model.receive(
            1,
            5,
            Ok(Sample {
                cpu: Some(Cpu::Percent(35.0)),
                ..Sample::default()
            }),
        );
        assert!(model.snapshot.is_none());
    }
}
