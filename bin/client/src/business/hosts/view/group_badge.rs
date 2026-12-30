use std::{
    f32::consts::FRAC_PI_2,
    marker::PhantomData,
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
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

const BADGE_RADIUS: f32 = 5.5;
const HOVER_DURATION: Duration = Duration::from_millis(140);

pub(super) fn dot<'a, Message: 'a>(color: Color, active: bool) -> Element<'a, Message> {
    Element::new(GroupBadge {
        color,
        mode: Mode::Dot,
        active,
        _message: PhantomData,
    })
}

pub(super) fn chevron<'a, Message: 'a>(
    color: Color,
    expand_progress: f32,
    active: bool,
) -> Element<'a, Message> {
    Element::new(GroupBadge {
        color,
        mode: Mode::Chevron(expand_progress.clamp(0.0, 1.0)),
        active,
        _message: PhantomData,
    })
}

#[derive(Clone, Copy)]
enum Mode {
    Dot,
    Chevron(f32),
}

struct GroupBadge<Message> {
    color: Color,
    mode: Mode,
    active: bool,
    _message: PhantomData<Message>,
}

#[derive(Default)]
struct BadgeState {
    hovered: bool,
    hover_progress: f32,
    last_tick: Option<Instant>,
}

impl BadgeState {
    fn advance(&mut self, now: Instant) -> bool {
        let target = if self.hovered { 1.0 } else { 0.0 };
        let Some(last) = self.last_tick.replace(now) else {
            return (self.hover_progress - target).abs() > 0.001;
        };
        let dt = now.saturating_duration_since(last).as_secs_f32();
        let step = dt / HOVER_DURATION.as_secs_f32();
        if self.hover_progress < target {
            self.hover_progress = (self.hover_progress + step).min(target);
        } else if self.hover_progress > target {
            self.hover_progress = (self.hover_progress - step).max(target);
        }
        let running = (self.hover_progress - target).abs() > 0.001;
        if !running {
            self.hover_progress = target;
            self.last_tick = None;
        }
        running
    }
}

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

fn blend(base: Color, tint: Color, amount: f32) -> Color {
    Color::from_rgb(
        base.r + (tint.r - base.r) * amount,
        base.g + (tint.g - base.g) * amount,
        base.b + (tint.b - base.b) * amount,
    )
}

impl<Message> Widget<Message, Theme, Renderer> for GroupBadge<Message> {
    fn tag(&self) -> tree::Tag {
        struct Tag;
        tree::Tag::of::<Tag>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(BadgeState::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::atomic(limits, Length::Fill, Length::Fill)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        if !matches!(self.mode, Mode::Chevron(_)) {
            return;
        }
        let state = tree.state.downcast_mut::<BadgeState>();
        let hovered = cursor.is_over(layout.bounds());
        if hovered != state.hovered {
            state.hovered = hovered;
            state.last_tick = Some(Instant::now());
            shell.request_redraw();
        }
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let target = if state.hovered { 1.0 } else { 0.0 };
            if (state.hover_progress - target).abs() > 0.001 && state.advance(*now) {
                shell.request_redraw();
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
        if bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        let light = !theme.extended_palette().is_dark;
        let state = tree.state.downcast_ref::<BadgeState>();
        let hover = ease_out_cubic(state.hover_progress);

        let (bg, fg, mode_id, angle_rad, chevron_scale) = match self.mode {
            Mode::Dot => {
                let halo_alpha = if self.active {
                    if light { 0.22 } else { 0.24 }
                } else if light {
                    0.13
                } else {
                    0.14
                };
                let dot_color = if light {
                    blend(self.color, Color::BLACK, 0.10)
                } else {
                    self.color
                };
                (
                    self.color.scale_alpha(halo_alpha),
                    dot_color,
                    0.0,
                    0.0,
                    1.0,
                )
            }
            Mode::Chevron(progress) => {
                let base_alpha = if self.active {
                    if light { 0.18 } else { 0.20 }
                } else if light {
                    0.14
                } else {
                    0.16
                };
                let hover_alpha = if self.active {
                    if light { 0.30 } else { 0.32 }
                } else if light {
                    0.26
                } else {
                    0.28
                };
                let alpha = base_alpha + (hover_alpha - base_alpha) * hover;
                let glyph = if light {
                    blend(self.color, Color::BLACK, 0.30)
                } else {
                    self.color
                };
                (
                    self.color.scale_alpha(alpha),
                    glyph,
                    1.0,
                    progress * FRAC_PI_2,
                    1.0 + 0.06 * hover,
                )
            }
        };

        match renderer {
            Renderer::Primary(_) => {
                let widget = shader(GroupBadgeProgram {
                    bg,
                    fg,
                    mode_id,
                    angle_rad,
                    chevron_scale,
                    radius: BADGE_RADIUS,
                })
                .width(Length::Fill)
                .height(Length::Fill);
                <shader::Shader<Message, GroupBadgeProgram> as Widget<
                    Message,
                    Theme,
                    Renderer,
                >>::draw(&widget, tree, renderer, theme, style, layout, cursor, viewport);
            }
            Renderer::Secondary(_) => {
                let mut frame = canvas::Frame::new(renderer, bounds.size());
                let center = Point::new(bounds.width * 0.5, bounds.height * 0.5);
                if mode_id < 0.5 {
                    frame.fill(&canvas::Path::circle(center, 6.2), bg);
                    frame.fill(&canvas::Path::circle(center, 3.4), fg);
                } else {
                    frame.fill(
                        &canvas::Path::rounded_rectangle(Point::ORIGIN, bounds.size(), BADGE_RADIUS.into()),
                        bg,
                    );
                    let cos_a = angle_rad.cos();
                    let sin_a = angle_rad.sin();
                    let rotate = |x: f32, y: f32| {
                        let sx = x * chevron_scale;
                        let sy = y * chevron_scale;
                        Point::new(
                            center.x + sx * cos_a - sy * sin_a,
                            center.y + sx * sin_a + sy * cos_a,
                        )
                    };
                    let path = canvas::Path::new(|p| {
                        p.move_to(rotate(-1.3, -2.9));
                        p.line_to(rotate(1.6, 0.0));
                        p.line_to(rotate(-1.3, 2.9));
                    });
                    frame.stroke(
                        &path,
                        canvas::Stroke::default()
                            .with_color(fg)
                            .with_width(1.6)
                            .with_line_cap(canvas::LineCap::Round)
                            .with_line_join(canvas::LineJoin::Round),
                    );
                }
                renderer.with_translation(Vector::new(bounds.x, bounds.y), |renderer| {
                    renderer.draw_geometry(frame.into_geometry());
                });
            }
        }
    }
}

struct GroupBadgeProgram {
    bg: Color,
    fg: Color,
    mode_id: f32,
    angle_rad: f32,
    chevron_scale: f32,
    radius: f32,
}

impl<Message> shader::Program<Message> for GroupBadgeProgram {
    type State = BadgeState;
    type Primitive = GroupBadgePrimitive;

    fn draw(
        &self,
        _state: &BadgeState,
        _cursor: mouse::Cursor,
        _bounds: Rectangle,
    ) -> Self::Primitive {
        GroupBadgePrimitive {
            bg: graphics::color::pack(self.bg).components(),
            fg: graphics::color::pack(self.fg).components(),
            mode_id: self.mode_id,
            angle_rad: self.angle_rad,
            chevron_scale: self.chevron_scale,
            radius: self.radius,
            slot: AtomicU32::new(0),
        }
    }
}

#[derive(Debug)]
struct GroupBadgePrimitive {
    bg: [f32; 4],
    fg: [f32; 4],
    mode_id: f32,
    angle_rad: f32,
    chevron_scale: f32,
    radius: f32,
    slot: AtomicU32,
}

#[derive(Clone, Copy)]
struct GroupBadgeInstance {
    rect: [f32; 4],
    bg: [f32; 4],
    fg: [f32; 4],
    params: [f32; 4],  // [scale, mode_id, angle_rad, radius_phys]
    params2: [f32; 4], // [chevron_scale, 0.0, 0.0, 0.0]
}

impl GroupBadgeInstance {
    const STRIDE: u64 = 80;

    fn to_bytes(self) -> [u8; 80] {
        let mut out = [0u8; 80];
        let words = [
            self.rect[0],
            self.rect[1],
            self.rect[2],
            self.rect[3],
            self.bg[0],
            self.bg[1],
            self.bg[2],
            self.bg[3],
            self.fg[0],
            self.fg[1],
            self.fg[2],
            self.fg[3],
            self.params[0],
            self.params[1],
            self.params[2],
            self.params[3],
            self.params2[0],
            self.params2[1],
            self.params2[2],
            self.params2[3],
        ];
        for (i, word) in words.into_iter().enumerate() {
            out[i * 4..(i + 1) * 4].copy_from_slice(&word.to_ne_bytes());
        }
        out
    }
}

struct GroupBadgePipeline {
    pipeline: wgpu::RenderPipeline,
    instances: Vec<GroupBadgeInstance>,
    buffer: wgpu::Buffer,
    capacity: usize,
}

const GROUP_BADGE_WGSL: &str = r#"
struct InstanceInput {
    @location(0) rect: vec4<f32>,
    @location(1) bg: vec4<f32>,
    @location(2) fg: vec4<f32>,
    @location(3) params: vec4<f32>,
    @location(4) params2: vec4<f32>,
}

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) rect: vec4<f32>,
    @location(1) @interpolate(flat) bg: vec4<f32>,
    @location(2) @interpolate(flat) fg: vec4<f32>,
    @location(3) @interpolate(flat) params: vec4<f32>,
    @location(4) @interpolate(flat) params2: vec4<f32>,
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
    out.bg = inst.bg;
    out.fg = inst.fg;
    out.params = inst.params;
    out.params2 = inst.params2;
    return out;
}

fn premultiply(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(c.rgb * c.a, c.a);
}

fn superellipse_sdf(p: vec2<f32>, half_size: vec2<f32>, requested_r: f32) -> f32 {
    let r = clamp(requested_r, 0.0, min(half_size.x, half_size.y));
    let q = abs(p) - (half_size - vec2<f32>(r, r));
    if (r <= 0.0 || q.x <= 0.0 || q.y <= 0.0) {
        return max(q.x, q.y) - r;
    }
    let u = q.x / r;
    let v = q.y / r;
    let u2 = u * u;
    let v2 = v * v;
    let s4 = u2 * u2 + v2 * v2;
    if (s4 < 1e-12) {
        return -r;
    }
    let s4_14 = sqrt(sqrt(s4));
    let s4_34 = s4_14 * s4_14 * s4_14;
    let grad = sqrt(u2 * u2 * u2 + v2 * v2 * v2);
    return r * (s4_14 - 1.0) * s4_34 / grad;
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h);
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let half_size = input.rect.zw * 0.5;
    let p = input.position.xy - (input.rect.xy + half_size);
    let scale = input.params.x;
    let mode_id = input.params.y;

    var dist_bg: f32;
    var dist_fg: f32;

    if (mode_id < 0.5) {
        dist_bg = length(p) - 6.2 * scale;
        dist_fg = length(p) - 3.4 * scale;
    } else {
        dist_bg = superellipse_sdf(p, half_size, input.params.w);
        let angle = input.params.z;
        let cos_a = cos(angle);
        let sin_a = sin(angle);
        let lp = vec2<f32>(
            p.x * cos_a + p.y * sin_a,
            -p.x * sin_a + p.y * cos_a,
        );
        let s = scale * input.params2.x;
        let top_tip = vec2<f32>(-1.3, -2.9) * s;
        let apex = vec2<f32>(1.6, 0.0) * s;
        let bot_tip = vec2<f32>(-1.3, 2.9) * s;
        let stroke_r = 0.80 * scale;
        dist_fg = min(sd_segment(lp, top_tip, apex), sd_segment(lp, apex, bot_tip)) - stroke_r;
    }

    let bg_cov = clamp(0.5 - dist_bg, 0.0, 1.0);
    let fg_cov = clamp(0.5 - dist_fg, 0.0, 1.0);
    let bg_pm = premultiply(vec4<f32>(input.bg.rgb, input.bg.a * bg_cov));
    let fg_pm = premultiply(vec4<f32>(input.fg.rgb, input.fg.a * fg_cov));
    return fg_pm + bg_pm * (1.0 - fg_pm.a);
}
"#;

impl shader::Pipeline for GroupBadgePipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("oshell.group_badge.shader"),
            source: wgpu::ShaderSource::Wgsl(GROUP_BADGE_WGSL.into()),
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("oshell.group_badge.layout"),
            bind_group_layouts: &[],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("oshell.group_badge.pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: GroupBadgeInstance::STRIDE,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x4,
                        1 => Float32x4,
                        2 => Float32x4,
                        3 => Float32x4,
                        4 => Float32x4,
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

        const INITIAL_CAPACITY: usize = 32;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("oshell.group_badge.instances"),
            size: INITIAL_CAPACITY as u64 * GroupBadgeInstance::STRIDE,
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

impl shader::Primitive for GroupBadgePrimitive {
    type Pipeline = GroupBadgePipeline;

    fn prepare(
        &self,
        pipeline: &mut Self::Pipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        viewport: &shader::Viewport,
    ) {
        let scale = viewport.scale_factor();
        let instance = GroupBadgeInstance {
            rect: [
                bounds.x * scale,
                bounds.y * scale,
                bounds.width * scale,
                bounds.height * scale,
            ],
            bg: self.bg,
            fg: self.fg,
            params: [scale, self.mode_id, self.angle_rad, self.radius * scale],
            params2: [self.chevron_scale, 0.0, 0.0, 0.0],
        };

        let slot = pipeline.instances.len();
        pipeline.instances.push(instance);
        self.slot.store(slot as u32, Ordering::Relaxed);

        if pipeline.instances.len() > pipeline.capacity {
            let new_capacity = (pipeline.capacity * 2).max(pipeline.instances.len());
            pipeline.buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("oshell.group_badge.instances"),
                size: new_capacity as u64 * GroupBadgeInstance::STRIDE,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            pipeline.capacity = new_capacity;
            let mut all = Vec::with_capacity(
                pipeline.instances.len() * GroupBadgeInstance::STRIDE as usize,
            );
            for item in &pipeline.instances {
                all.extend_from_slice(&item.to_bytes());
            }
            queue.write_buffer(&pipeline.buffer, 0, &all);
        } else {
            queue.write_buffer(
                &pipeline.buffer,
                slot as u64 * GroupBadgeInstance::STRIDE,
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
