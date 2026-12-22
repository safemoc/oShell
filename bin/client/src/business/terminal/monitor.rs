use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};

use iced::{
    Element, Fill, Point, Rectangle, Renderer, Task, Theme, mouse,
    widget::{
        button, canvas, column, container, progress_bar, row, scrollable, text::Wrapping, tooltip,
    },
};

use super::{Message, collection_glow};
use crate::{
    style::{
        ACCENT, BORDER, Icon, LARGE_PANEL, MUTED, RED, SUCCESS, TERMINAL_MONITOR_PANEL, UiColor,
        caption, heading, icon, panel, quiet, raw_heading, raw_text, selected, status_dot::Light,
        surface, ui_text,
    },
    system::terminal::metrics::{Cpu, Sample, Target, collect},
};

pub(super) const PANEL_WIDTH: f32 = 304.0;
pub(super) const SAMPLE_INTERVAL: Duration = Duration::from_secs(3);
const HISTORY_POINTS: usize = (5 * 60 / SAMPLE_INTERVAL.as_secs()) as usize;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    Overview,
    Processes,
    Network,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ProcessSort {
    #[default]
    Cpu,
    Memory,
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
    collecting: bool,
    collection_glow: Option<collection_glow::Motion>,
    discard_inflight: bool,
    snapshot: Option<(Sample, Instant)>,
    cpu: Option<f32>,
    cpu_parts: Option<[f32; 3]>,
    speed: Option<(f64, f64)>,
    interface_speed: HashMap<String, (f64, f64)>,
    process_cpu: HashMap<u32, f32>,
    pub(super) sort: ProcessSort,
    error: Option<String>,
    tab: Tab,
    history: VecDeque<Reading>,
}

impl Monitor {
    pub(super) fn reset(&mut self, active: Option<u64>) {
        self.discard_pending();
        self.active = active;
        self.snapshot = None;
        self.cpu = None;
        self.cpu_parts = None;
        self.speed = None;
        self.interface_speed.clear();
        self.process_cpu.clear();
        self.error = None;
        self.history.clear();
    }

    pub(super) fn discard_pending(&mut self) {
        self.discard_inflight |= self.waiting;
    }

    pub(super) fn target(&self) -> Option<u64> {
        self.active
    }

    pub(super) fn collecting(&self) -> bool {
        self.collecting
    }

    pub(super) fn set_collecting(&mut self, enable: bool) {
        if self.collecting != enable {
            self.collection_glow = enable.then(|| collection_glow::Motion::new(Instant::now()));
        }
        self.collecting = enable;
        if !enable {
            self.discard_pending();
        }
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
        if !self.collecting {
            return Task::none();
        }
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
        if let Some(glow) = self.collection_glow.as_mut() {
            glow.sample(Instant::now());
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

    pub(super) fn receive(
        &mut self,
        id: u64,
        request: u64,
        result: Result<Sample, String>,
    ) -> bool {
        if request != self.request {
            return false;
        }
        self.waiting = false;
        if std::mem::take(&mut self.discard_inflight) || self.active != Some(id) {
            // If the user re-enabled collection while the old backend request
            // was finishing, trigger a fresh request now (never overlap).
            return self.collecting;
        }
        if !self.collecting {
            return false;
        }
        let ok = result.is_ok();
        match result {
            Ok(now) => {
                let at = Instant::now();
                let old = self.snapshot.as_ref();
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
                    let elapsed = at.duration_since(*time).as_secs_f64();
                    (elapsed > 0.0).then_some((
                        r.checked_sub(old_r)? as f64 / elapsed,
                        t.checked_sub(old_t)? as f64 / elapsed,
                    ))
                });
                self.cpu_parts = old.and_then(|(prev, _)| cpu_breakdown(&now, prev));
                self.process_cpu =
                    old.map_or_else(HashMap::new, |(prev, _)| process_cpu(&now, prev));
                self.interface_speed = old.map_or_else(HashMap::new, |(prev, time)| {
                    let seconds = at.duration_since(*time).as_secs_f64();
                    let previous: HashMap<_, _> = prev
                        .interfaces
                        .iter()
                        .map(|(name, rx, tx)| (name, (*rx, *tx)))
                        .collect();
                    now.interfaces
                        .iter()
                        .filter_map(|(name, rx, tx)| {
                            let prior = previous.get(name)?;
                            Some((name.clone(), rate_between((*rx, *tx), *prior, seconds)?))
                        })
                        .collect()
                });
                self.snapshot = Some((now, at));
                self.error = None;
            }
            Err(error) => {
                self.error = Some(error);
            }
        }
        if self.history.len() == HISTORY_POINTS {
            self.history.pop_front();
        }
        self.history.push_back(Reading {
            cpu: ok.then_some(self.cpu).flatten(),
            speed: ok.then_some(self.speed).flatten(),
        });
        false
    }

    pub(super) fn view(&self, id: u64, label: &str) -> Element<'static, Message> {
        let current = self.active == Some(id);
        let data = if current {
            self.snapshot.as_ref().map(|(s, _)| s)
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
        let light = status_light(self.collecting, error.is_some(), data.is_some());
        let header = row![
            caption("系统监控").width(Fill),
            collection_button(self.collecting, self.collection_glow),
        ]
        .align_y(iced::Center)
        .spacing(4);
        let overview = column![
            container(icon(Icon::Server, MUTED, 22))
                .padding(10)
                .style(|theme| surface(theme, TERMINAL_MONITOR_PANEL, 12)),
            row![
                light.breathe(8.0),
                raw_heading(label.to_owned())
                    .size(18)
                    .wrapping(Wrapping::WordOrGlyph),
            ]
            .align_y(iced::Center)
            .spacing(7),
        ]
        .align_x(iced::Center)
        .spacing(6)
        .width(Fill);
        let tabs = row![
            tab_button("概览", Tab::Overview, self.tab),
            tab_button("进程", Tab::Processes, self.tab),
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
                            caption(self.cpu_parts.filter(|_| current).map_or_else(
                                || "用户 / 系统 / I/O 等待：—".into(),
                                |[user, sys, io]| format!(
                                    "用户 {user:.1}%  系统 {sys:.1}%  I/O {io:.1}%"
                                ),
                            )),
                            caption(data.and_then(|s| s.load).map_or_else(
                                || "1 / 5 / 15 分钟负载：—".into(),
                                |[l1, l5, l15]| format!("负载  {l1:.2} / {l5:.2} / {l15:.2}")
                            )),
                        ]
                        .spacing(7),
                    ))
                    .push(memory_card(data))
                    .push(
                        row![
                            rate_card("网络下行", download, rx, ACCENT),
                            rate_card("网络上行", upload, tx, SUCCESS),
                        ]
                        .spacing(8),
                    )
                    .push(storage_card(data))
                    .push(self.process_list(data, 5, "活跃进程"));
            }
            Tab::Processes => content = content.push(self.process_list(data, 100, "进程")),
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
                            caption("最近 5 分钟 · 不含回环接口"),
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
                    ))
                    .push(self.interface_list(data));
            }
        }

        let body = column![
            header,
            overview,
            tabs,
            scrollable(container(content).width(Fill).padding([0, 4]))
                .width(Fill)
                .height(Fill)
                .direction(scrollable::Direction::Vertical(
                    scrollable::Scrollbar::new().width(3).scroller_width(3)
                )),
        ]
        .spacing(9);
        container(panel::continuous(
            container(body).padding(10).into(),
            LARGE_PANEL,
        ))
        .width(PANEL_WIDTH)
        .height(Fill)
        .into()
    }

    fn process_list(
        &self,
        data: Option<&Sample>,
        limit: usize,
        title: &'static str,
    ) -> Element<'static, Message> {
        let mut block = column![
            heading(title),
            row![
                sort_button("按 CPU", ProcessSort::Cpu, self.sort),
                sort_button("按内存", ProcessSort::Memory, self.sort),
            ]
            .spacing(4),
        ]
        .spacing(7);
        let Some(sample) = data.filter(|s| !s.processes.is_empty()) else {
            return card(block.push(caption(missing_detail(data))));
        };
        let mut processes: Vec<_> = sample.processes.iter().collect();
        processes.sort_unstable_by(|a, b| {
            let by_cpu = || match (self.process_cpu.get(&a.pid), self.process_cpu.get(&b.pid)) {
                (Some(x), Some(y)) => y.total_cmp(x),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                _ => std::cmp::Ordering::Equal,
            };
            (match self.sort {
                ProcessSort::Cpu => by_cpu().then_with(|| b.memory.cmp(&a.memory)),
                ProcessSort::Memory => b.memory.cmp(&a.memory).then_with(by_cpu),
            })
            .then_with(|| a.pid.cmp(&b.pid))
        });
        if self.process_cpu.is_empty() && self.sort == ProcessSort::Cpu {
            block = block.push(caption("等待两次采样计算 CPU"));
        }
        for process in processes.iter().take(limit) {
            let pct = self.process_cpu.get(&process.pid).copied();
            block = block.push(
                row![
                    column![
                        raw_heading(process.name.clone()).wrapping(Wrapping::WordOrGlyph),
                        caption(format!("PID {}", process.pid))
                    ]
                    .width(Fill)
                    .spacing(2),
                    column![
                        ui_text(percent_label(pct)),
                        caption(size(process.memory as f64))
                    ]
                    .align_x(iced::Right)
                    .spacing(2),
                ]
                .spacing(6),
            );
        }
        if processes.len() > limit || sample.processes_limited {
            let suffix = if sample.processes_limited {
                "＋（采样已达上限）"
            } else {
                ""
            };
            block = block.push(caption(format!(
                "显示 {}/{}{suffix}",
                processes.len().min(limit),
                processes.len()
            )));
        }
        card(block)
    }

    fn interface_list(&self, data: Option<&Sample>) -> Element<'static, Message> {
        let Some(sample) = data.filter(|s| !s.interfaces.is_empty()) else {
            return card(column![heading("网络接口"), caption(missing_detail(data))].spacing(6));
        };
        let mut list = column![row![
            heading("网络接口").width(Fill),
            caption(format!("{} 个", sample.interfaces.len()))
        ],]
        .spacing(8);
        for (name, _, _) in &sample.interfaces {
            let (rx, tx) = self
                .interface_speed
                .get(name)
                .map_or((None, None), |&(r, t)| (Some(r), Some(t)));
            list = list.push(
                row![
                    column![
                        raw_text(name.clone()).wrapping(Wrapping::WordOrGlyph),
                        caption(if name == "lo" {
                            "回环接口"
                        } else {
                            "网络接口"
                        })
                    ]
                    .width(Fill),
                    column![
                        caption(format!("↓ {}", rate_label(rx))),
                        caption(format!("↑ {}", rate_label(tx)))
                    ]
                    .align_x(iced::Right)
                    .spacing(2),
                ]
                .spacing(5),
            );
        }
        card(list)
    }
}

fn rate_between(now: (u64, u64), old: (u64, u64), secs: f64) -> Option<(f64, f64)> {
    if secs <= 0.0 {
        return None;
    }
    Some((
        now.0.checked_sub(old.0)? as f64 / secs,
        now.1.checked_sub(old.1)? as f64 / secs,
    ))
}

fn status_light(collecting: bool, error: bool, data: bool) -> Light {
    if !collecting || (!error && !data) {
        Light::Neutral
    } else if error {
        Light::Offline
    } else {
        Light::Online
    }
}

fn cpu_breakdown(now: &Sample, prev: &Sample) -> Option<[f32; 3]> {
    let (Cpu::Ticks { total, .. }, Cpu::Ticks { total: past, .. }) = (now.cpu?, prev.cpu?) else {
        return None;
    };
    let tick_delta = total.checked_sub(past)?;
    if tick_delta == 0 {
        return None;
    }
    let mut result = [0.0; 3];
    for (i, (cur, before)) in now.cpu_parts?.into_iter().zip(prev.cpu_parts?).enumerate() {
        let delta = cur.checked_sub(before)?;
        if delta > tick_delta {
            return None;
        }
        result[i] = 100.0 * delta as f32 / tick_delta as f32;
    }
    Some(result)
}

fn process_cpu(now: &Sample, prev: &Sample) -> HashMap<u32, f32> {
    let Some(((hz, up), (prev_hz, prev_up))) = now.process_clock.zip(prev.process_clock) else {
        return HashMap::new();
    };
    if hz != prev_hz || up <= prev_up {
        return HashMap::new();
    }
    let old: HashMap<_, _> = prev
        .processes
        .iter()
        .map(|p| ((p.pid, p.start), p.ticks))
        .collect();
    now.processes
        .iter()
        .filter_map(|p| {
            let ticks = p.ticks.checked_sub(*old.get(&(p.pid, p.start))?)?;
            let usage = (100.0 * ticks as f64 / (hz as f64 * (up - prev_up))) as f32;
            usage.is_finite().then_some((p.pid, usage))
        })
        .collect()
}

fn sort_button(
    title: &'static str,
    sort: ProcessSort,
    active: ProcessSort,
) -> Element<'static, Message> {
    button(container(caption(title)).center_x(Fill))
        .padding([3, 5])
        .width(Fill)
        .style(move |theme, status| {
            if sort == active {
                selected(theme, status)
            } else {
                quiet(theme, status)
            }
        })
        .on_press(Message::SortMonitorProcesses(sort))
        .into()
}

fn missing_detail(data: Option<&Sample>) -> &'static str {
    if data.is_some() {
        "当前系统未提供此明细"
    } else {
        "等待可用采样"
    }
}

fn memory_card(data: Option<&Sample>) -> Element<'static, Message> {
    let mut block = column![usage_content("内存", data.and_then(|s| s.memory))].spacing(7);
    if let Some([free, available, buffers, cached]) = data.and_then(|s| s.memory_parts) {
        let format_bytes = |value| size(value as f64);
        block = block
            .push(caption(format!(
                "可用 {}  空闲 {}",
                format_bytes(available),
                format_bytes(free)
            )))
            .push(caption(format!(
                "缓冲 {}  缓存 {}",
                format_bytes(buffers),
                format_bytes(cached)
            )));
    }
    if let Some((used, total)) = data.and_then(|s| s.swap) {
        block = block.push(caption(if total == 0 {
            "Swap 未启用".into()
        } else {
            format!("Swap {} / {}", size(used as f64), size(total as f64))
        }));
    }
    card(block)
}

fn storage_card(data: Option<&Sample>) -> Element<'static, Message> {
    let mut block = column![heading("存储空间")].spacing(9);
    let Some(sample) = data else {
        return card(block.push(caption("等待可用采样")));
    };
    if sample.mounts.is_empty() {
        block = block.push(usage_content("系统盘", sample.disk));
    } else {
        for (mount, used, total) in &sample.mounts {
            block = block.push(usage_content(mount.clone(), Some((*used, *total))));
        }
    }
    card(block)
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

fn metric_header(title: impl Into<String>, value: String) -> Element<'static, Message> {
    row![
        heading(title.into())
            .wrapping(Wrapping::WordOrGlyph)
            .width(Fill),
        heading(value).size(16)
    ]
    .align_y(iced::Center)
    .spacing(5)
    .into()
}

fn percent_label(percent: Option<f32>) -> String {
    percent.map_or_else(|| "—".into(), |v| format!("{v:.1}%"))
}

fn usage_content(title: impl Into<String>, data: Option<(u64, u64)>) -> Element<'static, Message> {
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
    inner.into()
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
                frame.fill(&canvas::Path::circle(point, 2.0), color);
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

fn collection_button(
    enabled: bool,
    glow: Option<collection_glow::Motion>,
) -> Element<'static, Message> {
    let mark: Element<'static, Message> = if enabled && glow.is_some() {
        iced::widget::Space::new().into()
    } else if enabled {
        ui_text(SAMPLE_INTERVAL.as_secs().to_string())
            .size(12)
            .style(ACCENT.text_style())
            .into()
    } else {
        icon(Icon::Refresh, MUTED, 15).into()
    };
    let control = button(container(mark).center_x(16).center_y(16))
        .style(move |theme, status| collection_style(theme, status, enabled))
        .padding([4, 6])
        .on_press(Message::ToggleMonitorCollection);
    let control: Element<'static, Message> = if let Some(glow) = glow.filter(|_| enabled) {
        iced::widget::stack![
            control,
            canvas(glow)
                .width(collection_glow::WIDTH)
                .height(collection_glow::HEIGHT),
        ]
        .into()
    } else {
        control.into()
    };
    tooltip(
        control,
        container(caption(if enabled {
            "停止采集"
        } else {
            "开启采集 · 每 3 秒"
        }))
        .padding(5),
        tooltip::Position::Bottom,
    )
    .into()
}

fn collection_style(theme: &Theme, status: button::Status, enabled: bool) -> button::Style {
    if enabled {
        selected(theme, status)
    } else {
        quiet(theme, status)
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
            collecting: true,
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
    fn reset_clears_history_and_discards_the_inflight_baseline() {
        let mut monitor = Monitor {
            active: Some(1),
            request: 7,
            collecting: true,
            ..Monitor::default()
        };
        monitor.select(Tab::Network);
        let sample = || {
            Ok(Sample {
                cpu: Some(Cpu::Percent(42.0)),
                ..Sample::default()
            })
        };
        monitor.receive(1, 7, sample());
        assert_eq!(monitor.history.len(), 1);
        monitor.waiting = true;
        monitor.reset(Some(1));
        assert!(monitor.snapshot.is_none());
        assert!(monitor.history.is_empty());
        assert_eq!(monitor.tab, Tab::Network);
        assert!(monitor.waiting);

        monitor.receive(1, 7, sample());
        assert!(!monitor.waiting);
        assert!(monitor.snapshot.is_none());
        assert!(monitor.history.is_empty());

        monitor.request = 8;
        monitor.receive(1, 8, sample());
        assert_eq!(monitor.history.len(), 1);
        assert_eq!(monitor.cpu, Some(42.0));
    }

    #[test]
    fn collection_defaults_off_and_pause_ignores_old_results_without_clearing_data() {
        let mut monitor = Monitor {
            active: Some(1),
            request: 1,
            ..Monitor::default()
        };
        let reading = |cpu| {
            Ok(Sample {
                cpu: Some(Cpu::Percent(cpu)),
                ..Sample::default()
            })
        };
        assert!(!monitor.collecting());
        let _ = monitor.refresh(1, Ok(Some(Target::Local)));
        assert!(!monitor.waiting);
        monitor.receive(1, 1, reading(12.0));
        assert!(monitor.history.is_empty());

        monitor.set_collecting(true);
        let _ = monitor.refresh(1, Ok(Some(Target::Local)));
        assert!(monitor.waiting);
        let first = monitor.request;
        monitor.receive(1, first, reading(20.0));
        let _ = monitor.refresh(1, Ok(Some(Target::Local)));
        let old = monitor.request;
        monitor.set_collecting(false);
        assert!(!monitor.collecting());
        assert_eq!(monitor.history.len(), 1);
        monitor.set_collecting(true);
        assert!(monitor.receive(1, old, reading(99.0)));
        assert_eq!(monitor.cpu, Some(20.0));
        assert_eq!(monitor.history.len(), 1);

        let _ = monitor.refresh(1, Ok(Some(Target::Local)));
        monitor.receive(1, monitor.request, reading(40.0));
        assert_eq!(
            monitor.history.iter().map(|p| p.cpu).collect::<Vec<_>>(),
            [Some(20.0), Some(40.0)]
        );
        monitor.set_collecting(false);
        let _ = monitor.refresh(1, Ok(Some(Target::Local)));
        assert!(!monitor.waiting);
    }

    #[test]
    fn enabled_collection_uses_the_selected_surface() {
        for theme in [Theme::Dark, Theme::Light] {
            for status in [
                button::Status::Active,
                button::Status::Hovered,
                button::Status::Pressed,
            ] {
                let off = collection_style(&theme, status, false);
                let on = collection_style(&theme, status, true);
                assert_eq!(off.background, quiet(&theme, status).background);
                assert_eq!(on.background, selected(&theme, status).background);
            }
            let off = collection_style(&theme, button::Status::Active, false);
            let on = collection_style(&theme, button::Status::Active, true);
            assert_eq!(off.border, on.border);
            assert_eq!(off.shadow, on.shadow);
            let Some(iced::Background::Color(tint)) = on.background else {
                panic!("missing enabled surface");
            };
            assert!(tint.b >= tint.g);
        }
    }

    #[test]
    fn status_light_matches_collection_and_sampling_state() {
        assert_eq!(status_light(false, false, true), Light::Neutral);
        assert_eq!(status_light(false, true, false), Light::Neutral);
        assert_eq!(status_light(true, false, false), Light::Neutral);
        assert_eq!(status_light(true, true, false), Light::Offline);
        assert_eq!(status_light(true, false, true), Light::Online);
    }

    #[test]
    fn monitor_history_stays_bounded_and_keeps_unknown_distinct_from_zero() {
        let mut monitor = Monitor {
            active: Some(1),
            request: 1,
            collecting: true,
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

    #[test]
    fn linux_details_measure_deltas_and_ignore_reused_pid_or_reset_interface() {
        use crate::system::terminal::metrics::Process;
        let process = |pid, start, ticks| Process {
            pid,
            start,
            ticks,
            memory: 10,
            name: "worker".into(),
        };
        let first = Sample {
            cpu: Some(Cpu::Ticks {
                busy: 40,
                total: 100,
            }),
            cpu_parts: Some([15, 20, 5]),
            process_clock: Some((100, 20.0)),
            processes: vec![process(12, 10, 10), process(13, 14, 30)],
            ..Sample::default()
        };
        let next = Sample {
            cpu: Some(Cpu::Ticks {
                busy: 83,
                total: 200,
            }),
            cpu_parts: Some([40, 34, 9]),
            process_clock: Some((100, 22.0)),
            processes: vec![
                process(12, 10, 60),
                process(13, 15, 80),
                process(14, 16, 50),
            ],
            ..Sample::default()
        };
        assert_eq!(cpu_breakdown(&next, &first), Some([25.0, 14.0, 4.0]));
        assert_eq!(process_cpu(&next, &first), HashMap::from([(12, 25.0)]));
        assert_eq!(
            rate_between((420, 150), (220, 110), 2.0),
            Some((100.0, 20.0))
        );
        assert_eq!(rate_between((10, 150), (220, 110), 2.0), None);
    }
}
