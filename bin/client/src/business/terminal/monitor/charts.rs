use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::Instant,
};

use iced::{
    Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget,
        graphics::{self, geometry::Renderer as _},
        layout,
        renderer::{self, Renderer as _},
        widget::{Tree, tree},
    },
    mouse, wgpu,
    widget::{canvas, shader},
    window,
};

use super::{
    CHART_ENTRANCE, CHART_FRAME_INTERVAL, Message, Series, entrance_progress, trend_plot,
    trend_segments,
};
use crate::style::{BORDER, SUCCESS, TERMINAL_MONITOR_PANEL, UiColor};

const MAX_SERIES_POINTS: usize = 340;
const POINT_SLOTS_PER_CHART: usize = MAX_SERIES_POINTS * 2;
const GAP_SENTINEL: f32 = -1e5;

pub(super) fn stacked_bar<const N: usize>(
    fractions: Option<[f32; N]>,
    colors: [UiColor; N],
) -> Element<'static, Message> {
    Element::new(StackedBar { fractions, colors })
}

struct StackedBar<const N: usize> {
    fractions: Option<[f32; N]>,
    colors: [UiColor; N],
}

impl<const N: usize> Widget<Message, Theme, Renderer> for StackedBar<N> {
    fn tag(&self) -> tree::Tag {
        struct Tag;
        tree::Tag::of::<Tag>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fixed(8.0))
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::atomic(limits, Length::Fill, Length::Fixed(8.0))
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if bounds.width <= 0.0 || bounds.height <= 0.0 || bounds.intersection(viewport).is_none() {
            return;
        }

        let track_col = BORDER.resolve(theme).scale_alpha(0.55);
        let mut ends = [0.0_f32; 4];
        let mut cols = [Color::TRANSPARENT; 4];
        let mut count = 0usize;
        if let Some(fractions) = self.fractions {
            let mut start = 0.0_f32;
            for (fraction, color) in fractions.into_iter().zip(self.colors) {
                let end = (start + fraction.max(0.0)).min(1.0);
                if end > start && count < 4 {
                    ends[count] = end;
                    cols[count] = color.resolve(theme);
                    count += 1;
                }
                start = end;
            }
        }

        if let Renderer::Primary(_) = renderer {
            let widget = shader(StackedBarProgram {
                track_col,
                ends,
                cols,
                count: count as u32,
            })
            .width(Length::Fill)
            .height(Length::Fill);
            <shader::Shader<Message, StackedBarProgram> as Widget<Message, Theme, Renderer>>::draw(
                &widget, tree, renderer, theme, style, layout, cursor, viewport,
            );
            return;
        }

        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let w = frame.width();
        let h = frame.height();
        frame.fill(
            &canvas::Path::rounded_rectangle(Point::ORIGIN, Size::new(w, h), (h / 2.0).into()),
            track_col,
        );
        let mut start = 0.0_f32;
        for i in 0..count {
            let end = ends[i];
            let width = (end - start) * w;
            if width > 0.0 {
                let radius = (h / 2.0).min(width);
                let left = if start == 0.0 { radius } else { 0.0 };
                let right = if end >= 1.0 - f32::EPSILON {
                    radius
                } else {
                    0.0
                };
                frame.fill(
                    &canvas::Path::rounded_rectangle(
                        Point::new(start * w, 0.0),
                        Size::new(width, h),
                        iced::border::Radius {
                            top_left: left,
                            top_right: right,
                            bottom_right: right,
                            bottom_left: left,
                        },
                    ),
                    cols[i],
                );
            }
            start = end;
        }
        renderer.with_translation(Vector::new(bounds.x, bounds.y), |renderer| {
            renderer.draw_geometry(frame.into_geometry());
        });
    }
}

struct StackedBarProgram {
    track_col: Color,
    ends: [f32; 4],
    cols: [Color; 4],
    count: u32,
}

impl shader::Program<Message> for StackedBarProgram {
    type State = ();
    type Primitive = StackedBarPrimitive;

    fn draw(&self, _: &(), _: mouse::Cursor, _: Rectangle) -> Self::Primitive {
        let pack = |c: Color| graphics::color::pack(c).components();
        StackedBarPrimitive {
            track_col: pack(self.track_col),
            ends: self.ends,
            cols: self.cols.map(pack),
            count: self.count,
            slot: AtomicU32::new(0),
        }
    }
}

#[derive(Debug)]
struct StackedBarPrimitive {
    track_col: [f32; 4],
    ends: [f32; 4],
    cols: [[f32; 4]; 4],
    count: u32,
    slot: AtomicU32,
}

#[derive(Clone, Copy)]
struct StackedBarInstance {
    rect: [f32; 4],
    track_col: [f32; 4],
    ends: [f32; 4],
    col0: [f32; 4],
    col1: [f32; 4],
    col2: [f32; 4],
    col3: [f32; 4],
    params: [f32; 4], // [count, scale, 0, 0]
}

impl StackedBarInstance {
    const WORDS: usize = 32;
    const STRIDE: u64 = (Self::WORDS * 4) as u64;

    fn to_bytes(self) -> [u8; Self::WORDS * 4] {
        let mut out = [0u8; Self::WORDS * 4];
        let groups = [
            self.rect,
            self.track_col,
            self.ends,
            self.col0,
            self.col1,
            self.col2,
            self.col3,
            self.params,
        ];
        let mut idx = 0;
        for group in groups {
            for word in group {
                out[idx * 4..(idx + 1) * 4].copy_from_slice(&word.to_ne_bytes());
                idx += 1;
            }
        }
        out
    }
}

struct StackedBarPipeline {
    pipeline: wgpu::RenderPipeline,
    instances: Vec<StackedBarInstance>,
    buffer: wgpu::Buffer,
    capacity: usize,
}

const STACKED_BAR_WGSL: &str = r#"
struct InstanceInput {
    @location(0) rect: vec4<f32>,
    @location(1) track_col: vec4<f32>,
    @location(2) ends: vec4<f32>,
    @location(3) col0: vec4<f32>,
    @location(4) col1: vec4<f32>,
    @location(5) col2: vec4<f32>,
    @location(6) col3: vec4<f32>,
    @location(7) params: vec4<f32>,
}

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) rect: vec4<f32>,
    @location(1) @interpolate(flat) track_col: vec4<f32>,
    @location(2) @interpolate(flat) ends: vec4<f32>,
    @location(3) @interpolate(flat) col0: vec4<f32>,
    @location(4) @interpolate(flat) col1: vec4<f32>,
    @location(5) @interpolate(flat) col2: vec4<f32>,
    @location(6) @interpolate(flat) col3: vec4<f32>,
    @location(7) @interpolate(flat) params: vec4<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32, inst: InstanceInput) -> VertexOutput {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0,  1.0),
    );
    var out: VertexOutput;
    out.position = vec4<f32>(corners[vertex_index], 0.0, 1.0);
    out.rect = inst.rect;
    out.track_col = inst.track_col;
    out.ends = inst.ends;
    out.col0 = inst.col0;
    out.col1 = inst.col1;
    out.col2 = inst.col2;
    out.col3 = inst.col3;
    out.params = inst.params;
    return out;
}

fn premul(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(c.rgb * c.a, c.a);
}

fn over(top: vec4<f32>, bottom: vec4<f32>) -> vec4<f32> {
    return top + bottom * (1.0 - top.a);
}

fn sd_pill(p: vec2<f32>, half_size: vec2<f32>) -> f32 {
    let r = min(half_size.x, half_size.y);
    let q = abs(p) - half_size + vec2<f32>(r, r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0, 0.0))) - r;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let snapped_min = round(input.rect.xy + vec2<f32>(0.001, 0.001));
    let snapped_max = round(input.rect.xy + input.rect.zw + vec2<f32>(0.001, 0.001));
    let size = max(snapped_max - snapped_min, vec2<f32>(1.0, 1.0));
    let half_size = size * 0.5;
    let p = input.position.xy - (snapped_min + half_size);

    let d_outer = sd_pill(p, half_size);
    let outer_cov = clamp(0.5 - d_outer, 0.0, 1.0);
    if (outer_cov <= 0.0) {
        return vec4<f32>(0.0);
    }

    var col = premul(input.track_col);
    let count = i32(input.params.x + 0.5);
    if (count > 0) {
        let ends = array<f32, 4>(input.ends.x, input.ends.y, input.ends.z, input.ends.w);
        let cols = array<vec4<f32>, 4>(input.col0, input.col1, input.col2, input.col3);
        let total_end = clamp(ends[count - 1], 0.0, 1.0);
        let fill_w = total_end * size.x;
        let x_local = input.position.xy.x - snapped_min.x;

        // If total fill doesn't reach 100%, keep its right edge straight just like a stacked bar,
        // while clipping cleanly to the outer pill contour on the left (and right when 100%).
        var fill_cov = 1.0;
        if (total_end < 0.999) {
            fill_cov = clamp(0.5 - (x_local - fill_w), 0.0, 1.0);
        }

        if (fill_cov > 0.0) {
            var seg_col = cols[0];
            var start_px = 0.0;
            for (var i: i32 = 0; i < count; i = i + 1) {
                let end_px = ends[i] * size.x;
                if (i > 0) {
                    let t = clamp(0.5 + (x_local - start_px), 0.0, 1.0);
                    seg_col = mix(seg_col, cols[i], t);
                }
                start_px = end_px;
            }
            let bar_pm = premul(vec4<f32>(seg_col.rgb, seg_col.a * fill_cov));
            col = over(bar_pm, col);
        }
    }

    return col * outer_cov;
}
"#;

impl shader::Pipeline for StackedBarPipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("oshell.monitor.stacked_bar.shader"),
            source: wgpu::ShaderSource::Wgsl(STACKED_BAR_WGSL.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("oshell.monitor.stacked_bar.layout"),
            bind_group_layouts: &[],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("oshell.monitor.stacked_bar.pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: StackedBarInstance::STRIDE,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x4,
                        1 => Float32x4,
                        2 => Float32x4,
                        3 => Float32x4,
                        4 => Float32x4,
                        5 => Float32x4,
                        6 => Float32x4,
                        7 => Float32x4,
                    ],
                }],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Cw,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        const INITIAL_CAPACITY: usize = 8;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("oshell.monitor.stacked_bar.instances"),
            size: INITIAL_CAPACITY as u64 * StackedBarInstance::STRIDE,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            instances: Vec::with_capacity(INITIAL_CAPACITY),
            buffer,
            capacity: INITIAL_CAPACITY,
        }
    }

    fn trim(&mut self) {
        self.instances.clear();
    }
}

impl shader::Primitive for StackedBarPrimitive {
    type Pipeline = StackedBarPipeline;

    fn prepare(
        &self,
        pipeline: &mut Self::Pipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        viewport: &shader::Viewport,
    ) {
        let scale = viewport.scale_factor();
        let instance = StackedBarInstance {
            rect: [
                bounds.x * scale,
                bounds.y * scale,
                bounds.width * scale,
                bounds.height * scale,
            ],
            track_col: self.track_col,
            ends: self.ends,
            col0: self.cols[0],
            col1: self.cols[1],
            col2: self.cols[2],
            col3: self.cols[3],
            params: [self.count as f32, scale, 0.0, 0.0],
        };
        let slot = pipeline.instances.len();
        pipeline.instances.push(instance);
        self.slot.store(slot as u32, Ordering::Relaxed);

        if pipeline.instances.len() > pipeline.capacity {
            let new_capacity = (pipeline.capacity * 2).max(pipeline.instances.len());
            pipeline.buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("oshell.monitor.stacked_bar.instances"),
                size: new_capacity as u64 * StackedBarInstance::STRIDE,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            pipeline.capacity = new_capacity;
            let mut all =
                Vec::with_capacity(pipeline.instances.len() * StackedBarInstance::STRIDE as usize);
            for item in &pipeline.instances {
                all.extend_from_slice(&item.to_bytes());
            }
            queue.write_buffer(&pipeline.buffer, 0, &all);
        } else {
            queue.write_buffer(
                &pipeline.buffer,
                slot as u64 * StackedBarInstance::STRIDE,
                &instance.to_bytes(),
            );
        }
    }

    fn draw(&self, pipeline: &Self::Pipeline, render_pass: &mut wgpu::RenderPass<'_>) -> bool {
        let slot = self.slot.load(Ordering::Relaxed);
        if (slot as usize) >= pipeline.instances.len() {
            return true;
        }
        render_pass.set_pipeline(&pipeline.pipeline);
        render_pass.set_vertex_buffer(0, pipeline.buffer.slice(..));
        render_pass.draw(0..6, slot..slot + 1);
        true
    }
}

pub(super) fn trend_chart(
    primary: Series,
    secondary: Series,
    max: f64,
    height: u32,
    color: UiColor,
) -> Element<'static, Message> {
    Element::new(TrendWidget {
        primary,
        secondary,
        max,
        height: height as f32,
        color,
    })
}

struct TrendWidget {
    primary: Series,
    secondary: Series,
    max: f64,
    height: f32,
    color: UiColor,
}

struct TrendState {
    started: Instant,
    now: Instant,
}

impl Default for TrendState {
    fn default() -> Self {
        let now = Instant::now();
        Self { started: now, now }
    }
}

fn flatten_series_points(
    values: &[(f32, Option<f64>)],
    plot: Rectangle,
    max: f64,
    limit: f32,
) -> (Vec<[f32; 2]>, Option<Point>) {
    let mut flat = Vec::new();
    let mut frontier = None;
    for segment in super::revealed_segments(values, plot, max, limit) {
        let Some(&last) = segment.last() else {
            continue;
        };
        frontier = Some(last);
        if segment.len() < 2 {
            continue;
        }
        if !flat.is_empty() && flat.len() < MAX_SERIES_POINTS {
            // Keep x sorted so the fragment shader can search across gaps.
            flat.push([segment[0].x, GAP_SENTINEL]);
        }
        for point in segment {
            if flat.len() >= MAX_SERIES_POINTS {
                break;
            }
            flat.push([point.x, point.y]);
        }
    }
    (flat, frontier)
}

impl Widget<Message, Theme, Renderer> for TrendWidget {
    fn tag(&self) -> tree::Tag {
        struct Tag;
        tree::Tag::of::<Tag>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(TrendState::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fixed(self.height))
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::atomic(limits, Length::Fill, Length::Fixed(self.height))
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<TrendState>();
        if let Event::Window(window::Event::RedrawRequested(at)) = event {
            state.now = state.now.max(*at);
            if state.now.saturating_duration_since(state.started) < CHART_ENTRANCE {
                shell.request_redraw_at(*at + CHART_FRAME_INTERVAL);
            }
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if bounds.width <= 8.0 || bounds.height <= 8.0 || bounds.intersection(viewport).is_none() {
            return;
        }

        let state = tree.state.downcast_ref::<TrendState>();
        let progress = entrance_progress(state.now.saturating_duration_since(state.started));
        let grid_col = BORDER.resolve(theme).scale_alpha(0.35 + 0.65 * progress);
        let divisions = if bounds.height < 56.0 { 2 } else { 4 };
        let primary_col = self.color.resolve(theme);
        let secondary_col = SUCCESS.resolve(theme);

        if let Renderer::Primary(_) = renderer {
            let local_plot = Rectangle::new(
                Point::new(4.0, 4.0),
                Size::new(
                    (bounds.width - 8.0).max(1.0),
                    (bounds.height - 8.0).max(1.0),
                ),
            );
            let limit = local_plot.x + local_plot.width * progress;
            let (primary_pts, primary_marker) =
                flatten_series_points(&self.primary, local_plot, self.max, limit);
            let (secondary_pts, secondary_marker) = if self.secondary.is_empty() {
                (Vec::new(), None)
            } else {
                flatten_series_points(&self.secondary, local_plot, self.max, limit)
            };

            let widget = shader(TrendShaderProgram {
                primary_pts,
                secondary_pts,
                primary_marker,
                secondary_marker,
                primary_col,
                secondary_col,
                grid_col,
                progress,
                divisions: divisions as u32,
                dual_series: !self.secondary.is_empty(),
            })
            .width(Length::Fill)
            .height(Length::Fill);
            <shader::Shader<Message, TrendShaderProgram> as Widget<Message, Theme, Renderer>>::draw(
                &widget, tree, renderer, theme, style, layout, cursor, viewport,
            );
            return;
        }

        let plot = trend_plot(bounds);
        if plot.width <= 0.0 || plot.height <= 0.0 {
            return;
        }
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let limit = plot.x + plot.width * progress;
        let baseline = plot.y + plot.height;
        for i in 0..divisions {
            let y = baseline - (plot.height * i as f32 / divisions as f32).round();
            frame.fill_rectangle(
                Point::new(0.0, y),
                Size::new(bounds.width, 1.0),
                if i == 0 {
                    grid_col
                } else {
                    grid_col.scale_alpha(0.45)
                },
            );
        }

        let mut traces = Vec::with_capacity(2);
        let mut markers = Vec::with_capacity(2);
        for (values, color) in [
            (&self.secondary, secondary_col),
            (&self.primary, primary_col),
        ] {
            if values.is_empty() {
                continue;
            }
            let gradient =
                canvas::gradient::Linear::new(Point::new(0.0, plot.y), Point::new(0.0, baseline))
                    .add_stop(0.0, color.scale_alpha(0.12 * progress))
                    .add_stop(1.0, color.scale_alpha(0.0));
            let mut frontier = None;
            for visible in trend_segments(values, plot, self.max, limit) {
                let Some(&last) = visible.last() else {
                    continue;
                };
                frontier = Some(last);
                if visible.len() < 2 {
                    continue;
                }
                let trace = |path: &mut canvas::path::Builder| {
                    path.move_to(visible[0]);
                    for &point in &visible[1..] {
                        path.line_to(point);
                    }
                };
                let fill = canvas::Path::new(|path| {
                    trace(path);
                    path.line_to(Point::new(last.x, baseline));
                    path.line_to(Point::new(visible[0].x, baseline));
                    path.close();
                });
                frame.fill(&fill, gradient);
                traces.push((canvas::Path::new(trace), color));
            }
            if let Some(point) = frontier {
                markers.push((point, color));
            }
        }

        let stroke = canvas::Stroke::default()
            .with_width(2.0)
            .with_line_join(canvas::LineJoin::Round)
            .with_line_cap(canvas::LineCap::Round);
        let background = TERMINAL_MONITOR_PANEL.resolve(theme);
        for (trace, color) in traces {
            if !self.secondary.is_empty() {
                frame.stroke(&trace, stroke.with_color(background).with_width(3.5));
            }
            frame.stroke(&trace, stroke.with_color(color));
        }
        for (point, color) in markers {
            frame.fill(&canvas::Path::circle(point, 3.5), background);
            frame.fill(&canvas::Path::circle(point, 2.5), color);
        }
        renderer.with_translation(Vector::new(bounds.x, bounds.y), |renderer| {
            renderer.draw_geometry(frame.into_geometry());
        });
    }
}

struct TrendShaderProgram {
    primary_pts: Vec<[f32; 2]>,
    secondary_pts: Vec<[f32; 2]>,
    primary_marker: Option<Point>,
    secondary_marker: Option<Point>,
    primary_col: Color,
    secondary_col: Color,
    grid_col: Color,
    progress: f32,
    divisions: u32,
    dual_series: bool,
}

impl shader::Program<Message> for TrendShaderProgram {
    type State = TrendState;
    type Primitive = TrendPrimitive;

    fn draw(&self, _: &TrendState, _: mouse::Cursor, _: Rectangle) -> Self::Primitive {
        let pack = |c: Color| graphics::color::pack(c).components();
        TrendPrimitive {
            primary_pts: self.primary_pts.clone(),
            secondary_pts: self.secondary_pts.clone(),
            primary_marker: self.primary_marker.map(|p| [p.x, p.y]),
            secondary_marker: self.secondary_marker.map(|p| [p.x, p.y]),
            primary_col: pack(self.primary_col),
            secondary_col: pack(self.secondary_col),
            grid_col: pack(self.grid_col),
            progress: self.progress,
            divisions: self.divisions,
            dual_series: self.dual_series,
            slot: AtomicU32::new(0),
        }
    }
}

#[derive(Debug)]
struct TrendPrimitive {
    primary_pts: Vec<[f32; 2]>,
    secondary_pts: Vec<[f32; 2]>,
    primary_marker: Option<[f32; 2]>,
    secondary_marker: Option<[f32; 2]>,
    primary_col: [f32; 4],
    secondary_col: [f32; 4],
    grid_col: [f32; 4],
    progress: f32,
    divisions: u32,
    dual_series: bool,
    slot: AtomicU32,
}

#[derive(Clone, Copy)]
struct TrendInstance {
    rect: [f32; 4],
    plot: [f32; 4],
    primary_col: [f32; 4],
    secondary_col: [f32; 4],
    grid_col: [f32; 4],
    markers: [f32; 4], // [p_mx, p_my, s_mx, s_my] in physical coords (< -1e4 if none)
    counts: [f32; 4],  // [base_idx, p_len, s_len, divisions]
    params: [f32; 4],  // [scale, progress, dual_flag, 0.0]
}

impl TrendInstance {
    const WORDS: usize = 32;
    const STRIDE: u64 = (Self::WORDS * 4) as u64;

    fn to_bytes(self) -> [u8; Self::WORDS * 4] {
        let mut out = [0u8; Self::WORDS * 4];
        let groups = [
            self.rect,
            self.plot,
            self.primary_col,
            self.secondary_col,
            self.grid_col,
            self.markers,
            self.counts,
            self.params,
        ];
        let mut idx = 0;
        for group in groups {
            for word in group {
                out[idx * 4..(idx + 1) * 4].copy_from_slice(&word.to_ne_bytes());
                idx += 1;
            }
        }
        out
    }
}

struct TrendPipeline {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    bind_group_layout: wgpu::BindGroupLayout,
    instance_buffer: wgpu::Buffer,
    points_buffer: wgpu::Buffer,
    instances: Vec<TrendInstance>,
    points_bytes: Vec<u8>,
    capacity: usize,
}

const TREND_CHART_WGSL: &str = r#"
@group(0) @binding(0) var<storage, read> points: array<vec2<f32>>;

struct InstanceInput {
    @location(0) rect: vec4<f32>,
    @location(1) plot: vec4<f32>,
    @location(2) primary_col: vec4<f32>,
    @location(3) secondary_col: vec4<f32>,
    @location(4) grid_col: vec4<f32>,
    @location(5) markers: vec4<f32>,
    @location(6) counts: vec4<f32>,
    @location(7) params: vec4<f32>,
}

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) rect: vec4<f32>,
    @location(1) @interpolate(flat) plot: vec4<f32>,
    @location(2) @interpolate(flat) primary_col: vec4<f32>,
    @location(3) @interpolate(flat) secondary_col: vec4<f32>,
    @location(4) @interpolate(flat) grid_col: vec4<f32>,
    @location(5) @interpolate(flat) markers: vec4<f32>,
    @location(6) @interpolate(flat) counts: vec4<f32>,
    @location(7) @interpolate(flat) params: vec4<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32, inst: InstanceInput) -> VertexOutput {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0,  1.0),
    );
    var out: VertexOutput;
    out.position = vec4<f32>(corners[vertex_index], 0.0, 1.0);
    out.rect = inst.rect;
    out.plot = inst.plot;
    out.primary_col = inst.primary_col;
    out.secondary_col = inst.secondary_col;
    out.grid_col = inst.grid_col;
    out.markers = inst.markers;
    out.counts = inst.counts;
    out.params = inst.params;
    return out;
}

fn premul(rgb: vec3<f32>, a: f32) -> vec4<f32> {
    return vec4<f32>(rgb * a, a);
}

fn over(top: vec4<f32>, bottom: vec4<f32>) -> vec4<f32> {
    return top + bottom * (1.0 - top.a);
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
    return length(pa - ba * h);
}

// Returns vec2(min_stroke_center_distance, area_fill_coverage) in physical pixels.
fn eval_series(
    p: vec2<f32>,
    base_idx: u32,
    count: u32,
    baseline: f32,
    scale: f32,
) -> vec2<f32> {
    var min_d: f32 = 1e6;
    var area_cov: f32 = 0.0;
    if (count < 2u) {
        return vec2<f32>(min_d, area_cov);
    }

    // Find the first segment whose right endpoint can affect this pixel.
    let pad = 2.05 * scale + 0.5;
    var lo = 1u;
    var hi = count;
    while (lo < hi) {
        let mid = (lo + hi) / 2u;
        if (points[base_idx + mid].x < p.x - pad) {
            lo = mid + 1u;
        } else {
            hi = mid;
        }
    }
    for (var i = lo; i < count; i = i + 1u) {
        let a = points[base_idx + i - 1u];
        if (a.x > p.x + pad) {
            break;
        }
        let b = points[base_idx + i];
        if (a.y == -1e5 || b.y == -1e5) {
            continue;
        }
        min_d = min(min_d, sd_segment(p, a, b));
        if (p.x >= a.x && p.x < b.x && p.y <= baseline + 0.5) {
            let dx = max(b.x - a.x, 1e-4);
            let t = clamp((p.x - a.x) / dx, 0.0, 1.0);
            let line_y = mix(a.y, b.y, t);
            let top_cov = clamp(0.5 + (p.y - line_y), 0.0, 1.0);
            let bot_cov = clamp(0.5 + (baseline - p.y), 0.0, 1.0);
            area_cov = max(area_cov, top_cov * bot_cov);
        }
    }
    return vec2<f32>(min_d, area_cov);
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let p = input.position.xy;
    let scale = input.params.x;
    let progress = input.params.y;
    let dual = input.params.z > 0.5;

    let plot_top = input.plot.y;
    let plot_h = max(input.plot.w, 1.0);
    let baseline = plot_top + plot_h;
    let divisions = max(i32(input.counts.w + 0.5), 1);

    var col = vec4<f32>(0.0);

    // Crisp 1-physical-pixel horizontal grid lines snapped cleanly to pixel centers.
    let half_line = max(0.5 * scale, 0.5);
    for (var i: i32 = 0; i < divisions; i = i + 1) {
        let frac = f32(i) / f32(divisions);
        let gy = round(baseline - plot_h * frac - 0.5) + 0.5;
        let d_grid = abs(p.y - gy);
        let g_cov = clamp(0.5 + half_line - d_grid, 0.0, 1.0);
        if (g_cov > 0.0) {
            var ga = input.grid_col.a;
            if (i > 0) {
                ga = ga * 0.45;
            }
            col = over(premul(input.grid_col.rgb, ga * g_cov), col);
        }
    }

    let base_idx = u32(input.counts.x + 0.5);
    let p_len = u32(input.counts.y + 0.5);
    let s_len = u32(input.counts.z + 0.5);

    let prim_eval = eval_series(p, base_idx, p_len, baseline, scale);
    let sec_eval = eval_series(p, base_idx + 340u, s_len, baseline, scale);

    let gy_norm = clamp((p.y - plot_top) / plot_h, 0.0, 1.0);
    let grad_factor = (1.0 - gy_norm) * 0.12 * progress;

    // 1. Area gradients (secondary behind primary)
    if (sec_eval.y > 0.0) {
        let sa = input.secondary_col.a * grad_factor * sec_eval.y;
        col = over(premul(input.secondary_col.rgb, sa), col);
    }
    if (prim_eval.y > 0.0) {
        let pa = input.primary_col.a * grad_factor * prim_eval.y;
        col = over(premul(input.primary_col.rgb, pa), col);
    }

    // Compute primary trace + marker combined SDF so we can analytically mask
    // secondary traces/markers with a clean transparent gap instead of painting fake background strokes!
    let stroke_r = 1.0 * scale;
    let marker_r = 2.5 * scale;
    let gap_r = 2.05 * scale;
    let marker_gap_r = 3.55 * scale;

    var d_prim_stroke = prim_eval.x - stroke_r;
    var d_prim_gap = prim_eval.x - gap_r;
    if (input.markers.x > -1e4) {
        let dm = length(p - input.markers.xy);
        d_prim_stroke = min(d_prim_stroke, dm - marker_r);
        d_prim_gap = min(d_prim_gap, dm - marker_gap_r);
    }

    let prim_cutout = select(1.0, clamp(0.5 + d_prim_gap, 0.0, 1.0), dual);

    // 2. Secondary trace and frontier marker (cleanly masked near primary trace)
    if (s_len >= 2u) {
        let sec_cov = clamp(0.5 - (sec_eval.x - stroke_r), 0.0, 1.0) * prim_cutout;
        if (sec_cov > 0.0) {
            col = over(premul(input.secondary_col.rgb, input.secondary_col.a * sec_cov), col);
        }
    }
    if (input.markers.z > -1e4) {
        let d_sm = length(p - input.markers.zw) - marker_r;
        let sm_cov = clamp(0.5 - d_sm, 0.0, 1.0) * prim_cutout;
        if (sm_cov > 0.0) {
            col = over(premul(input.secondary_col.rgb, input.secondary_col.a * sm_cov), col);
        }
    }

    // 3. Primary trace and frontier marker
    if (p_len >= 2u) {
        let p_cov = clamp(0.5 - (prim_eval.x - stroke_r), 0.0, 1.0);
        if (p_cov > 0.0) {
            col = over(premul(input.primary_col.rgb, input.primary_col.a * p_cov), col);
        }
    }
    if (input.markers.x > -1e4) {
        let d_pm = length(p - input.markers.xy) - marker_r;
        let pm_cov = clamp(0.5 - d_pm, 0.0, 1.0);
        if (pm_cov > 0.0) {
            col = over(premul(input.primary_col.rgb, input.primary_col.a * pm_cov), col);
        }
    }

    return col;
}
"#;

impl shader::Pipeline for TrendPipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("oshell.monitor.trend.shader"),
            source: wgpu::ShaderSource::Wgsl(TREND_CHART_WGSL.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("oshell.monitor.trend.bind_group_layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("oshell.monitor.trend.layout"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("oshell.monitor.trend.pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: TrendInstance::STRIDE,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x4,
                        1 => Float32x4,
                        2 => Float32x4,
                        3 => Float32x4,
                        4 => Float32x4,
                        5 => Float32x4,
                        6 => Float32x4,
                        7 => Float32x4,
                    ],
                }],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Cw,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        const INITIAL_CAPACITY: usize = 8;
        let instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("oshell.monitor.trend.instances"),
            size: INITIAL_CAPACITY as u64 * TrendInstance::STRIDE,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let points_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("oshell.monitor.trend.points"),
            size: (INITIAL_CAPACITY * POINT_SLOTS_PER_CHART * 8) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("oshell.monitor.trend.bind_group"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: points_buffer.as_entire_binding(),
            }],
        });

        Self {
            pipeline,
            bind_group,
            bind_group_layout,
            instance_buffer,
            points_buffer,
            instances: Vec::with_capacity(INITIAL_CAPACITY),
            points_bytes: Vec::with_capacity(INITIAL_CAPACITY * POINT_SLOTS_PER_CHART * 8),
            capacity: INITIAL_CAPACITY,
        }
    }

    fn trim(&mut self) {
        self.instances.clear();
        self.points_bytes.clear();
    }
}

impl shader::Primitive for TrendPrimitive {
    type Pipeline = TrendPipeline;

    fn prepare(
        &self,
        pipeline: &mut Self::Pipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        viewport: &shader::Viewport,
    ) {
        let scale = viewport.scale_factor();
        let rx = (bounds.x * scale).round();
        let ry = (bounds.y * scale).round();
        let rw = ((bounds.x + bounds.width) * scale).round() - rx;
        let rh = ((bounds.y + bounds.height) * scale).round() - ry;

        let pad = (4.0 * scale).round();
        let plot_x = rx + pad;
        let plot_y = ry + pad;
        let plot_w = (rw - 2.0 * pad).max(1.0);
        let plot_h = (rh - 2.0 * pad).max(1.0);

        let local_w = (bounds.width - 8.0).max(1.0);
        let local_h = (bounds.height - 8.0).max(1.0);
        let map_pt = |pt: [f32; 2]| -> [f32; 2] {
            if pt[0] < -1e4 {
                return [GAP_SENTINEL, GAP_SENTINEL];
            }
            let nx = (pt[0] - 4.0) / local_w;
            let x = plot_x + nx * plot_w;
            if pt[1] == GAP_SENTINEL {
                return [x, GAP_SENTINEL];
            }
            let ny = (pt[1] - 4.0) / local_h;
            [x, plot_y + ny * plot_h]
        };

        let slot = pipeline.instances.len();
        let base_idx = slot * POINT_SLOTS_PER_CHART;
        let byte_start = pipeline.points_bytes.len();
        pipeline
            .points_bytes
            .resize(byte_start + POINT_SLOTS_PER_CHART * 8, 0);
        let chunk = &mut pipeline.points_bytes[byte_start..byte_start + POINT_SLOTS_PER_CHART * 8];

        let p_len = self.primary_pts.len().min(MAX_SERIES_POINTS);
        for (i, &pt) in self.primary_pts.iter().take(p_len).enumerate() {
            let [px, py] = map_pt(pt);
            chunk[i * 8..i * 8 + 4].copy_from_slice(&px.to_ne_bytes());
            chunk[i * 8 + 4..i * 8 + 8].copy_from_slice(&py.to_ne_bytes());
        }
        let s_len = self.secondary_pts.len().min(MAX_SERIES_POINTS);
        for (i, &pt) in self.secondary_pts.iter().take(s_len).enumerate() {
            let [px, py] = map_pt(pt);
            let off = (MAX_SERIES_POINTS + i) * 8;
            chunk[off..off + 4].copy_from_slice(&px.to_ne_bytes());
            chunk[off + 4..off + 8].copy_from_slice(&py.to_ne_bytes());
        }

        let pm = self
            .primary_marker
            .map(map_pt)
            .unwrap_or([GAP_SENTINEL, GAP_SENTINEL]);
        let sm = self
            .secondary_marker
            .map(map_pt)
            .unwrap_or([GAP_SENTINEL, GAP_SENTINEL]);

        let instance = TrendInstance {
            rect: [rx, ry, rw.max(1.0), rh.max(1.0)],
            plot: [plot_x, plot_y, plot_w, plot_h],
            primary_col: self.primary_col,
            secondary_col: self.secondary_col,
            grid_col: self.grid_col,
            markers: [pm[0], pm[1], sm[0], sm[1]],
            counts: [
                base_idx as f32,
                p_len as f32,
                s_len as f32,
                self.divisions as f32,
            ],
            params: [
                scale,
                self.progress,
                if self.dual_series { 1.0 } else { 0.0 },
                0.0,
            ],
        };
        pipeline.instances.push(instance);
        self.slot.store(slot as u32, Ordering::Relaxed);

        if pipeline.instances.len() > pipeline.capacity {
            let new_capacity = (pipeline.capacity * 2).max(pipeline.instances.len());
            pipeline.instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("oshell.monitor.trend.instances"),
                size: new_capacity as u64 * TrendInstance::STRIDE,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            pipeline.points_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("oshell.monitor.trend.points"),
                size: (new_capacity * POINT_SLOTS_PER_CHART * 8) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            pipeline.bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("oshell.monitor.trend.bind_group"),
                layout: &pipeline.bind_group_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: pipeline.points_buffer.as_entire_binding(),
                }],
            });
            pipeline.capacity = new_capacity;

            let mut all_inst =
                Vec::with_capacity(pipeline.instances.len() * TrendInstance::STRIDE as usize);
            for item in &pipeline.instances {
                all_inst.extend_from_slice(&item.to_bytes());
            }
            queue.write_buffer(&pipeline.instance_buffer, 0, &all_inst);
            queue.write_buffer(&pipeline.points_buffer, 0, &pipeline.points_bytes);
        } else {
            queue.write_buffer(
                &pipeline.instance_buffer,
                slot as u64 * TrendInstance::STRIDE,
                &instance.to_bytes(),
            );
            queue.write_buffer(
                &pipeline.points_buffer,
                byte_start as u64,
                &pipeline.points_bytes[byte_start..byte_start + POINT_SLOTS_PER_CHART * 8],
            );
        }
    }

    fn draw(&self, pipeline: &Self::Pipeline, render_pass: &mut wgpu::RenderPass<'_>) -> bool {
        let slot = self.slot.load(Ordering::Relaxed);
        if (slot as usize) >= pipeline.instances.len() {
            return true;
        }
        render_pass.set_pipeline(&pipeline.pipeline);
        render_pass.set_bind_group(0, &pipeline.bind_group, &[]);
        render_pass.set_vertex_buffer(0, pipeline.instance_buffer.slice(..));
        render_pass.draw(0..6, slot..slot + 1);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_keeps_fractional_plateaus_and_sorted_gaps() {
        let plot = Rectangle::new(Point::new(4.0, 4.0), Size::new(100.0, 25.0));
        let values = [
            (0.0, Some(25.0)),
            (0.25, Some(25.0)),
            (0.5, None),
            (0.75, Some(0.0)),
            (1.0, Some(100.0)),
        ];
        let (points, marker) = flatten_series_points(&values, plot, 100.0, 91.5);
        assert_eq!(points.len(), 5);
        assert_eq!(points[0][1], 22.75);
        assert_eq!(points[2][1], GAP_SENTINEL);
        assert!(points.windows(2).all(|pair| pair[0][0] <= pair[1][0]));
        assert_eq!(marker, Some(Point::new(91.5, 16.5)));
    }

    #[test]
    fn monitor_chart_shaders_compile_with_naga() {
        for source in [STACKED_BAR_WGSL, TREND_CHART_WGSL] {
            let module =
                wgpu::naga::front::wgsl::parse_str(source).expect("valid monitor WGSL syntax");
            let mut validator = wgpu::naga::valid::Validator::new(
                wgpu::naga::valid::ValidationFlags::all(),
                wgpu::naga::valid::Capabilities::default(),
            );
            validator
                .validate(&module)
                .expect("valid monitor WGSL semantics");
        }
    }
}
