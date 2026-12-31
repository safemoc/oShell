use std::{
    marker::PhantomData,
    sync::atomic::{AtomicU32, Ordering},
};

use iced::{
    Border, Color, Element, Fill, Length, Point, Rectangle, Renderer, Size, Theme,
    advanced::{
        Layout, Widget,
        graphics::{self, geometry::Renderer as _},
        layout,
        renderer::{self, Renderer as _},
        widget::{Tree, tree},
    },
    mouse, wgpu,
    widget::{Row, button, canvas, container, shader, stack},
};

use super::{HOSTS_PANEL, UiColor, is_light};

pub(crate) const PAGE_INSET: u32 = 4;
pub(crate) const PAGE_TOP_INSET: u32 = 4;
pub(crate) const PAGE_GAP: u32 = 8;
const PANEL_RADIUS: f32 = 12.0;

// Host-library navigation is the shared baseline for full-page side cards.
pub(crate) const NAV_WIDTH: f32 = 256.0;
pub(crate) const NAV_MIN_WIDTH: f32 = 160.0;
pub(crate) const NAV_MAIN_MIN: f32 = 192.0;
pub(crate) const NAV_COMPACT_WIDTH: f32 = 150.0;
pub(crate) const NAV_INSET: u16 = 8;
pub(crate) const NAV_SECTION_GAP: u32 = 16;
pub(crate) const NAV_FOOTER_GAP: u32 = 8;
pub(crate) const NAV_ITEM_GAP: u32 = 2;
pub(crate) const NAV_SECTION_HEIGHT: u32 = 40;
pub(crate) const NAV_ITEM_HEIGHT: u32 = 32;
pub(crate) const NAV_ROW_PAD_X: u16 = 8;
pub(crate) const NAV_ROW_PAD_X_COMPACT: u16 = 6;
pub(crate) const NAV_ICON_SIZE: u32 = 16;
pub(crate) const NAV_ROW_SPACING: u32 = 8;
pub(crate) const NAV_ROW_SPACING_COMPACT: u32 = 6;
pub(crate) const NAV_ACTION_SIZE: u32 = 24;

pub(crate) fn navigation_compact(width: f32) -> bool {
    width < NAV_COMPACT_WIDTH
}

pub(crate) fn navigation_row_padding(compact: bool) -> u16 {
    if compact {
        NAV_ROW_PAD_X_COMPACT
    } else {
        NAV_ROW_PAD_X
    }
}

pub(crate) fn navigation_row_spacing(compact: bool) -> u32 {
    if compact {
        NAV_ROW_SPACING_COMPACT
    } else {
        NAV_ROW_SPACING
    }
}

pub(crate) fn navigation_pane<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    width: f32,
) -> Element<'a, Message> {
    container(continuous(
        container(content)
            .padding([
                NAV_INSET,
                if navigation_compact(width) {
                    4
                } else {
                    NAV_INSET
                },
            ])
            .width(Fill)
            .height(Fill)
            .into(),
        HOSTS_PANEL,
    ))
    .width(width)
    .height(Fill)
    .into()
}

pub(crate) fn navigation_header<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    compact: bool,
) -> Element<'a, Message> {
    container(content)
        .padding([0, navigation_row_padding(compact)])
        .width(Fill)
        .height(NAV_SECTION_HEIGHT)
        .align_y(iced::Center)
        .into()
}

pub(crate) fn navigation_item<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
    compact: bool,
    active: bool,
    event: Option<Message>,
) -> Element<'a, Message> {
    button(
        container(content)
            .width(Fill)
            .height(Fill)
            .align_y(iced::Center),
    )
    .width(Fill)
    .height(NAV_ITEM_HEIGHT)
    .padding([0, navigation_row_padding(compact)])
    .style(if active {
        super::selected
    } else {
        super::quiet
    })
    .on_press_maybe(event)
    .into()
}

pub(crate) fn navigation_badge<'a, Message: 'a>(
    count: usize,
    active: bool,
) -> Element<'a, Message> {
    use super::{
        ACCENT, ACCENT_SURFACE, BORDER, FIELD, MUTED, PANEL, Type, caption, mix, type_size,
    };
    container(
        caption(count.to_string())
            .size(type_size(Type::Small))
            .style(if active {
                ACCENT.text_style()
            } else {
                MUTED.text_style()
            }),
    )
    .padding([1, 6])
    .style(move |theme| {
        let light = !theme.extended_palette().is_dark;
        let fill = if active {
            mix(
                ACCENT_SURFACE.resolve(theme),
                ACCENT.resolve(theme),
                if light { 0.14 } else { 0.16 },
            )
        } else if light {
            mix(PANEL.resolve(theme), BORDER.resolve(theme), 0.35)
        } else {
            mix(PANEL.resolve(theme), FIELD.resolve(theme), 0.35)
        };
        container::Style::default().background(fill).border(Border {
            radius: 6.0.into(),
            ..Border::default()
        })
    })
    .into()
}

pub(crate) fn page_padding() -> iced::Padding {
    iced::padding::all(PAGE_INSET)
}

/// Keep the main card at least as wide as the sidebar while space permits.
pub(crate) fn sidebar_width(
    inner_width: f32,
    preferred: f32,
    minimum: f32,
    main_minimum: f32,
) -> f32 {
    let available = (inner_width - PAGE_GAP as f32).max(0.0);
    (available / 2.0)
        .min(available - main_minimum)
        .clamp(minimum, preferred)
}

/// Size the navigation and list cards while reserving space for details.
pub(crate) fn library_widths(width: f32) -> (f32, f32) {
    let left_and_middle = width - page_padding().x() - 2.0 * PAGE_GAP as f32 - 192.0;
    let sidebar = sidebar_width(
        left_and_middle + PAGE_GAP as f32,
        NAV_WIDTH,
        NAV_MIN_WIDTH,
        NAV_MIN_WIDTH,
    );
    let listing = (left_and_middle - sidebar).clamp(160.0, 320.0);
    (sidebar, listing)
}

pub(crate) fn workspace<'a, Message: 'a>(panes: Row<'a, Message>) -> Element<'a, Message> {
    panes
        .spacing(PAGE_GAP)
        .padding(page_padding())
        .width(Fill)
        .height(Fill)
        .into()
}

pub(crate) fn pane<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    card(content, HOSTS_PANEL, PANEL_RADIUS)
}

pub(crate) fn continuous<'a, Message: 'a>(
    content: Element<'a, Message>,
    color: UiColor,
) -> Element<'a, Message> {
    stack![
        Element::new(PanelBackdrop::new(color, PANEL_RADIUS, true)),
        content
    ]
    .width(Fill)
    .height(Fill)
    .into()
}

// Size the backing surface from the actual content, including shrink-wrapped cards.
pub(crate) fn card<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    color: UiColor,
    radius: f32,
) -> Element<'a, Message> {
    stack![content.into()]
        .push_under(Element::new(PanelBackdrop::new(color, radius, false)))
        .into()
}

struct PanelBackdrop<Message> {
    color: UiColor,
    radius: f32,
    continuous: bool,
    _message: PhantomData<Message>,
}

impl<Message> PanelBackdrop<Message> {
    fn new(color: UiColor, radius: f32, continuous: bool) -> Self {
        Self {
            color,
            radius,
            continuous,
            _message: PhantomData,
        }
    }
}

impl<Message> Widget<Message, Theme, Renderer> for PanelBackdrop<Message> {
    fn tag(&self) -> tree::Tag {
        struct Tag;
        tree::Tag::of::<Tag>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::atomic(limits, Fill, Fill)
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
        let fill = content_fill(self.color, theme, self.continuous);
        let rim_alpha = if self.continuous {
            theme.palette().background.a
        } else if self.radius >= PANEL_RADIUS {
            1.0
        } else {
            0.0
        };
        let rim = if bounds.width > 2.0 && bounds.height > 2.0 {
            panel_rim_color(theme, rim_alpha)
        } else {
            Color::TRANSPARENT
        };
        let rim_width = if rim.a > 0.0 { 1.0 } else { 0.0 };

        match renderer {
            Renderer::Primary(_) => {
                // Render the quartic superellipse via an analytical SDF shader so wgpu
                // blends directly onto the main target without MSAA offscreen fringe.
                let widget = shader(SuperellipseProgram {
                    fill,
                    rim,
                    radius: self.radius,
                    rim_width,
                })
                .width(Fill)
                .height(Fill);
                <shader::Shader<Message, SuperellipseProgram> as Widget<
                    Message,
                    Theme,
                    Renderer,
                >>::draw(
                    &widget, tree, renderer, theme, style, layout, cursor, viewport,
                );
            }
            Renderer::Secondary(_) => {
                let mut frame = canvas::Frame::new(renderer, bounds.size());
                frame.fill(&panel_path(bounds.size(), self.radius), fill);
                if rim_width > 0.0 {
                    stroke_panel_rim(&mut frame, bounds.size(), self.radius, rim);
                }
                renderer.with_translation(iced::Vector::new(bounds.x, bounds.y), |renderer| {
                    renderer.draw_geometry(frame.into_geometry());
                });
            }
        }
    }
}

struct SuperellipseProgram {
    fill: Color,
    rim: Color,
    radius: f32,
    rim_width: f32,
}

impl<Message> shader::Program<Message> for SuperellipseProgram {
    type State = ();
    type Primitive = SuperellipsePrimitive;

    fn draw(&self, _state: &(), _cursor: mouse::Cursor, _bounds: Rectangle) -> Self::Primitive {
        SuperellipsePrimitive {
            fill: graphics::color::pack(self.fill).components(),
            rim: graphics::color::pack(self.rim).components(),
            radius: self.radius,
            rim_width: self.rim_width,
            slot: AtomicU32::new(0),
        }
    }
}

#[derive(Debug)]
struct SuperellipsePrimitive {
    fill: [f32; 4],
    rim: [f32; 4],
    radius: f32,
    rim_width: f32,
    slot: AtomicU32,
}

#[derive(Clone, Copy)]
struct SuperellipseInstance {
    rect: [f32; 4],
    fill: [f32; 4],
    rim: [f32; 4],
    params: [f32; 4], // [radius_phys, rim_width_phys, 0.0, 0.0]
}

impl SuperellipseInstance {
    const STRIDE: u64 = 64;

    fn to_bytes(self) -> [u8; 64] {
        let mut out = [0u8; 64];
        let words = [
            self.rect[0],
            self.rect[1],
            self.rect[2],
            self.rect[3],
            self.fill[0],
            self.fill[1],
            self.fill[2],
            self.fill[3],
            self.rim[0],
            self.rim[1],
            self.rim[2],
            self.rim[3],
            self.params[0],
            self.params[1],
            self.params[2],
            self.params[3],
        ];
        for (i, word) in words.into_iter().enumerate() {
            out[i * 4..(i + 1) * 4].copy_from_slice(&word.to_ne_bytes());
        }
        out
    }
}

struct SuperellipsePipeline {
    pipeline: wgpu::RenderPipeline,
    instances: Vec<SuperellipseInstance>,
    buffer: wgpu::Buffer,
    capacity: usize,
}

const SUPERELLIPSE_WGSL: &str = r#"
struct InstanceInput {
    @location(0) rect: vec4<f32>,
    @location(1) fill: vec4<f32>,
    @location(2) rim: vec4<f32>,
    @location(3) params: vec4<f32>,
}

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) rect: vec4<f32>,
    @location(1) @interpolate(flat) fill: vec4<f32>,
    @location(2) @interpolate(flat) rim: vec4<f32>,
    @location(3) @interpolate(flat) params: vec4<f32>,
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
    out.fill = inst.fill;
    out.rim = inst.rim;
    out.params = inst.params;
    return out;
}

fn premultiply(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(c.rgb * c.a, c.a);
}

// Analytical Euclidean SDF for a rounded rectangle with n=4 superellipse corners,
// matching the continuous-curvature Bézier contour in `panel_path`.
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

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let half_size = input.rect.zw * 0.5;
    let p = input.position.xy - (input.rect.xy + half_size);
    let dist = superellipse_sdf(p, half_size, input.params.x);

    let fill_premul = premultiply(input.fill);
    var color = fill_premul;

    let rim_width = input.params.y;
    if (rim_width > 0.0) {
        let rim_premul = premultiply(input.rim);
        let rim_over_fill = rim_premul + fill_premul * (1.0 - rim_premul.a);
        let rim_factor = clamp(0.5 + dist + rim_width, 0.0, 1.0);
        color = mix(fill_premul, rim_over_fill, rim_factor);
    }

    let outer_alpha = clamp(0.5 - dist, 0.0, 1.0);
    return color * outer_alpha;
}
"#;

impl shader::Pipeline for SuperellipsePipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("oshell.superellipse_panel.shader"),
            source: wgpu::ShaderSource::Wgsl(SUPERELLIPSE_WGSL.into()),
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("oshell.superellipse_panel.layout"),
            bind_group_layouts: &[],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("oshell.superellipse_panel.pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: SuperellipseInstance::STRIDE,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x4,
                        1 => Float32x4,
                        2 => Float32x4,
                        3 => Float32x4,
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
            label: Some("oshell.superellipse_panel.instances"),
            size: INITIAL_CAPACITY as u64 * SuperellipseInstance::STRIDE,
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

impl shader::Primitive for SuperellipsePrimitive {
    type Pipeline = SuperellipsePipeline;

    fn prepare(
        &self,
        pipeline: &mut Self::Pipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        viewport: &shader::Viewport,
    ) {
        let scale = viewport.scale_factor();
        let instance = SuperellipseInstance {
            rect: [
                bounds.x * scale,
                bounds.y * scale,
                bounds.width * scale,
                bounds.height * scale,
            ],
            fill: self.fill,
            rim: self.rim,
            params: [self.radius * scale, self.rim_width * scale, 0.0, 0.0],
        };

        let slot = pipeline.instances.len();
        pipeline.instances.push(instance);
        self.slot.store(slot as u32, Ordering::Relaxed);

        if pipeline.instances.len() > pipeline.capacity {
            let new_capacity = (pipeline.capacity * 2).max(pipeline.instances.len());
            pipeline.buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("oshell.superellipse_panel.instances"),
                size: new_capacity as u64 * SuperellipseInstance::STRIDE,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            pipeline.capacity = new_capacity;
            let mut all = Vec::with_capacity(
                pipeline.instances.len() * SuperellipseInstance::STRIDE as usize,
            );
            for item in &pipeline.instances {
                all.extend_from_slice(&item.to_bytes());
            }
            queue.write_buffer(&pipeline.buffer, 0, &all);
        } else {
            queue.write_buffer(
                &pipeline.buffer,
                slot as u64 * SuperellipseInstance::STRIDE,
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

fn panel_rim_color(theme: &Theme, alpha: f32) -> Color {
    if alpha <= 0.0 {
        return Color::TRANSPARENT;
    }
    if is_light(theme) {
        Color::from_rgba8(15, 23, 42, 0.08 * alpha)
    } else {
        Color::from_rgba8(148, 163, 184, 0.16 * alpha)
    }
}

fn stroke_panel_rim(frame: &mut canvas::Frame, size: Size, radius: f32, rim: Color) {
    if rim.a <= 0.0 || size.width <= 2.0 || size.height <= 2.0 {
        return;
    }
    let inset = Size::new(size.width - 1.0, size.height - 1.0);
    frame.with_save(|frame| {
        frame.translate(iced::Vector::new(0.5, 0.5));
        frame.stroke(
            &panel_path(inset, (radius - 0.5).max(0.0)),
            canvas::Stroke::default().with_color(rim).with_width(1.0),
        );
    });
}

fn content_fill(role: UiColor, theme: &Theme, continuous: bool) -> Color {
    let base = role.resolve(theme);
    // Workspace panes share the window background. Cards keep their own fill.
    if continuous {
        base.scale_alpha(theme.palette().background.a)
    } else {
        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_header_and_item_use_host_library_geometry() {
        use iced::{
            Font, Pixels,
            advanced::{layout::Limits, renderer::Headless, widget::Tree},
        };
        let renderer = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(Renderer::new(
                Font::DEFAULT,
                Pixels(13.0),
                Some("tiny-skia"),
            ))
            .unwrap();
        for width in [NAV_WIDTH, NAV_MIN_WIDTH, 140.0] {
            let compact = navigation_compact(width);
            let mut header: Element<'_, ()> =
                navigation_header(iced::widget::text("Section"), compact);
            let mut item: Element<'_, ()> =
                navigation_item(iced::widget::text("Item"), compact, true, Some(()));
            for (view, height) in [
                (&mut header, NAV_SECTION_HEIGHT),
                (&mut item, NAV_ITEM_HEIGHT),
            ] {
                let mut tree = Tree::new(view.as_widget());
                let limits = Limits::new(Size::ZERO, Size::new(width, 700.0));
                let node = view.as_widget_mut().layout(&mut tree, &renderer, &limits);
                assert_eq!(node.bounds().height, height as f32);
                assert_eq!(node.bounds().width, width);
            }
            let mut frame: Element<'_, ()> =
                navigation_pane(iced::widget::Space::new().width(Fill).height(Fill), width);
            let mut tree = Tree::new(frame.as_widget());
            let node = frame.as_widget_mut().layout(
                &mut tree,
                &renderer,
                &Limits::new(Size::ZERO, Size::new(900.0, 700.0)),
            );
            assert_eq!(node.bounds().width, width);
            assert_eq!(node.bounds().height, 700.0);
        }
    }

    #[test]
    fn sidebar_shrinks_with_the_main_card_and_respects_its_minimum() {
        assert_eq!(sidebar_width(900.0, 280.0, 192.0, 192.0), 280.0);
        assert_eq!(sidebar_width(508.0, 280.0, 192.0, 192.0), 250.0);
        assert_eq!(sidebar_width(392.0, 280.0, 192.0, 192.0), 192.0);
        assert_eq!(sidebar_width(300.0, 280.0, 192.0, 192.0), 192.0);
        assert_eq!(sidebar_width(380.0, 192.0, 160.0, 192.0), 180.0);
        assert_eq!(sidebar_width(350.0, 192.0, 160.0, 192.0), 160.0);
    }

    #[test]
    fn window_gradient_shows_through_panes_but_not_cards() {
        let theme = crate::style::theme_with_panel_opacity(
            crate::config::Appearance {
                light: true,
                ..Default::default()
            },
            0,
        );
        assert_eq!(content_fill(HOSTS_PANEL, &theme, true).a, 0.0);
        assert_eq!(
            content_fill(super::super::LARGE_PANEL, &theme, false).a,
            1.0
        );
    }
}

fn panel_path(size: Size, requested_radius: f32) -> canvas::Path {
    let width = size.width;
    let height = size.height;
    let radius = requested_radius.clamp(0.0, (width / 2.0).min(height / 2.0));

    // Two symmetric Bézier segments meet with continuous curvature.
    let midpoint = radius * 0.159_103_59;
    let control = radius * 0.589_138_9;
    canvas::Path::new(|path| {
        path.move_to(Point::new(radius, 0.0));
        path.line_to(Point::new(width - radius, 0.0));
        path.bezier_curve_to(
            Point::new(width - control, 0.0),
            Point::new(width - 2.0 * midpoint, 0.0),
            Point::new(width - midpoint, midpoint),
        );
        path.bezier_curve_to(
            Point::new(width, 2.0 * midpoint),
            Point::new(width, control),
            Point::new(width, radius),
        );
        path.line_to(Point::new(width, height - radius));
        path.bezier_curve_to(
            Point::new(width, height - control),
            Point::new(width, height - 2.0 * midpoint),
            Point::new(width - midpoint, height - midpoint),
        );
        path.bezier_curve_to(
            Point::new(width - 2.0 * midpoint, height),
            Point::new(width - control, height),
            Point::new(width - radius, height),
        );
        path.line_to(Point::new(radius, height));
        path.bezier_curve_to(
            Point::new(control, height),
            Point::new(2.0 * midpoint, height),
            Point::new(midpoint, height - midpoint),
        );
        path.bezier_curve_to(
            Point::new(0.0, height - 2.0 * midpoint),
            Point::new(0.0, height - control),
            Point::new(0.0, height - radius),
        );
        path.line_to(Point::new(0.0, radius));
        path.bezier_curve_to(
            Point::new(0.0, control),
            Point::new(0.0, 2.0 * midpoint),
            Point::new(midpoint, midpoint),
        );
        path.bezier_curve_to(
            Point::new(2.0 * midpoint, 0.0),
            Point::new(control, 0.0),
            Point::new(radius, 0.0),
        );
        path.close();
    })
}
