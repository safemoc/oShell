mod charts;
use charts::stacked_bar;

use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};

use iced::{
    Border, Element, Event, Fill, Point, Rectangle, Renderer, Size, Task, Theme,
    advanced::text::{self, Paragraph},
    mouse,
    widget::{
        Space, button, canvas, column, container, progress_bar, responsive, row, scrollable,
        text::Wrapping, tooltip,
    },
    window,
};

use super::Message;
use crate::{
    style::{
        ACCENT, ACCENT_SURFACE, BORDER, FIELD, GOLD, Icon, LARGE_PANEL, MUTED, RED, SUCCESS,
        TERMINAL_MONITOR_PANEL, UiColor, caption, heading, icon, panel, quiet, raw_caption,
        raw_heading, raw_text, selected, status_dot::Light, surface, ui_text,
    },
    system::terminal::metrics::{
        Cpu, MonitorResource, Sample, ServiceSnapshot, ServiceState, Target, collect,
        collect_services,
    },
};

pub(super) const SAMPLE_INTERVAL: Duration = Duration::from_secs(3);
const NETWORK_HISTORY_POINTS: usize = (5 * 60 / SAMPLE_INTERVAL.as_secs()) as usize;
const CHART_FRAME_INTERVAL: Duration = Duration::from_millis(16);
const CHART_ENTRANCE: Duration = Duration::from_millis(560);
const OVERVIEW_PROCESS_ROWS: usize = 6;
const PROCESS_PAGE_LIMIT: usize = 100;
const SERVICE_INTERVAL: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    Overview,
    Services,
    Network,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ProcessSort {
    #[default]
    Cpu,
    Memory,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum CpuRange {
    One = 1,
    #[default]
    Five = 5,
    Fifteen = 15,
}

impl CpuRange {
    const ALL: [Self; 3] = [Self::One, Self::Five, Self::Fifteen];

    fn duration(self) -> Duration {
        Duration::from_secs(self as u64 * 60)
    }

    fn label(self) -> &'static str {
        match self {
            Self::One => "1 分钟",
            Self::Five => "5 分钟",
            Self::Fifteen => "15 分钟",
        }
    }
}

struct Reading {
    at: Instant,
    cpu: Option<f32>,
    speed: Option<(f64, f64)>,
}

#[derive(Default)]
pub(super) struct Monitor {
    request: u64,
    active: Option<u64>,
    waiting: bool,
    paused: bool,
    discard_inflight: bool,
    snapshot: Option<(Sample, Instant)>,
    cpu: Option<f32>,
    cpu_parts: Option<[f32; 3]>,
    speed: Option<(f64, f64)>,
    interface_speed: HashMap<String, (f64, f64)>,
    process_cpu: HashMap<u32, f32>,
    pub(super) sort: ProcessSort,
    pub(super) cpu_range: CpuRange,
    error: Option<String>,
    tab: Tab,
    history: VecDeque<Reading>,
    service_request: u64,
    service_waiting: bool,
    service_last: Option<Instant>,
    service_data: Option<ServiceSnapshot>,
    service_error: Option<String>,
    pub(super) service_filter: String,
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
        self.service_data = None;
        self.service_error = None;
        self.service_last = None;
        self.service_filter.clear();
    }

    pub(super) fn discard_pending(&mut self) {
        self.discard_inflight |= self.waiting;
        if self.service_waiting {
            self.service_request = self.service_request.wrapping_add(1);
            self.service_waiting = false;
            self.service_last = None;
        }
    }

    pub(super) fn target(&self) -> Option<u64> {
        self.active
    }

    pub(super) fn collecting(&self) -> bool {
        !self.paused
    }

    pub(super) fn set_collecting(&mut self, enable: bool) {
        self.paused = !enable;
        if !enable {
            self.discard_pending();
        }
    }

    pub(super) fn invalidate_services(&mut self) {
        self.service_request = self.service_request.wrapping_add(1);
        self.service_waiting = false;
        self.service_last = None;
    }

    pub(super) fn select(&mut self, tab: Tab) {
        if self.tab != tab && tab == Tab::Services {
            self.service_last = None;
        }
        self.tab = tab;
    }

    fn refresh_services(&mut self, id: u64, target: Target) -> Task<Message> {
        if self.tab != Tab::Services
            || self.service_waiting
            || self
                .service_last
                .is_some_and(|t| t.elapsed() < SERVICE_INTERVAL)
        {
            return Task::none();
        }
        self.service_waiting = true;
        self.service_last = Some(Instant::now());
        self.service_request = self.service_request.wrapping_add(1);
        let request = self.service_request;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || collect_services(target))
                    .await
                    .unwrap_or_else(|_| Err("服务采集失败".into()))
            },
            move |result| Message::MonitorServices {
                id,
                request,
                result,
            },
        )
    }

    pub(super) fn receive_services(
        &mut self,
        id: u64,
        request: u64,
        result: Result<ServiceSnapshot, String>,
    ) {
        if request != self.service_request || self.active != Some(id) || !self.collecting() {
            return;
        }
        self.service_waiting = false;
        match result {
            Ok(snapshot) => {
                self.service_data = Some(snapshot);
                self.service_error = None;
            }
            Err(error) => self.service_error = Some(error),
        }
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
        if !self.collecting() {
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
        let services = self.refresh_services(id, target.clone());
        if self.waiting {
            return services;
        }
        self.waiting = true;
        self.request = self.request.wrapping_add(1);
        let request = self.request;
        let metrics = Task::perform(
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
        );
        Task::batch([metrics, services])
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
            return self.collecting();
        }
        if !self.collecting() {
            return false;
        }
        let at = Instant::now();
        let ok = result.is_ok();
        match result {
            Ok(now) => {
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
        self.history.push_back(Reading {
            at,
            cpu: ok.then_some(self.cpu).flatten(),
            speed: ok.then_some(self.speed).flatten(),
        });
        while self.history.len() > NETWORK_HISTORY_POINTS
            && self
                .history
                .front()
                .is_some_and(|reading| at.duration_since(reading.at) > CpuRange::Fifteen.duration())
        {
            self.history.pop_front();
        }
        false
    }

    /// Return only the cached matching monitor sample. The assistant must not
    /// implicitly start paused monitoring or disclose a different host's sample.
    pub(super) fn assistant_summary(&self, id: u64) -> Result<String, String> {
        if self.active != Some(id) {
            return Err("当前终端没有对应的监控数据，请在该终端打开系统监控。".into());
        }
        let (sample, at) = self.snapshot.as_ref().ok_or("系统监控尚未取得样本")?;
        use std::fmt::Write;
        let mut out = format!(
            "系统监控（缓存，{}秒前，{}）\n系统：{}\n逻辑核心：{}\n运行时间（秒）：{}\nCPU：{}\n",
            at.elapsed().as_secs(),
            if self.paused {
                "已暂停"
            } else {
                "采集中"
            },
            sample
                .system
                .as_deref()
                .unwrap_or("未知")
                .chars()
                .filter(|c| !c.is_control())
                .take(256)
                .collect::<String>(),
            sample.cores.map_or("未知".into(), |n| n.to_string()),
            sample.uptime.map_or("未知".into(), |n| n.to_string()),
            self.cpu.map_or("未知".into(), |n| format!("{n:.1}%")),
        );
        if let Some((used, total)) = sample.memory {
            let _ = writeln!(out, "内存（字节，采样原始值）：{used} / {total}");
        }
        if let Some((used, total)) = sample.disk {
            let _ = writeln!(out, "磁盘（字节，采样原始值）：{used} / {total}");
        }
        if let Some(load) = sample.load {
            let _ = writeln!(
                out,
                "负载：{:.2} / {:.2} / {:.2}",
                load[0], load[1], load[2]
            );
        }
        if let Some((rx, tx)) = self.speed {
            let _ = writeln!(out, "网络速率（字节/秒）：接收 {rx:.0}，发送 {tx:.0}");
        }
        let _ = writeln!(
            out,
            "进程数：{}",
            sample
                .process_count
                .map_or("未知".into(), |n| n.to_string())
        );
        let mut top: Vec<_> = sample.processes.iter().collect();
        top.sort_by_key(|p| std::cmp::Reverse(p.memory));
        if !top.is_empty() {
            let _ = writeln!(out, "内存占用前五进程：");
            for p in top.into_iter().take(5) {
                let name: String = p
                    .name
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(128)
                    .collect();
                let _ = writeln!(out, "PID {} / {} / {} 字节", p.pid, name, p.memory);
            }
        }
        if self.error.is_some() {
            let _ = writeln!(out, "注意：最近一次采样失败；以上是此前的缓存数据。");
        }
        Ok(out)
    }

    pub(super) fn view(
        &self,
        id: u64,
        label: &str,
        width: f32,
        system: crate::system::ssh::HostSystem,
    ) -> Element<'static, Message> {
        let compact = width < 220.0;
        let current = self.active == Some(id);
        let data = if current {
            self.snapshot.as_ref().map(|(s, _)| s)
        } else {
            None
        };
        let cpu = current.then_some(self.cpu).flatten();
        let speed = current.then_some(self.speed).flatten();
        let error = if current { self.error.as_deref() } else { None };
        let collecting = self.collecting();
        let light = status_light(collecting, error.is_some());
        let uptime = data
            .and_then(|s| s.uptime)
            .map_or_else(|| "—".into(), format_uptime);
        let cores = data
            .and_then(|s| s.cores)
            .map_or_else(|| "—".into(), |n| format!("{n} 核"));
        let processes = data.map_or_else(
            || "—".into(),
            |s| {
                if s.processes_limited {
                    "5000+".into()
                } else {
                    s.process_count
                        .map_or_else(|| "—".into(), |n| n.to_string())
                }
            },
        );
        let stats: Element<'static, Message> = if compact {
            column![
                row![stat_tile("运行时间", uptime), stat_tile("逻辑核心", cores)].spacing(4),
                stat_tile("进程数", processes),
            ]
            .spacing(4)
            .into()
        } else {
            row![
                stat_tile("运行时间", uptime),
                stat_tile("逻辑核心", cores),
                stat_tile("进程数", processes),
            ]
            .spacing(4)
            .into()
        };
        let hero = card(
            column![
                row![
                    container(crate::style::system_icon(system, ACCENT, 28))
                        .width(38)
                        .height(38)
                        .center_x(38)
                        .center_y(38)
                        .style(|theme| surface(theme, ACCENT_SURFACE, 10)),
                    column![
                        raw_heading(label.to_owned())
                            .size(17)
                            .wrapping(Wrapping::WordOrGlyph),
                        system_caption(
                            data.and_then(|s| s.system.clone())
                                .or_else(|| detected_system_caption(system))
                        ),
                    ]
                    .spacing(2)
                    .width(Fill),
                    collection_button(light),
                ]
                .align_y(iced::Center)
                .spacing(10),
                stats,
            ]
            .spacing(10),
        );
        let tabs = row![
            tab_button("概览", Icon::Grid, Tab::Overview, self.tab),
            tab_button("服务", Icon::List, Tab::Services, self.tab),
            tab_button("网络", Icon::Cloud, Tab::Network, self.tab),
        ]
        .spacing(3);
        let tabs = container(tabs)
            .padding(3)
            .style(|theme| surface(theme, TERMINAL_MONITOR_PANEL, 10));

        let mut content = column![].spacing(9);
        if let Some(error) = error {
            content = content.push(card(column![
                caption(error.to_owned())
                    .style(RED.text_style())
                    .wrapping(Wrapping::WordOrGlyph),
            ]));
        }
        let (rx, tx) = self
            .history
            .iter()
            .skip(self.history.len().saturating_sub(NETWORK_HISTORY_POINTS))
            .filter(|_| current)
            .map(|point| (point.speed.map(|(r, _)| r), point.speed.map(|(_, t)| t)))
            .unzip();
        let (download, upload) = speed.map_or((None, None), |(r, t)| (Some(r), Some(t)));
        match self.tab {
            Tab::Overview => {
                let cpu_history = if current {
                    cpu_series(&self.history, self.cpu_range)
                } else {
                    Vec::new()
                };
                let cpu_parts = self.cpu_parts.filter(|_| current);
                let load = data.and_then(|s| s.load);
                let ranges = row(CpuRange::ALL.into_iter().enumerate().map(|(i, range)| {
                    load_button(range, self.cpu_range, load.map(|values| values[i]), compact)
                }))
                .spacing(6);
                content = content
                    .push(card(
                        column![
                            metric_header(
                                "CPU",
                                percent_label(cpu),
                                cpu.map_or(ACCENT, utilization_color)
                            ),
                            chart(cpu_history, Vec::new(), 100.0, 82, ACCENT),
                            breakdown_bar(cpu_parts),
                            breakdown_legend(cpu_parts, compact),
                            ranges,
                        ]
                        .spacing(8),
                    ))
                    .push(memory_card(data, compact))
                    .push(
                        row![
                            rate_card("网络下行", download, rx, ACCENT),
                            rate_card("网络上行", upload, tx, SUCCESS),
                        ]
                        .spacing(8),
                    )
                    .push(storage_card(data, collecting && error.is_none()))
                    .push(self.process_list(id, data));
            }
            Tab::Services => content = content.push(self.service_list(id, current)),
            Tab::Network => {
                let rx_peak = peak(&rx);
                let tx_peak = peak(&tx);
                let scale = rx_peak
                    .into_iter()
                    .chain(tx_peak)
                    .fold(1.0, f64::max)
                    .max(1.0);
                let totals = data.and_then(|s| s.network);
                let combined = download.zip(upload).map(|(down, up)| down + up);
                content = content
                    .push(card(
                        column![
                            metric_header("实时流量", rate_label(combined), ACCENT),
                            row![
                                network_metric("↓ 接收", download, rx_peak, ACCENT),
                                network_metric("↑ 发送", upload, tx_peak, SUCCESS),
                            ]
                            .spacing(8),
                            chart(network_series(rx), network_series(tx), scale, 96, ACCENT),
                            caption("最近 5 分钟 · 不含回环接口"),
                        ]
                        .spacing(9),
                    ))
                    .push(card(
                        column![
                            heading("累计流量"),
                            row![
                                stat_tile(
                                    "↓ 接收",
                                    totals.map_or_else(
                                        || "—".into(),
                                        |(bytes, _)| size(bytes as f64)
                                    )
                                ),
                                stat_tile(
                                    "↑ 发送",
                                    totals.map_or_else(
                                        || "—".into(),
                                        |(_, bytes)| size(bytes as f64)
                                    )
                                ),
                            ]
                            .spacing(6),
                        ]
                        .spacing(8),
                    ))
                    .push(self.interface_list(id, data));
            }
        }

        let body = column![
            hero,
            tabs,
            scrollable(container(content).width(Fill).padding([0, 4]))
                .width(Fill)
                .height(Fill)
                .direction(scrollable::Direction::Vertical(
                    scrollable::Scrollbar::new().width(4).scroller_width(4)
                )),
        ]
        .spacing(panel::PAGE_GAP);
        container(panel::continuous(
            container(body).padding(panel::NAV_INSET).into(),
            LARGE_PANEL,
        ))
        .width(width)
        .height(Fill)
        .into()
    }

    fn process_list(&self, id: u64, data: Option<&Sample>) -> Element<'static, Message> {
        let overview = self.tab == Tab::Overview;
        let title = if overview { "活跃进程" } else { "进程" };
        let mut block = column![
            row![
                heading(title).width(Fill),
                caption(data.map_or_else(String::new, |s| {
                    if s.processes_limited || s.processes.len() >= 5000 {
                        "5000+".into()
                    } else {
                        format!("{} 个", s.processes.len())
                    }
                })),
            ]
            .align_y(iced::Center)
            .spacing(6),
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
        let row_count = if overview {
            processes.len()
        } else {
            processes.len().min(PROCESS_PAGE_LIMIT)
        };
        let row_height = (25.0 * crate::config::typography().line_height + 8.0).ceil();
        let mut rows = column![].spacing(if overview { 0 } else { 7 });
        for (index, process) in processes.iter().take(row_count).enumerate() {
            let pct = self.process_cpu.get(&process.pid).copied();
            let color = pct.map_or(MUTED, utilization_color);
            let name = if overview {
                raw_heading(process.name.clone())
                    .size(14)
                    .wrapping(Wrapping::None)
            } else {
                raw_heading(process.name.clone()).wrapping(Wrapping::WordOrGlyph)
            };
            let item = row![
                container(
                    ui_text(format!("{:02}", index + 1))
                        .size(11)
                        .style(MUTED.text_style())
                )
                .width(30),
                container(
                    column![name, caption(format!("PID {}", process.pid)).size(11)].spacing(2)
                )
                .width(Fill)
                .clip(overview),
                column![
                    ui_text(percent_label(pct))
                        .size(12)
                        .style(color.text_style()),
                    caption(size(process.memory as f64)).size(11)
                ]
                .align_x(iced::Right)
                .spacing(2),
            ]
            .align_y(iced::Center)
            .spacing(6);
            let item = if overview {
                item.height(row_height)
            } else {
                item
            };
            let input = iced::widget::mouse_area(item).on_right_press(Message::ProcessMenu(
                super::process_menu::EventMessage::Open(id, (*process).clone(), pct),
            ));
            rows = rows.push(input);
        }
        block = if overview {
            block.push(
                scrollable(rows)
                    .width(Fill)
                    .height(row_count.min(OVERVIEW_PROCESS_ROWS) as f32 * row_height)
                    .direction(scrollable::Direction::Vertical(
                        scrollable::Scrollbar::new()
                            .width(4)
                            .scroller_width(4)
                            .spacing(5),
                    )),
            )
        } else {
            block.push(rows)
        };
        if processes.len() > row_count || sample.processes_limited {
            let suffix = if sample.processes_limited {
                "＋（采样已达上限）"
            } else {
                ""
            };
            block = block.push(caption(format!(
                "显示 {}/{}{suffix}",
                row_count,
                processes.len()
            )));
        }
        card(block)
    }

    fn service_list(&self, id: u64, current: bool) -> Element<'static, Message> {
        let data = current.then_some(self.service_data.as_ref()).flatten();
        let mut block = column![].spacing(8);
        if let Some(error) = current.then_some(self.service_error.as_ref()).flatten() {
            block = block.push(
                caption(error.clone())
                    .style(RED.text_style())
                    .wrapping(Wrapping::WordOrGlyph),
            );
            if data.is_some() {
                block = block.push(caption("显示上次采集的数据"));
            }
        }
        let Some(data) = data else {
            let message = if self.service_error.is_some() {
                "暂无可用服务数据"
            } else if self.collecting() {
                "等待服务采集"
            } else {
                "采集已暂停"
            };
            return card(block.push(caption(message)));
        };
        let mut counts = [0usize; SERVICE_STATES.len()];
        for service in &data.services {
            counts[SERVICE_STATES
                .iter()
                .position(|state| *state == service.state)
                .unwrap()] += 1;
        }
        // Keep all nine status keys below the graph. Both the legend cells
        // (including zero-count states) and rendered sectors reveal quantities on hover.
        let mut legend = column![].spacing(6).width(Fill);
        for (states, row_counts) in SERVICE_STATES.chunks(3).zip(counts.chunks(3)) {
            let mut line = row![].spacing(6);
            for (&state, &count) in states.iter().zip(row_counts) {
                let (label, color, _) = service_state(state);
                let swatch = container(Space::new())
                    .width(9)
                    .height(9)
                    .style(move |theme| surface(theme, color, 3));
                let key = row![swatch, caption(label).size(11)]
                    .spacing(5)
                    .align_y(iced::Center)
                    .width(Fill);
                line = line.push(
                    tooltip(
                        key,
                        row![
                            caption(label).size(11),
                            raw_heading(format!("{count} 个")).size(12),
                        ]
                        .spacing(6)
                        .align_y(iced::Center),
                        tooltip::Position::Top,
                    )
                    .gap(4)
                    .padding(7)
                    .delay(Duration::ZERO)
                    .snap_within_viewport(true)
                    .style(|theme| crate::style::card(theme, FIELD, 7)),
                );
            }
            legend = legend.push(line);
        }
        block = block.push(
            column![
                canvas(ServiceDonut { counts }).width(Fill).height(170),
                legend,
            ]
            .spacing(8)
            .width(Fill),
        );

        block = block.push(
            iced::widget::text_input("搜索服务名称", &self.service_filter)
                .on_input(Message::FilterMonitorServices)
                .style(crate::style::input)
                .padding(7),
        );
        let query = self.service_filter.trim().to_lowercase();
        let matching: Vec<_> = data
            .services
            .iter()
            .filter(|s| {
                query.is_empty()
                    || s.name.to_lowercase().contains(&query)
                    || s.display_name
                        .as_ref()
                        .is_some_and(|n| n.to_lowercase().contains(&query))
            })
            .collect();
        if matching.is_empty() {
            return card(block.push(caption("没有符合条件的服务")));
        }
        for service in matching {
            let (state, color, _) = service_state(service.state);
            let mode = service
                .start_mode
                .as_deref()
                .map_or("-", |mode| match mode {
                    "enabled" | "Auto" => "自动",
                    "enabled-runtime" => "临时启用",
                    "disabled" => "未启用",
                    "Disabled" => "禁用",
                    "Manual" => "手动",
                    "static" => "静态",
                    "masked" | "masked-runtime" => "屏蔽",
                    "Boot" => "引导",
                    "System" => "系统",
                    "indirect" => "间接",
                    other => other,
                });
            let duration = service.uptime.map_or_else(|| "-".into(), format_uptime);
            let mut label = column![
                raw_heading(
                    service
                        .display_name
                        .as_ref()
                        .unwrap_or(&service.name)
                        .clone()
                )
                .size(13)
                .wrapping(Wrapping::WordOrGlyph)
            ];
            if service.display_name.is_some() {
                label = label.push(caption(service.name.clone()).wrapping(Wrapping::WordOrGlyph));
            }
            label =
                label.push(caption(format!("启动方式：{mode}")).wrapping(Wrapping::WordOrGlyph));
            block = block.push(
                iced::widget::mouse_area(
                    container(
                        row![
                            label.width(Fill).spacing(2),
                            column![
                                ui_text(state).size(12).style(color.text_style()),
                                caption(duration).size(11).wrapping(Wrapping::WordOrGlyph),
                            ]
                            .align_x(iced::Right)
                            .spacing(3)
                        ]
                        .align_y(iced::Center)
                        .spacing(6),
                    )
                    .padding(7)
                    .width(Fill)
                    .style(|theme| surface(theme, FIELD, 7)),
                )
                .on_right_press(Message::ProcessMenu(
                    super::process_menu::EventMessage::OpenResource(
                        id,
                        MonitorResource::Service(data.manager, service.clone()),
                    ),
                )),
            );
        }
        card(block)
    }

    fn interface_list(&self, id: u64, data: Option<&Sample>) -> Element<'static, Message> {
        let Some(sample) = data.filter(|s| !s.interfaces.is_empty()) else {
            return card(column![heading("网络接口"), caption(missing_detail(data))].spacing(6));
        };
        let mut list = column![row![
            heading("网络接口").width(Fill),
            caption(format!("{} 个", sample.interfaces.len()))
        ],]
        .spacing(8);
        for (name, rx_total, tx_total) in &sample.interfaces {
            let (rx, tx) = self
                .interface_speed
                .get(name)
                .map_or((None, None), |&(r, t)| (Some(r), Some(t)));
            list = list.push(
                iced::widget::mouse_area(
                    row![
                        column![
                            raw_text(name.clone()).wrapping(Wrapping::WordOrGlyph),
                            caption(format!(
                                "累计 ↓ {}  ↑ {}",
                                size(*rx_total as f64),
                                size(*tx_total as f64)
                            )),
                        ]
                        .width(Fill),
                        column![
                            ui_text(format!("↓ {}", rate_label(rx)))
                                .size(11)
                                .style(ACCENT.text_style()),
                            ui_text(format!("↑ {}", rate_label(tx)))
                                .size(11)
                                .style(SUCCESS.text_style()),
                        ]
                        .align_x(iced::Right)
                        .spacing(2),
                    ]
                    .align_y(iced::Center)
                    .spacing(5),
                )
                .on_right_press(Message::ProcessMenu(
                    super::process_menu::EventMessage::OpenResource(
                        id,
                        MonitorResource::Interface(name.clone()),
                    ),
                )),
            );
        }
        card(list)
    }
}

const SERVICE_STATES: [ServiceState; 9] = [
    ServiceState::Running,
    ServiceState::Starting,
    ServiceState::Active,
    ServiceState::Stopping,
    ServiceState::Stopped,
    ServiceState::Paused,
    ServiceState::Failed,
    ServiceState::Unloaded,
    ServiceState::Unknown,
];
fn service_state(state: ServiceState) -> (&'static str, UiColor, Icon) {
    use ServiceState::*;
    match state {
        Running => ("运行中", SUCCESS, Icon::Play),
        Starting => ("启动中", GOLD, Icon::Refresh),
        Active => (
            "已激活",
            UiColor::new(iced::color!(0x60a5fa), iced::color!(0x2563eb)),
            Icon::Check,
        ),
        Stopping => (
            "停止中",
            UiColor::new(iced::color!(0xfb923c), iced::color!(0xc2410c)),
            Icon::Pause,
        ),
        Stopped => ("已停止", MUTED, Icon::Close),
        Paused => (
            "已暂停",
            UiColor::new(iced::color!(0xc084fc), iced::color!(0x7e22ce)),
            Icon::Pause,
        ),
        Failed => ("异常", RED, Icon::Offline),
        Unloaded => (
            "未加载",
            UiColor::new(iced::color!(0x64748b), iced::color!(0x94a3b8)),
            Icon::Download,
        ),
        Unknown => (
            "未知",
            UiColor::new(iced::color!(0x475569), iced::color!(0x64748b)),
            Icon::Info,
        ),
    }
}
struct ServiceDonut {
    counts: [usize; SERVICE_STATES.len()],
}

#[derive(Clone, Copy)]
struct ServiceArc {
    index: usize,
    start: f32,
    end: f32,
}

impl ServiceDonut {
    fn total(&self) -> usize {
        self.counts.iter().sum()
    }

    // A tiny proportional separator keeps even very small slices visible.
    // Angles start at twelve o'clock and increase clockwise.
    fn arcs(&self) -> Vec<ServiceArc> {
        let total = self.total();
        if total == 0 {
            return Vec::new();
        }
        let multiple = self.counts.iter().filter(|&&count| count > 0).count() > 1;
        let mut start = 0.0;
        let mut arcs = Vec::new();
        for (index, &count) in self.counts.iter().enumerate() {
            if count == 0 {
                continue;
            }
            let angle = std::f32::consts::TAU * count as f32 / total as f32;
            let gap = if multiple {
                0.018_f32.min(angle * 0.10)
            } else {
                0.0
            };
            arcs.push(ServiceArc {
                index,
                start: start + gap,
                end: start + angle - gap,
            });
            start += angle;
        }
        arcs
    }

    fn dimensions(bounds: Rectangle) -> (Point, f32, f32) {
        let center = Point::new(bounds.width / 2.0, bounds.height / 2.0);
        let outer = (bounds.width.min(bounds.height) / 2.0 - 6.0).clamp(0.0, 72.0);
        (center, outer * 0.70, outer)
    }

    fn hovered(&self, bounds: Rectangle, cursor: mouse::Cursor) -> Option<usize> {
        let point = cursor.position_in(bounds)?;
        let (center, inner, outer) = Self::dimensions(bounds);
        let dx = point.x - center.x;
        let dy = point.y - center.y;
        let radius = dx.hypot(dy);
        if outer == 0.0 || radius < inner || radius > outer {
            return None;
        }
        let angle = (dy.atan2(dx) + std::f32::consts::FRAC_PI_2).rem_euclid(std::f32::consts::TAU);
        self.arcs()
            .into_iter()
            .find(|arc| angle >= arc.start && angle <= arc.end)
            .map(|arc| arc.index)
    }
}

fn annular_slice(center: Point, inner: f32, outer: f32, start: f32, end: f32) -> canvas::Path {
    let steps = (((end - start) * 60.0).ceil() as usize).max(1);
    let point = |angle: f32, radius: f32| {
        let theta = angle - std::f32::consts::FRAC_PI_2;
        Point::new(
            center.x + theta.cos() * radius,
            center.y + theta.sin() * radius,
        )
    };
    canvas::Path::new(|p| {
        p.move_to(point(start, outer));
        for step in 1..=steps {
            let angle = start + (end - start) * step as f32 / steps as f32;
            p.line_to(point(angle, outer));
        }
        for step in (0..=steps).rev() {
            let angle = start + (end - start) * step as f32 / steps as f32;
            p.line_to(point(angle, inner));
        }
        p.close();
    })
}

impl canvas::Program<Message> for ServiceDonut {
    type State = Option<usize>;

    fn update(
        &self,
        state: &mut Self::State,
        _: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let hovered = self.hovered(bounds, cursor);
        if *state != hovered {
            *state = hovered;
            return Some(canvas::Action::request_redraw());
        }
        None
    }

    fn draw(
        &self,
        _: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let (center, inner, outer) = Self::dimensions(bounds);
        if outer < 5.0 {
            return vec![frame.into_geometry()];
        }
        let hovered = self.hovered(bounds, cursor);
        frame.stroke(
            &canvas::Path::circle(center, (inner + outer) / 2.0),
            canvas::Stroke::default()
                .with_width(outer - inner)
                .with_color(BORDER.resolve(theme).scale_alpha(0.60)),
        );
        for arc in self.arcs() {
            let (_, color, _) = service_state(SERVICE_STATES[arc.index]);
            let color = color.resolve(theme);
            let color = color.scale_alpha(if hovered.is_some_and(|i| i != arc.index) {
                0.45
            } else {
                1.0
            });
            frame.fill(
                &annular_slice(center, inner, outer, arc.start, arc.end),
                color,
            );
        }
        let font = crate::config::typography().font();
        frame.fill_text(canvas::Text {
            content: self.total().to_string(),
            position: Point::new(center.x, center.y - 8.0),
            size: iced::Pixels(26.0),
            color: crate::style::TEXT.resolve(theme),
            font: iced::Font {
                weight: iced::font::Weight::Semibold,
                ..font
            },
            align_x: iced::advanced::text::Alignment::Center,
            align_y: iced::alignment::Vertical::Center,
            ..canvas::Text::default()
        });
        frame.fill_text(canvas::Text {
            content: "服务总数".into(),
            position: Point::new(center.x, center.y + 16.0),
            size: iced::Pixels(11.0),
            color: MUTED.resolve(theme),
            font,
            align_x: iced::advanced::text::Alignment::Center,
            align_y: iced::alignment::Vertical::Center,
            ..canvas::Text::default()
        });
        if let Some(index) = hovered {
            // Put the hover card alongside the relevant half of the donut,
            // clamped to the canvas so it never spills out of the drawer.
            let (label, color, _) = service_state(SERVICE_STATES[index]);
            let on_left = cursor.position_in(bounds).is_some_and(|p| p.x < center.x);
            let width = 102.0_f32.min((bounds.width - 8.0).max(0.0));
            let height = 46.0;
            let x = if on_left {
                center.x - outer - width - 5.0
            } else {
                center.x + outer + 5.0
            };
            let x = x.clamp(4.0, (bounds.width - width - 4.0).max(4.0));
            let y = if cursor.position_in(bounds).is_some_and(|p| p.y < center.y) {
                4.0
            } else {
                (bounds.height - height - 4.0).max(4.0)
            };
            let origin = Point::new(x, y);
            let path =
                canvas::Path::rounded_rectangle(origin, Size::new(width, height), 7.0.into());
            frame.fill(&path, FIELD.resolve(theme));
            frame.stroke(
                &path,
                canvas::Stroke::default().with_color(BORDER.resolve(theme)),
            );
            frame.fill(
                &canvas::Path::circle(Point::new(x + 11.0, y + 14.0), 3.5),
                color.resolve(theme),
            );
            frame.fill_text(canvas::Text {
                content: label.into(),
                position: Point::new(x + 21.0, y + 14.0),
                size: iced::Pixels(11.0),
                color: crate::style::TEXT.resolve(theme),
                font,
                align_y: iced::alignment::Vertical::Center,
                ..canvas::Text::default()
            });
            frame.fill_text(canvas::Text {
                content: format!("{} 个", self.counts[index]),
                position: Point::new(x + 10.0, y + 33.0),
                size: iced::Pixels(14.0),
                color: crate::style::TEXT.resolve(theme),
                font: iced::Font {
                    weight: iced::font::Weight::Semibold,
                    ..font
                },
                align_y: iced::alignment::Vertical::Center,
                ..canvas::Text::default()
            });
        }
        vec![frame.into_geometry()]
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

fn status_light(collecting: bool, error: bool) -> Light {
    if !collecting {
        Light::Neutral
    } else if error {
        Light::Offline
    } else {
        Light::Online
    }
}

fn detected_system_caption(system: crate::system::ssh::HostSystem) -> Option<String> {
    use crate::system::ssh::HostSystem::*;
    Some(
        match system {
            Unknown | Other => return None,
            Linux => "Linux",
            Ubuntu => "Ubuntu",
            Debian => "Debian",
            Centos => "CentOS",
            Fedora => "Fedora",
            Rhel => "Red Hat Enterprise Linux",
            Rocky => "Rocky Linux",
            AlmaLinux => "AlmaLinux",
            Arch => "Arch Linux",
            Alpine => "Alpine Linux",
            OpenSuse => "openSUSE",
            Kali => "Kali Linux",
            Windows => "Windows",
            Macos => "macOS",
            FreeBsd => "FreeBSD",
        }
        .into(),
    )
}

fn system_caption(system: Option<String>) -> Element<'static, Message> {
    let Some(system) = system else {
        return caption("未知系统").into();
    };

    responsive(move |size| {
        let typography = crate::config::typography();
        let line = |value| {
            raw_caption(value)
                .size(typography.size)
                .wrapping(Wrapping::None)
        };
        let fits = |value: &str| {
            let paragraph = <Renderer as text::Renderer>::Paragraph::with_text(text::Text {
                content: value,
                bounds: Size::INFINITE,
                size: iced::Pixels(typography.size),
                line_height: crate::style::line_height(),
                font: typography.font(),
                align_x: text::Alignment::Left,
                align_y: iced::alignment::Vertical::Top,
                shaping: text::Shaping::Advanced,
                wrapping: Wrapping::None,
            });
            paragraph.min_width() <= size.width
        };
        if fits(&system) {
            return line(system.clone()).into();
        }

        let boundaries: Vec<_> = system.char_indices().map(|(index, _)| index).collect();
        let shorten = |end| format!("{}…", system[..end].trim_end());
        let fitting = boundaries.partition_point(|&end| fits(&shorten(end)));
        let shortened = shorten(boundaries[fitting.saturating_sub(1)]);
        tooltip(
            line(shortened),
            container(raw_caption(system.clone()).wrapping(Wrapping::WordOrGlyph)).max_width(320),
            tooltip::Position::Bottom,
        )
        .gap(4)
        .padding(8)
        .style(|theme| surface(theme, FIELD, 8))
        .into()
    })
    .height(iced::Shrink)
    .into()
}

fn utilization_color(percent: f32) -> UiColor {
    if percent >= 90.0 {
        RED
    } else if percent >= 75.0 {
        GOLD
    } else {
        ACCENT
    }
}

fn format_uptime(seconds: u64) -> String {
    let days = seconds / 86_400;
    let hours = (seconds % 86_400) / 3_600;
    let minutes = (seconds % 3_600) / 60;
    if days > 0 {
        format!("{days} 天 {hours} 小时")
    } else if hours > 0 {
        format!("{hours} 小时 {minutes} 分")
    } else if minutes > 0 {
        format!("{minutes} 分 {} 秒", seconds % 60)
    } else {
        format!("{seconds} 秒")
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
    button(container(ui_text(title).size(11)).center_x(Fill))
        .padding([4, 5])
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

fn stat_tile(label: &'static str, value: String) -> Element<'static, Message> {
    container(
        column![
            caption(label).size(11).wrapping(Wrapping::None),
            heading(value).size(12).wrapping(Wrapping::None),
        ]
        .spacing(2),
    )
    .width(Fill)
    .clip(true)
    .padding([7, 6])
    .style(|theme| surface(theme, FIELD, 8))
    .into()
}

fn load_button(
    range: CpuRange,
    active: CpuRange,
    value: Option<f32>,
    compact: bool,
) -> Element<'static, Message> {
    let label = if compact {
        match range {
            CpuRange::One => "1分",
            CpuRange::Five => "5分",
            CpuRange::Fifteen => "15分",
        }
    } else {
        range.label()
    };
    button(
        column![
            caption(label).size(11),
            ui_text(value.map_or_else(|| "—".into(), |v| format!("{v:.2}"))).size(12),
        ]
        .spacing(2),
    )
    .width(Fill)
    .padding([6, 8])
    .style(move |theme, status| {
        if range == active {
            selected(theme, status)
        } else {
            quiet(theme, status)
        }
    })
    .on_press(Message::SelectMonitorCpuRange(range))
    .into()
}

fn detail_tile(label: &'static str, value: String, color: UiColor) -> Element<'static, Message> {
    container(
        column![
            ui_text(label).size(11).style(color.text_style()),
            ui_text(value)
                .size(10)
                .wrapping(Wrapping::None)
                .style(MUTED.text_style()),
        ]
        .spacing(2),
    )
    .width(Fill)
    .padding([6, 4])
    .style(|theme| surface(theme, FIELD, 8))
    .into()
}

fn usage_percent(data: Option<(u64, u64)>) -> Option<f32> {
    data.filter(|(_, total)| *total > 0)
        .map(|(used, total)| (100.0 * used as f32 / total as f32).clamp(0.0, 100.0))
}

fn usage_bar(percent: Option<f32>) -> Element<'static, Message> {
    let color = percent.map_or(ACCENT, utilization_color);
    progress_bar(0.0..=100.0, percent.unwrap_or(0.0))
        .girth(6)
        .style(move |theme| progress_bar::Style {
            background: BORDER.resolve(theme).scale_alpha(0.6).into(),
            bar: color.resolve(theme).into(),
            border: Border {
                radius: 3.0.into(),
                ..Default::default()
            },
        })
        .into()
}

fn breakdown_bar(parts: Option<[f32; 3]>) -> Element<'static, Message> {
    stacked_bar(
        parts.map(|parts| parts.map(|value| value / 100.0)),
        [ACCENT, GOLD, RED],
    )
}

fn breakdown_legend(parts: Option<[f32; 3]>, compact: bool) -> Element<'static, Message> {
    let user = legend_item("用户", parts.map(|values| values[0]), ACCENT);
    let system = legend_item("系统", parts.map(|values| values[1]), GOLD);
    let io = legend_item("I/O 等待", parts.map(|values| values[2]), RED);
    if compact {
        column![row![user, system].spacing(10), io]
            .spacing(4)
            .into()
    } else {
        row![user, system, io].spacing(10).into()
    }
}

fn legend_item(
    label: &'static str,
    value: Option<f32>,
    color: UiColor,
) -> Element<'static, Message> {
    row![
        container(Space::new().width(6).height(6)).style(move |theme| surface(theme, color, 3)),
        caption(label).size(11),
        ui_text(percent_label(value))
            .size(11)
            .style(color.text_style()),
    ]
    .align_y(iced::Center)
    .spacing(4)
    .into()
}

fn memory_card(data: Option<&Sample>, compact: bool) -> Element<'static, Message> {
    let memory_parts = data.and_then(memory_breakdown);
    let memory = memory_parts
        .map(|(total, parts)| (parts[0], total))
        .or_else(|| data.and_then(|s| s.memory));
    let percent = usage_percent(memory);
    let mut block = column![
        metric_header(
            "内存",
            percent_label(percent),
            percent.map_or(ACCENT, utilization_color)
        ),
        memory_parts.map_or_else(
            || usage_bar(percent),
            |(total, parts)| {
                stacked_bar(
                    Some(parts.map(|bytes| (bytes as f64 / total as f64) as f32)),
                    MEMORY_PARTS.map(|(_, color)| color),
                )
            },
        ),
        caption(memory.map_or_else(
            || "暂无数据".into(),
            |(used, total)| format!("{} / {}", size(used as f64), size(total as f64))
        )),
    ]
    .spacing(7);
    if let Some((_, parts)) = memory_parts {
        let tile = |i: usize| {
            let (label, color) = MEMORY_PARTS[i];
            detail_tile(label, size(parts[i] as f64), color)
        };
        if compact {
            block = block.push(
                column![
                    row![tile(0), tile(1)].spacing(5),
                    row![tile(2), tile(3)].spacing(5),
                ]
                .spacing(5),
            );
        } else {
            block = block.push(row((0..MEMORY_PARTS.len()).map(tile)).spacing(5));
        }
    }
    if let Some((used, total)) = data.and_then(|s| s.swap) {
        block = block.push(caption("交换空间").size(11));
        if total == 0 {
            block = block.push(caption("Swap 未启用"));
        } else {
            let percent = usage_percent(Some((used, total)));
            block = block
                .push(
                    row![
                        heading(format!("{} / {}", size(used as f64), size(total as f64)))
                            .size(12)
                            .width(Fill),
                        ui_text(percent_label(percent))
                            .size(11)
                            .style(MUTED.text_style()),
                    ]
                    .align_y(iced::Center)
                    .spacing(5),
                )
                .push(usage_bar(percent));
        }
    }
    card(block)
}

const MEMORY_PARTS: [(&str, UiColor); 4] = [
    ("已用", ACCENT),
    ("缓冲区", GOLD),
    ("页面缓存", SUCCESS),
    ("空闲", MUTED),
];

fn memory_breakdown(sample: &Sample) -> Option<(u64, [u64; 4])> {
    let (_, total) = sample.memory.filter(|(_, total)| *total > 0)?;
    let [free, _, buffers, cached] = sample.memory_parts?;
    // MemAvailable includes reclaimable memory and overlaps the cache.
    let used = total
        .checked_sub(free)?
        .checked_sub(buffers)?
        .checked_sub(cached)?;
    Some((total, [used, buffers, cached, free]))
}

fn storage_card(data: Option<&Sample>, loading: bool) -> Element<'static, Message> {
    let mut block = column![].spacing(9);
    let Some(sample) = data else {
        let pending = if loading {
            loading_panel(ACCENT, 52, Some("等待可用采样"))
        } else {
            caption("等待可用采样").into()
        };
        return card(column![heading("存储空间"), pending].spacing(9));
    };
    block = block.push(
        row![
            heading("存储空间").width(Fill),
            caption(if sample.mounts.is_empty() {
                String::new()
            } else {
                format!("{} 个挂载点", sample.mounts.len())
            }),
        ]
        .align_y(iced::Center)
        .spacing(5),
    );
    if sample.mounts.is_empty() {
        block = block.push(usage_content("系统盘", sample.disk));
    } else {
        for (mount, used, total) in &sample.mounts {
            block = block.push(usage_content(mount.clone(), Some((*used, *total))));
        }
    }
    card(block)
}

fn tab_button(
    title: &'static str,
    symbol: Icon,
    tab: Tab,
    active: Tab,
) -> Element<'static, Message> {
    let color = if tab == active { ACCENT } else { MUTED };
    button(
        container(
            row![icon(symbol, color, 14), ui_text(title).size(12)]
                .spacing(5)
                .align_y(iced::Center),
        )
        .center_x(Fill),
    )
    .width(Fill)
    .padding([6, 5])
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
        .padding(11)
        .style(|theme| container::Style {
            border: Border {
                color: BORDER.resolve(theme).scale_alpha(0.55),
                width: 1.0,
                radius: 12.0.into(),
            },
            ..surface(theme, TERMINAL_MONITOR_PANEL, 12)
        })
        .into()
}

fn metric_header(
    title: impl Into<String>,
    value: String,
    color: UiColor,
) -> Element<'static, Message> {
    row![
        heading(title.into())
            .wrapping(Wrapping::WordOrGlyph)
            .width(Fill),
        heading(value).size(16).style(color.text_style())
    ]
    .align_y(iced::Center)
    .spacing(5)
    .into()
}

pub(super) fn percent_label(percent: Option<f32>) -> String {
    percent.map_or_else(|| "—".into(), |v| format!("{v:.1}%"))
}

fn usage_content(title: impl Into<String>, data: Option<(u64, u64)>) -> Element<'static, Message> {
    let percent = usage_percent(data);
    column![
        metric_header(
            title,
            percent_label(percent),
            percent.map_or(ACCENT, utilization_color)
        ),
        usage_bar(percent),
        caption(data.map_or_else(
            || "暂无数据".into(),
            |(used, total)| format!("{} / {}", size(used as f64), size(total as f64))
        )),
    ]
    .spacing(6)
    .into()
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
            caption(title).style(color.text_style()),
            heading(rate_label(value))
                .size(15)
                .style(color.text_style()),
            chart(network_series(values), Vec::new(), max, 34, color),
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

type Series = Vec<(f32, Option<f64>)>;

fn cpu_series(history: &VecDeque<Reading>, range: CpuRange) -> Series {
    let Some(latest) = history.back() else {
        return Vec::new();
    };
    let span = range.duration();
    let mut series = Vec::new();
    let mut previous = None;
    for reading in history {
        let age = latest.at.duration_since(reading.at);
        if age > span {
            continue;
        }
        let x = 1.0 - age.as_secs_f32() / span.as_secs_f32();
        if previous.is_some_and(|at| reading.at.duration_since(at) > SAMPLE_INTERVAL * 2) {
            series.push((x, None));
        }
        series.push((x, reading.cpu.map(f64::from)));
        previous = Some(reading.at);
    }
    series
}

fn network_series(values: Vec<Option<f64>>) -> Series {
    let offset = NETWORK_HISTORY_POINTS - values.len();
    values
        .into_iter()
        .enumerate()
        .map(|(i, value)| {
            let x = (offset + i) as f32 / (NETWORK_HISTORY_POINTS - 1) as f32;
            (x, value)
        })
        .collect()
}

fn peak(values: &[Option<f64>]) -> Option<f64> {
    values.iter().flatten().copied().reduce(f64::max)
}

fn chart(
    primary: Series,
    secondary: Series,
    max: f64,
    height: u32,
    color: UiColor,
) -> Element<'static, Message> {
    if primary
        .iter()
        .chain(&secondary)
        .all(|(_, value)| value.is_none())
    {
        let caption = (height >= 56).then_some("等待趋势数据");
        return loading_panel(color, height, caption);
    }
    charts::trend_chart(primary, secondary, max, height, color)
}

fn loading_panel(
    color: UiColor,
    height: u32,
    label: Option<&'static str>,
) -> Element<'static, Message> {
    let dots = canvas(Loading { color }).width(Fill).height(20);
    let body: Element<'static, Message> = if let Some(label) = label {
        column![
            dots,
            container(caption(label).size(11))
                .width(Fill)
                .center_x(Fill)
        ]
        .spacing(2)
        .width(Fill)
        .into()
    } else {
        dots.into()
    };
    container(body).center_y(height).width(Fill).into()
}

struct Loading {
    color: UiColor,
}

struct LoadingState {
    started: Instant,
    now: Instant,
}

impl Default for LoadingState {
    fn default() -> Self {
        let now = Instant::now();
        Self { started: now, now }
    }
}

impl canvas::Program<Message> for Loading {
    type State = LoadingState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        if let Event::Window(window::Event::RedrawRequested(at)) = event {
            state.now = state.now.max(*at);
            return Some(canvas::Action::request_redraw_at(
                *at + CHART_FRAME_INTERVAL,
            ));
        }
        None
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let w = frame.width();
        let h = frame.height();
        let color = self.color.resolve(theme);
        let elapsed = state
            .now
            .saturating_duration_since(state.started)
            .as_secs_f32();
        let spacing = 11.0;
        let start = w / 2.0 - spacing;
        let base_y = h / 2.0 + 2.0;
        for index in 0..3 {
            let phase = (elapsed * 1.9 - index as f32 * 0.16).rem_euclid(1.0);
            let lift = (std::f32::consts::PI * phase).sin().max(0.0);
            frame.fill(
                &canvas::Path::circle(
                    Point::new(start + index as f32 * spacing, base_y - lift * 5.0),
                    2.4 + 0.6 * lift,
                ),
                color.scale_alpha(0.22 + 0.68 * lift),
            );
        }
        vec![frame.into_geometry()]
    }
}

fn entrance_progress(elapsed: Duration) -> f32 {
    let t = (elapsed.as_secs_f32() / CHART_ENTRANCE.as_secs_f32()).clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

// Align all four edges in window coordinates before converting back to
// the canvas. Leave room for the last sample even at 0% or 100% usage.
fn trend_plot(bounds: Rectangle) -> Rectangle {
    Rectangle {
        x: bounds.x.round() - bounds.x,
        y: bounds.y.round() - bounds.y,
        width: (bounds.x + bounds.width).round() - bounds.x.round(),
        height: (bounds.y + bounds.height).round() - bounds.y.round(),
    }
    .shrink(4.0)
}

fn reveal_points(points: impl IntoIterator<Item = Point>, limit: f32) -> Vec<Point> {
    let points = points.into_iter();
    let mut visible = Vec::with_capacity(points.size_hint().1.unwrap_or_default());
    for point in points {
        if point.x <= limit {
            visible.push(point);
        } else {
            if let Some(&previous) = visible.last()
                && limit > previous.x
            {
                let span = point.x - previous.x;
                if span > f32::EPSILON {
                    let ratio = ((limit - previous.x) / span).clamp(0.0, 1.0);
                    visible.push(Point::new(
                        limit,
                        previous.y + (point.y - previous.y) * ratio,
                    ));
                }
            }
            break;
        }
    }
    visible
}

fn revealed_segments(
    values: &[(f32, Option<f64>)],
    plot: Rectangle,
    max: f64,
    limit: f32,
) -> impl Iterator<Item = Vec<Point>> {
    let baseline = plot.y + plot.height;
    values
        .split(|(_, value)| value.is_none())
        .filter(|segment| !segment.is_empty())
        .map(move |segment| {
            let points = segment.iter().filter_map(|&(position, value)| {
                let ratio = (value? / max).clamp(0.0, 1.0) as f32;
                Some(Point::new(
                    plot.x + position * plot.width,
                    baseline - plot.height * ratio,
                ))
            });
            reveal_points(points, limit)
        })
}

// Canvas fallback aligns plateaus in logical coordinates. The shader maps
// unrounded samples into the physical plot after applying the display scale.
fn trend_segments(
    values: &[(f32, Option<f64>)],
    plot: Rectangle,
    max: f64,
    limit: f32,
) -> impl Iterator<Item = Vec<Point>> {
    revealed_segments(values, plot, max, limit).map(move |mut visible| {
        // Only snap horizontal runs. Rounding every vertex would stair-step
        // shallow slopes and collapse closely spaced samples.
        for run in visible.chunk_by_mut(|a, b| a.y == b.y) {
            if run.len() > 1 {
                let y = plot.y + (run[0].y - plot.y).round();
                for point in run {
                    point.y = y;
                }
            }
        }
        visible
    })
}

pub(super) fn size(bytes: f64) -> String {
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

fn collection_button(light: Light) -> Element<'static, Message> {
    button(
        container(light.breathe(8.0))
            .width(Fill)
            .height(Fill)
            .center(Fill),
    )
    .style(quiet)
    .padding(0)
    .width(28)
    .height(28)
    .on_press(Message::ToggleMonitorCollection)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn service_donut_hits_only_nonempty_painted_segments() {
        let donut = ServiceDonut {
            counts: [2, 0, 1, 0, 1, 0, 0, 0, 0],
        };
        let bounds = Rectangle {
            x: 20.0,
            y: 30.0,
            width: 200.0,
            height: 170.0,
        };
        let (center, inner, outer) = ServiceDonut::dimensions(bounds);
        let at = |angle: f32, radius: f32| {
            let theta = angle - std::f32::consts::FRAC_PI_2;
            mouse::Cursor::Available(Point::new(
                bounds.x + center.x + theta.cos() * radius,
                bounds.y + center.y + theta.sin() * radius,
            ))
        };
        let radius = (inner + outer) / 2.0;
        assert_eq!(donut.total(), 4);
        assert_eq!(donut.hovered(bounds, at(1.0, radius)), Some(0));
        assert_eq!(donut.hovered(bounds, at(3.5, radius)), Some(2));
        assert_eq!(donut.hovered(bounds, at(5.5, radius)), Some(4));
        assert_eq!(donut.hovered(bounds, at(0.0, radius)), None);
        assert_eq!(donut.hovered(bounds, at(1.0, 0.0)), None);
        assert_eq!(donut.hovered(bounds, at(1.0, outer + 2.0)), None);
        let empty = ServiceDonut {
            counts: [0; SERVICE_STATES.len()],
        };
        assert!(empty.arcs().is_empty());
        assert_eq!(empty.hovered(bounds, at(1.0, radius)), None);
        let full = ServiceDonut {
            counts: [1, 0, 0, 0, 0, 0, 0, 0, 0],
        };
        assert_eq!(full.hovered(bounds, at(0.1, radius)), Some(0));
    }

    #[test]
    fn assistant_monitor_uses_only_matching_cache_and_explains_pause() {
        let mut monitor = Monitor::default();
        assert!(monitor.assistant_summary(1).is_err());
        monitor.active = Some(7);
        monitor.snapshot = Some((
            Sample {
                system: Some("fixture".into()),
                memory: Some((10, 20)),
                ..Sample::default()
            },
            Instant::now(),
        ));
        monitor.paused = true;
        assert!(monitor.assistant_summary(8).is_err());
        let report = monitor.assistant_summary(7).unwrap();
        assert!(
            report.contains("fixture") && report.contains("已暂停") && report.contains("10 / 20")
        );
        assert!(report.contains("CPU：未知"));
    }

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
    fn reset_clears_history_and_discards_the_inflight_baseline() {
        let mut monitor = Monitor {
            active: Some(1),
            request: 7,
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
    fn collection_defaults_on_and_pause_ignores_old_results_without_clearing_data() {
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
        assert!(monitor.collecting());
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
    fn status_light_matches_collection_and_sampling_state() {
        assert_eq!(status_light(false, false), Light::Neutral);
        assert_eq!(status_light(false, true), Light::Neutral);
        assert_eq!(status_light(true, false), Light::Online);
        assert_eq!(status_light(true, true), Light::Offline);
    }

    #[test]
    fn monitor_history_stays_bounded_and_keeps_unknown_distinct_from_zero() {
        let mut monitor = Monitor {
            active: Some(1),
            request: 1,
            ..Monitor::default()
        };
        let latest = Instant::now();
        for i in (1..=320).rev() {
            monitor.history.push_back(Reading {
                at: latest - SAMPLE_INTERVAL * i,
                cpu: Some(i as f32),
                speed: None,
            });
        }
        monitor.receive(1, 1, Err("unavailable".into()));
        assert_eq!(monitor.history.len(), 300);
        assert_eq!(monitor.history.front().and_then(|p| p.cpu), Some(299.0));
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
    fn cpu_ranges_filter_and_position_samples_by_elapsed_time() {
        let latest = Instant::now();
        let history = [901, 900, 301, 300, 61, 60, 3, 0].map(|age| Reading {
            at: latest - Duration::from_secs(age),
            cpu: Some(age as f32),
            speed: None,
        });
        let history = VecDeque::from(history);
        for (range, expected) in [
            (CpuRange::One, &[60.0, 3.0, 0.0][..]),
            (CpuRange::Five, &[300.0, 61.0, 60.0, 3.0, 0.0][..]),
            (
                CpuRange::Fifteen,
                &[900.0, 301.0, 300.0, 61.0, 60.0, 3.0, 0.0][..],
            ),
        ] {
            let series = cpu_series(&history, range);
            assert_eq!(series[0], (0.0, Some(expected[0])));
            assert_eq!(series[series.len() - 1], (1.0, Some(0.0)));
            assert_eq!(
                series
                    .iter()
                    .filter_map(|&(_, value)| value)
                    .collect::<Vec<_>>(),
                expected,
            );
        }
        let one_minute = cpu_series(&history, CpuRange::One);
        assert_eq!(one_minute[1], (0.95, None));
        assert_eq!(one_minute[2], (0.95, Some(3.0)));
    }

    #[test]
    fn memory_breakdown_counts_reclaimable_memory_only_once() {
        let mut sample = Sample {
            memory: Some((25, 100)),
            memory_parts: Some([30, 75, 5, 40]),
            ..Sample::default()
        };
        assert_eq!(memory_breakdown(&sample), Some((100, [25, 5, 40, 30])));
        sample.memory_parts = Some([30, 70, 5, 40]);
        assert_eq!(memory_breakdown(&sample), Some((100, [25, 5, 40, 30])));
        sample.memory_parts = Some([60, 70, 5, 40]);
        assert_eq!(memory_breakdown(&sample), None);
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

    #[test]
    fn plot_aligns_fractional_layout_and_keeps_end_markers_inside() {
        let bounds = Rectangle::new(Point::new(7.625, 28.25), Size::new(141.75, 34.0));
        let plot = trend_plot(bounds);
        for (origin, start, span, length) in [
            (bounds.x, plot.x, plot.width, bounds.width),
            (bounds.y, plot.y, plot.height, bounds.height),
        ] {
            assert_eq!((origin + start).fract(), 0.0);
            assert_eq!((origin + start + span).fract(), 0.0);
            assert!(start >= 3.5 && start + span + 3.5 <= length);
        }
    }

    #[test]
    fn trend_aligns_plateaus_without_rounding_peaks_or_bridging_gaps() {
        let plot = Rectangle::new(Point::new(4.0, 3.75), Size::new(100.0, 26.0));
        let values = vec![
            (0.0, Some(20.0)),
            (0.1, Some(20.0)),
            (0.25, None),
            (0.5, Some(0.0)),
            (0.505, Some(95.0)),
            (1.0, Some(0.0)),
        ];
        let segments: Vec<_> = trend_segments(&values, plot, 100.0, 104.0).collect();
        assert_eq!(segments.len(), 2);
        assert_eq!(
            segments[0],
            [Point::new(4.0, 24.75), Point::new(14.0, 24.75)]
        );
        assert_eq!(segments[1].len(), 3);
        assert!(segments[1][1].distance(Point::new(54.5, 5.05)) < 0.001);
    }

    #[test]
    fn chart_entrance_starts_empty_and_settles_at_full_reveal() {
        assert_eq!(entrance_progress(Duration::ZERO), 0.0);
        assert_eq!(entrance_progress(CHART_ENTRANCE), 1.0);
        assert_eq!(
            entrance_progress(CHART_ENTRANCE + Duration::from_secs(1)),
            1.0
        );
        let mut previous = 0.0;
        for step in 1..=20 {
            let progress = entrance_progress(CHART_ENTRANCE * step / 20);
            assert!(progress >= previous && progress <= 1.0);
            previous = progress;
        }
    }

    #[test]
    fn reveal_clips_and_interpolates_the_frontier() {
        let points = [
            Point::new(10.0, 4.0),
            Point::new(20.0, 10.0),
            Point::new(30.0, 0.0),
        ];
        assert!(reveal_points(points, 5.0).is_empty());
        assert_eq!(reveal_points(points, 10.0), vec![Point::new(10.0, 4.0)]);
        let partial = reveal_points(points, 15.0);
        assert_eq!(partial.len(), 2);
        assert_eq!(partial[1].x, 15.0);
        assert!((partial[1].y - 7.0).abs() < 0.001);
        assert_eq!(reveal_points(points, 100.0), points);
    }
}
