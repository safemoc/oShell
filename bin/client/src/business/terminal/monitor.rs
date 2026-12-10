use std::{collections::VecDeque, time::Instant};

use iced::{
    Element, Fill, Point, Rectangle, Renderer, Task, Theme, mouse,
    widget::{button, canvas, column, container, progress_bar, row, scrollable, text::Wrapping},
};

use super::Message;
use crate::{
    style::{
        ACCENT, BORDER, MUTED, RED, SUCCESS, TERMINAL_MONITOR_PANEL, TERMINAL_PANEL, UiColor,
        caption, heading, quiet, selected, surface, ui_text,
    },
    system::terminal::metrics::{Cpu, Sample, Target, collect},
};

const HISTORY_POINTS: usize = 150;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    Overview,
    Network,
}

#[derive(Clone, Copy, Default)]
struct Reading {
    cpu: Option<f32>,
    speed: Option<(f64, f64)>,
}

#[derive(Default)]
pub(super) struct Monitor {
    request: u64,
    active: Option<u64>,
    waiting: bool,
    snapshot: Option<(Sample, Instant)>,
    cpu: Option<f32>,
    speed: Option<(f64, f64)>,
    error: Option<String>,
    tab: Tab,
    history: VecDeque<Reading>,
}

impl Monitor {
    pub(super) fn reset(&mut self, active: Option<u64>) {
        self.active = active;
        self.snapshot = None;
        self.cpu = None;
        self.speed = None;
        self.error = None;
        self.history.clear();
    }

    pub(super) fn select(&mut self, tab: Tab) {
        self.tab = tab;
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
        if self.history.len() == HISTORY_POINTS {
            self.history.pop_front();
        }
        self.history.push_back(Reading {
            cpu: self.cpu,
            speed: self.speed,
        });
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
        let history = self
            .history
            .iter()
            .copied()
            .filter(|_| current)
            .collect::<Vec<_>>();
        let (status, status_color) = if error.is_some() {
            ("采样异常", RED)
        } else if data.is_some() {
            ("采样正常", SUCCESS)
        } else {
            ("等待采样", MUTED)
        };
        let title = row![
            heading(label.to_owned())
                .wrapping(Wrapping::WordOrGlyph)
                .width(Fill),
            container(caption(format!("● {status}")).style(status_color.text_style()))
                .padding([3, 6])
                .style(|theme| surface(theme, TERMINAL_MONITOR_PANEL, 8)),
        ]
        .align_y(iced::Center)
        .spacing(6);
        let tabs = row![
            tab_button("概览", Tab::Overview, self.tab),
            tab_button("网络", Tab::Network, self.tab),
        ]
        .spacing(3);
        let tabs = container(tabs)
            .padding(3)
            .style(|theme| surface(theme, TERMINAL_MONITOR_PANEL, 9));

        let mut content = column![].spacing(9);
        if let Some(error) = error {
            content = content.push(card(column![
                caption(error.to_owned())
                    .style(RED.text_style())
                    .wrapping(Wrapping::WordOrGlyph),
            ]));
        }
        let (rx, tx) = split_speed(&history);
        let (download, upload) = speed.map_or((None, None), |(r, t)| (Some(r), Some(t)));
        match self.tab {
            Tab::Overview => {
                let cpu_history = history
                    .iter()
                    .map(|point| point.cpu.map(f64::from))
                    .collect();
                content = content
                    .push(card(
                        column![
                            metric_header("CPU", percent_label(cpu)),
                            chart(cpu_history, Vec::new(), 100.0, 65, ACCENT),
                            caption("最近 5 分钟 · 0–100%"),
                        ]
                        .spacing(7),
                    ))
                    .push(usage("内存", data.and_then(|s| s.memory)))
                    .push(
                        row![
                            rate_card("网络下行", download, rx, ACCENT),
                            rate_card("网络上行", upload, tx, SUCCESS),
                        ]
                        .spacing(8),
                    )
                    .push(usage("系统盘", data.and_then(|s| s.disk)));
            }
            Tab::Network => {
                let rx_peak = peak(&rx);
                let tx_peak = peak(&tx);
                let scale = rx_peak.into_iter().chain(tx_peak).fold(1.0, f64::max);
                let totals = data.and_then(|s| s.network);
                content = content
                    .push(card(
                        column![
                            heading("实时流量"),
                            row![
                                network_metric("↓ 接收", download, rx_peak, ACCENT),
                                network_metric("↑ 发送", upload, tx_peak, SUCCESS),
                            ]
                            .spacing(8),
                            chart(rx, tx, scale, 86, ACCENT),
                            caption("最近 5 分钟 · 所有接口汇总"),
                        ]
                        .spacing(10),
                    ))
                    .push(card(
                        column![
                            heading("累计流量"),
                            caption(totals.map_or_else(
                                || "接收：暂无数据".into(),
                                |(bytes, _)| format!("接收：{}", size(bytes as f64))
                            )),
                            caption(totals.map_or_else(
                                || "发送：暂无数据".into(),
                                |(_, bytes)| format!("发送：{}", size(bytes as f64))
                            )),
                        ]
                        .spacing(7),
                    ));
            }
        }

        container(
            column![
                caption("系统监控"),
                title,
                tabs,
                scrollable(container(content).width(Fill).padding([0, 4]))
                    .width(Fill)
                    .height(Fill)
                    .direction(scrollable::Direction::Vertical(
                        scrollable::Scrollbar::new().width(3).scroller_width(3)
                    )),
                caption("每 2 秒采样 · 仅当前终端"),
            ]
            .spacing(9),
        )
        .padding(9)
        .width(290)
        .height(Fill)
        .style(|theme| surface(theme, TERMINAL_PANEL, 12))
        .into()
    }
}

fn tab_button(title: &'static str, tab: Tab, active: Tab) -> Element<'static, Message> {
    button(container(ui_text(title)).center_x(Fill))
        .width(Fill)
        .padding([4, 5])
        .style(move |theme, status| {
            if tab == active {
                selected(theme, status)
            } else {
                quiet(theme, status)
            }
        })
        .on_press(Message::SelectMonitorTab(tab))
        .into()
}

fn card(content: iced::widget::Column<'static, Message>) -> Element<'static, Message> {
    container(content)
        .width(Fill)
        .padding(10)
        .style(|theme| surface(theme, TERMINAL_MONITOR_PANEL, 12))
        .into()
}

fn metric_header(title: &'static str, value: String) -> Element<'static, Message> {
    row![heading(title).width(Fill), heading(value).size(18)]
        .align_y(iced::Center)
        .spacing(5)
        .into()
}

fn percent_label(percent: Option<f32>) -> String {
    percent.map_or_else(|| "—".into(), |v| format!("{v:.1}%"))
}

fn usage(title: &'static str, data: Option<(u64, u64)>) -> Element<'static, Message> {
    let percent = data
        .filter(|(_, total)| *total > 0)
        .map(|(used, total)| (100.0 * used as f32 / total as f32).clamp(0.0, 100.0));
    let mut inner = column![
        metric_header(title, percent_label(percent)),
        caption(data.map_or_else(
            || "暂无数据".into(),
            |(used, total)| format!("{} / {}", size(used as f64), size(total as f64))
        )),
    ]
    .spacing(7);
    if let Some(value) = percent {
        inner = inner.push(progress_bar(0.0..=100.0, value).girth(5).style(|theme| {
            progress_bar::Style {
                background: BORDER.resolve(theme).into(),
                bar: ACCENT.resolve(theme).into(),
                border: iced::Border {
                    radius: 3.0.into(),
                    ..Default::default()
                },
            }
        }));
    }
    card(inner)
}

fn rate_label(value: Option<f64>) -> String {
    value.map_or_else(|| "—".into(), |v| format!("{}/s", size(v)))
}

fn rate_card(
    title: &'static str,
    value: Option<f64>,
    values: Vec<Option<f64>>,
    color: UiColor,
) -> Element<'static, Message> {
    let max = peak(&values).unwrap_or(1.0).max(1.0);
    card(
        column![
            caption(title),
            heading(rate_label(value)).size(15),
            chart(values, Vec::new(), max, 30, color),
        ]
        .spacing(5),
    )
}

fn network_metric(
    title: &'static str,
    value: Option<f64>,
    max: Option<f64>,
    color: UiColor,
) -> Element<'static, Message> {
    column![
        caption(title).style(color.text_style()),
        heading(rate_label(value)).size(16),
        caption(format!("峰值 {}", rate_label(max))),
    ]
    .width(Fill)
    .spacing(4)
    .into()
}

fn split_speed(history: &[Reading]) -> (Vec<Option<f64>>, Vec<Option<f64>>) {
    history
        .iter()
        .map(|point| (point.speed.map(|(r, _)| r), point.speed.map(|(_, t)| t)))
        .unzip()
}

fn peak(values: &[Option<f64>]) -> Option<f64> {
    values.iter().flatten().copied().reduce(f64::max)
}

fn chart(
    primary: Vec<Option<f64>>,
    secondary: Vec<Option<f64>>,
    max: f64,
    height: u32,
    color: UiColor,
) -> Element<'static, Message> {
    if primary.iter().chain(&secondary).all(Option::is_none) {
        return container(caption("等待趋势数据"))
            .center_y(height)
            .width(Fill)
            .into();
    }
    canvas(Trend {
        primary,
        secondary,
        max,
        color,
    })
    .width(Fill)
    .height(height)
    .into()
}

struct Trend {
    primary: Vec<Option<f64>>,
    secondary: Vec<Option<f64>>,
    max: f64,
    color: UiColor,
}

impl canvas::Program<Message> for Trend {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let w = frame.width();
        let h = frame.height();
        for y in [h / 2.0, h - 3.0] {
            frame.stroke(
                &canvas::Path::line(Point::new(0.0, y), Point::new(w, y)),
                canvas::Stroke::default().with_color(BORDER.resolve(theme)),
            );
        }
        for (values, color) in [(&self.secondary, SUCCESS), (&self.primary, self.color)] {
            let mut last = None;
            let trace = canvas::Path::new(|path| {
                let mut connected = false;
                for (index, value) in values.iter().enumerate() {
                    if let Some(value) = value {
                        let x = (w - 6.0) * (HISTORY_POINTS - values.len() + index) as f32
                            / (HISTORY_POINTS - 1) as f32;
                        let y = h - 3.0 - (h - 6.0) * (value / self.max).clamp(0.0, 1.0) as f32;
                        let point = Point::new(x + 3.0, y);
                        if connected {
                            path.line_to(point);
                        } else {
                            path.move_to(point);
                        }
                        connected = true;
                        last = Some(point);
                    } else {
                        connected = false;
                        last = None;
                    }
                }
            });
            let color = color.resolve(theme);
            frame.stroke(
                &trace,
                canvas::Stroke::default().with_width(1.5).with_color(color),
            );
            if let Some(point) = last {
                frame.fill(&canvas::Path::circle(point, 2.5), color);
            }
        }
        vec![frame.into_geometry()]
    }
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

    #[test]
    fn monitor_history_stays_bounded_and_keeps_unknown_distinct_from_zero() {
        let mut monitor = Monitor {
            active: Some(1),
            request: 1,
            ..Monitor::default()
        };
        for i in 0..HISTORY_POINTS + 2 {
            monitor.receive(
                1,
                1,
                Ok(Sample {
                    cpu: Some(Cpu::Percent(i as f32)),
                    ..Sample::default()
                }),
            );
        }
        assert_eq!(monitor.history.len(), HISTORY_POINTS);
        assert_eq!(monitor.history.front().and_then(|p| p.cpu), Some(2.0));
        monitor.receive(1, 1, Err("unavailable".into()));
        assert!(
            monitor
                .history
                .back()
                .is_some_and(|point| point.cpu.is_none())
        );
        assert_eq!(peak(&[None, Some(0.0), None]), Some(0.0));
        assert_eq!(peak(&[None]), None);
        monitor.select(Tab::Network);
        monitor.sync(Some(2));
        assert!(monitor.history.is_empty());
        assert_eq!(monitor.tab, Tab::Network);
    }
}
