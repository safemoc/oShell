use std::{
    f32::consts::{FRAC_PI_2, PI, TAU},
    sync::atomic::{AtomicU32, Ordering},
    time::Instant,
};

use iced::{
    Border, Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget,
        graphics::{self, geometry::Renderer as _},
        layout,
        renderer::{self, Quad, Renderer as _},
        widget::{Tree, tree},
    },
    mouse, touch, wgpu,
    widget::{canvas, shader},
    window,
};

use super::{
    super::{Event as HostEvent, HostDisplay, Message},
    blend,
};
use crate::style::{ACCENT, ACCENT_SURFACE, BORDER, FIELD, MUTED, TEXT};

const SWITCHER_WIDTH: f32 = 68.0;
const TRACK_INSET: f32 = 3.0;
const TRACK_RADIUS: f32 = 8.0;
const WATER_RADIUS: f32 = 5.5;
const FLOW_SECONDS: f32 = 0.30;

pub(super) fn display_switcher<'a>(display: HostDisplay, height: u32) -> Element<'a, Message> {
    Element::new(LiquidToggle {
        display,
        height: height as f32,
    })
}

struct LiquidToggle {
    display: HostDisplay,
    height: f32,
}

fn display_position(display: HostDisplay) -> f32 {
    match display {
        HostDisplay::List => 0.0,
        HostDisplay::Cards => 1.0,
    }
}

fn toggled(display: HostDisplay) -> HostDisplay {
    match display {
        HostDisplay::List => HostDisplay::Cards,
        HostDisplay::Cards => HostDisplay::List,
    }
}

#[derive(Debug, Default)]
struct ToggleState {
    target: HostDisplay,
    progress: f32,
    press: f32,
    hover: f32,
    hovered: bool,
    pressed: bool,
    last_tick: Option<Instant>,
}

fn smoothstep(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

impl ToggleState {
    fn new(display: HostDisplay) -> Self {
        Self {
            target: display,
            progress: display_position(display),
            ..Self::default()
        }
    }

    // Run the same flow backwards on reversal, including the surface wave.
    // Progress is linear in real time so a delayed frame cannot prolong the motion.
    fn step_dt(&mut self, dt: f32) -> bool {
        fn approach(value: &mut f32, goal: f32, step: f32) {
            if *value < goal {
                *value = (*value + step).min(goal);
            } else {
                *value = (*value - step).max(goal);
            }
        }

        let press_goal = f32::from(self.pressed);
        let hover_goal = f32::from(self.hovered);
        let goal = display_position(self.target);
        approach(&mut self.progress, goal, dt / FLOW_SECONDS);
        approach(&mut self.press, press_goal, dt / 0.085);
        approach(&mut self.hover, hover_goal, dt / 0.13);
        self.progress != goal || self.press != press_goal || self.hover != hover_goal
    }

    fn advance(&mut self, now: Instant) -> bool {
        let Some(last) = self.last_tick else {
            return false;
        };
        let running = self.step_dt(now.saturating_duration_since(last).as_secs_f32());
        self.last_tick = running.then_some(now);
        running
    }
}

// Follow the two ends of the waterline around opposite sides of the same
// rounded trough. The bottom fills first, then the surface levels out.
struct Water {
    center: Point,
    flat: Vector,
    radius: f32,
    half_perimeter: f32,
    offset: f32,
    wave: f32,
    phase: f32,
}

impl Water {
    fn new(size: Size, t: f32) -> Self {
        let center = Point::new(size.width * 0.5, size.height * 0.5);
        let w = center.x - TRACK_INSET;
        let h = center.y - TRACK_INSET;
        let radius = WATER_RADIUS.min(w * 0.5).min(h * 0.5);
        let flat = Vector::new(w - radius, h - radius);
        let half_perimeter = 2.0 * (flat.x + flat.y) + PI * radius;
        Self {
            center,
            flat,
            radius,
            half_perimeter,
            offset: t * half_perimeter,
            wave: 4.0 * t * (1.0 - t),
            phase: (t - 0.5) * TAU,
        }
    }

    // Distance starts at the top center and increases towards the left.
    fn rim(&self, distance: f32) -> Point {
        let half = self.half_perimeter;
        let right = distance > half;
        let d = if right {
            2.0 * half - distance
        } else {
            distance
        };
        let bottom = d > half * 0.5;
        let d = if bottom { half - d } else { d };
        let r = self.radius;
        let a = ((d - self.flat.x) / r).clamp(0.0, FRAC_PI_2);
        let x = self.flat.x.min(d) + r * a.sin();
        let y = self.flat.y.min(half * 0.5 - d) + r * a.cos();
        self.center + Vector::new(if right { x } else { -x }, if bottom { y } else { -y })
    }

    fn shape(&self, phase_shift: f32, lift: f32) -> canvas::Path {
        if self.wave == 0.0 {
            let x = if self.offset == 0.0 {
                TRACK_INSET
            } else {
                self.center.x
            };
            return canvas::Path::rounded_rectangle(
                Point::new(x, TRACK_INSET),
                Size::new(
                    self.center.x - TRACK_INSET,
                    2.0 * (self.center.y - TRACK_INSET),
                ),
                self.radius.into(),
            );
        }

        let a = self.rim(self.offset);
        let b = self.rim(self.offset + self.half_perimeter);
        let span = a.distance(b);
        let along = (b - a) / span;
        let normal = Vector::new(along.y, -along.x);
        let turn = self.radius * (1.0 - 0.35 * self.wave);
        let start = self.offset + turn;
        let end = self.offset + self.half_perimeter - turn;
        let phase = self.phase - phase_shift;
        // Remove the mean of the sine under the sin² envelope so the crest
        // displaces an equal trough instead of swelling the whole selection.
        let mean = 0.5 * phase.sin();

        canvas::Path::new(|path| {
            path.move_to(self.rim(start));
            for i in 1..=48 {
                path.line_to(self.rim(start + (end - start) * i as f32 / 48.0));
            }
            // Round the two places where the free surface meets the wall.
            let tangent = 0.5523 * turn;
            path.bezier_curve_to(
                self.rim(end + tangent),
                b - along * (turn - tangent),
                b - along * turn,
            );
            for i in 1..=32 {
                let u = 1.0 - i as f32 / 32.0;
                let position = a + along * (turn + u * (span - 2.0 * turn));
                let crest = (TAU * u - phase).sin() - mean;
                let envelope = (PI * u).sin().powi(2);
                let height = self.wave * envelope * self.radius * (0.85 * crest + lift);
                path.line_to(position + normal * height);
            }
            path.bezier_curve_to(
                a + along * (turn - tangent),
                self.rim(start - tangent),
                self.rim(start),
            );
            path.close();
        })
    }
}

impl Widget<Message, Theme, Renderer> for LiquidToggle {
    fn tag(&self) -> tree::Tag {
        struct Tag;
        tree::Tag::of::<Tag>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(ToggleState::new(self.display))
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(SWITCHER_WIDTH), Length::Fixed(self.height))
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::atomic(
            limits,
            Length::Fixed(SWITCHER_WIDTH),
            Length::Fixed(self.height),
        )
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
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<ToggleState>();
        let over = cursor.is_over(bounds);
        let mut changed = state.target != self.display || state.hovered != over;
        state.target = self.display;
        state.hovered = over;

        let release = match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if over => {
                state.pressed = true;
                changed = true;
                shell.capture_event();
                None
            }
            Event::Touch(touch::Event::FingerPressed { position, .. })
                if bounds.contains(*position) =>
            {
                state.pressed = true;
                changed = true;
                shell.capture_event();
                None
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => Some(over),
            Event::Touch(touch::Event::FingerLifted { position, .. }) => {
                Some(bounds.contains(*position))
            }
            Event::Touch(touch::Event::FingerLost { .. }) => Some(false),
            _ => None,
        };
        if let Some(inside) = release
            && state.pressed
        {
            state.pressed = false;
            changed = true;
            if inside {
                state.target = toggled(self.display);
                shell.publish(Message(HostEvent::SetDisplay(state.target)));
            }
        }
        if changed {
            state.last_tick.get_or_insert_with(Instant::now);
            shell.request_redraw();
        }
        if let Event::Window(window::Event::RedrawRequested(at)) = event
            && state.advance(*at)
        {
            shell.request_redraw();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<ToggleState>();
        if state.pressed || cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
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
        if bounds.width <= 2.0 * TRACK_INSET
            || bounds.height <= 2.0 * TRACK_INSET
            || bounds.intersection(viewport).is_none()
        {
            return;
        }

        let state = tree.state.downcast_ref::<ToggleState>();
        let light = !theme.extended_palette().is_dark;
        let border = BORDER.resolve(theme);
        let field = FIELD.resolve(theme);
        let accent = ACCENT.resolve(theme);
        let surface = ACCENT_SURFACE.resolve(theme);
        let hover = smoothstep(state.hover);
        let press = smoothstep(state.press);
        let track = if light {
            blend(field, border, 0.28 + 0.14 * hover)
        } else {
            blend(field, border, 0.18 * hover)
        };
        let progress = smoothstep(state.progress);
        let water = Water::new(bounds.size(), progress);
        let top = if light { field } else { surface };
        let depth = if light { 0.13 } else { 0.23 };
        let reflection = blend(accent, Color::WHITE, if light { 0.27 } else { 0.38 });
        let stop0 = blend(top, accent, 0.04 + 0.11 * press);
        let stop1 = blend(surface, accent, 0.09 * press + 0.06 * water.wave);
        let stop2 = blend(surface, accent, depth + 0.06 * hover + 0.05 * press);
        let rim_col = reflection.scale_alpha(0.40 + 0.12 * hover - 0.20 * water.wave);
        let wave2_col = accent.scale_alpha(0.21 * water.wave);
        let active = if light {
            blend(accent, Color::BLACK, 0.13)
        } else {
            blend(accent, Color::WHITE, 0.31)
        };
        let inactive = blend(MUTED.resolve(theme), TEXT.resolve(theme), 0.32 * hover);
        let list_col = blend(active, inactive, progress);
        let cards_col = blend(inactive, active, progress);

        if let Renderer::Primary(_) = renderer {
            let widget = shader(LiquidShaderProgram {
                track,
                border,
                stop0,
                stop1,
                stop2,
                rim_col,
                wave2_col,
                list_col,
                cards_col,
                progress,
            })
            .width(Length::Fill)
            .height(Length::Fill);
            <shader::Shader<Message, LiquidShaderProgram> as Widget<
                Message,
                Theme,
                Renderer,
            >>::draw(
                &widget, tree, renderer, theme, style, layout, cursor, viewport,
            );
            return;
        }

        renderer.fill_quad(
            Quad {
                bounds,
                border: Border {
                    color: border,
                    width: 1.0,
                    radius: TRACK_RADIUS.into(),
                },
                ..Quad::default()
            },
            track,
        );

        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let fill = canvas::gradient::Linear::new(
            Point::new(0.0, TRACK_INSET),
            Point::new(0.0, bounds.height - TRACK_INSET),
        )
        .add_stop(0.0, stop0)
        .add_stop(0.46, stop1)
        .add_stop(1.0, stop2);

        if water.wave > 0.0 {
            frame.fill(&water.shape(FRAC_PI_2, 0.46), wave2_col);
        }
        let body = water.shape(0.0, 0.0);
        frame.fill(&body, fill);
        frame.stroke(
            &body,
            canvas::Stroke::default()
                .with_line_join(canvas::LineJoin::Round)
                .with_width(0.9)
                .with_color(rim_col),
        );
        draw_icons(&mut frame, water.center, list_col, cards_col);
        renderer.with_translation(Vector::new(bounds.x, bounds.y), |renderer| {
            renderer.draw_geometry(frame.into_geometry());
        });
    }
}

fn draw_icons(frame: &mut canvas::Frame, center: Point, list_col: Color, cards_col: Color) {
    let cell_offset = (center.x - TRACK_INSET) * 0.5;
    let left_center = Point::new(center.x - cell_offset, center.y);
    let right_center = Point::new(center.x + cell_offset, center.y);
    for row_y in [-4.0_f32, 0.0, 4.0] {
        frame.fill(
            &canvas::Path::circle(Point::new(left_center.x - 4.5, left_center.y + row_y), 0.9),
            list_col,
        );
        let bar = canvas::Path::line(
            Point::new(left_center.x - 1.9, left_center.y + row_y),
            Point::new(left_center.x + 5.0, left_center.y + row_y),
        );
        frame.stroke(
            &bar,
            canvas::Stroke::default()
                .with_color(list_col)
                .with_width(1.3)
                .with_line_cap(canvas::LineCap::Round),
        );
    }

    for (dx, dy) in [(-3.0_f32, -3.0_f32), (3.0, -3.0), (-3.0, 3.0), (3.0, 3.0)] {
        let tile = canvas::Path::rounded_rectangle(
            Point::new(right_center.x + dx - 2.1, right_center.y + dy - 2.1),
            Size::new(4.2, 4.2),
            1.0.into(),
        );
        frame.stroke(
            &tile,
            canvas::Stroke::default()
                .with_color(cards_col)
                .with_width(1.25),
        );
    }
}

struct LiquidShaderProgram {
    track: Color,
    border: Color,
    stop0: Color,
    stop1: Color,
    stop2: Color,
    rim_col: Color,
    wave2_col: Color,
    list_col: Color,
    cards_col: Color,
    progress: f32,
}

impl shader::Program<Message> for LiquidShaderProgram {
    type State = ToggleState;
    type Primitive = LiquidPrimitive;

    fn draw(
        &self,
        _state: &ToggleState,
        _cursor: mouse::Cursor,
        _bounds: Rectangle,
    ) -> Self::Primitive {
        let pack = |color: Color| graphics::color::pack(color).components();
        LiquidPrimitive {
            track: pack(self.track),
            border: pack(self.border),
            stop0: pack(self.stop0),
            stop1: pack(self.stop1),
            stop2: pack(self.stop2),
            rim_col: pack(self.rim_col),
            wave2_col: pack(self.wave2_col),
            list_col: pack(self.list_col),
            cards_col: pack(self.cards_col),
            progress: self.progress,
            slot: AtomicU32::new(0),
        }
    }
}

#[derive(Debug)]
struct LiquidPrimitive {
    track: [f32; 4],
    border: [f32; 4],
    stop0: [f32; 4],
    stop1: [f32; 4],
    stop2: [f32; 4],
    rim_col: [f32; 4],
    wave2_col: [f32; 4],
    list_col: [f32; 4],
    cards_col: [f32; 4],
    progress: f32,
    slot: AtomicU32,
}

#[derive(Clone, Copy)]
struct LiquidInstance {
    rect: [f32; 4],
    track: [f32; 4],
    border: [f32; 4],
    stop0: [f32; 4],
    stop1: [f32; 4],
    stop2: [f32; 4],
    rim_col: [f32; 4],
    wave2_col: [f32; 4],
    list_col: [f32; 4],
    cards_col: [f32; 4],
    params: [f32; 4], // [scale, progress, track_radius, water_radius]
}

impl LiquidInstance {
    const WORDS: usize = 44;
    const STRIDE: u64 = (Self::WORDS * 4) as u64;

    fn to_bytes(self) -> [u8; Self::WORDS * 4] {
        let mut out = [0u8; Self::WORDS * 4];
        let groups = [
            self.rect,
            self.track,
            self.border,
            self.stop0,
            self.stop1,
            self.stop2,
            self.rim_col,
            self.wave2_col,
            self.list_col,
            self.cards_col,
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

struct LiquidPipeline {
    pipeline: wgpu::RenderPipeline,
    instances: Vec<LiquidInstance>,
    buffer: wgpu::Buffer,
    capacity: usize,
}

const LIQUID_TOGGLE_WGSL: &str = r#"
struct InstanceInput {
    @location(0) rect: vec4<f32>,
    @location(1) track: vec4<f32>,
    @location(2) border: vec4<f32>,
    @location(3) stop0: vec4<f32>,
    @location(4) stop1: vec4<f32>,
    @location(5) stop2: vec4<f32>,
    @location(6) rim_col: vec4<f32>,
    @location(7) wave2_col: vec4<f32>,
    @location(8) list_col: vec4<f32>,
    @location(9) cards_col: vec4<f32>,
    @location(10) params: vec4<f32>,
}

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) rect: vec4<f32>,
    @location(1) @interpolate(flat) track: vec4<f32>,
    @location(2) @interpolate(flat) border: vec4<f32>,
    @location(3) @interpolate(flat) stop0: vec4<f32>,
    @location(4) @interpolate(flat) stop1: vec4<f32>,
    @location(5) @interpolate(flat) stop2: vec4<f32>,
    @location(6) @interpolate(flat) rim_col: vec4<f32>,
    @location(7) @interpolate(flat) wave2_col: vec4<f32>,
    @location(8) @interpolate(flat) list_col: vec4<f32>,
    @location(9) @interpolate(flat) cards_col: vec4<f32>,
    @location(10) @interpolate(flat) params: vec4<f32>,
}

const PI: f32 = 3.141592653589793;
const TAU: f32 = 6.283185307179586;
const FRAC_PI_2: f32 = 1.5707963267948966;
const TRACK_INSET: f32 = 3.0;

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
    out.track = inst.track;
    out.border = inst.border;
    out.stop0 = inst.stop0;
    out.stop1 = inst.stop1;
    out.stop2 = inst.stop2;
    out.rim_col = inst.rim_col;
    out.wave2_col = inst.wave2_col;
    out.list_col = inst.list_col;
    out.cards_col = inst.cards_col;
    out.params = inst.params;
    return out;
}

fn premul(rgb: vec3<f32>, a: f32) -> vec4<f32> {
    return vec4<f32>(rgb * a, a);
}

fn over(top: vec4<f32>, bottom: vec4<f32>) -> vec4<f32> {
    return top + bottom * (1.0 - top.a);
}

fn sd_rounded_box(p: vec2<f32>, half_size: vec2<f32>, r: f32) -> f32 {
    let cr = clamp(r, 0.0, min(half_size.x, half_size.y));
    let q = abs(p) - half_size + vec2<f32>(cr, cr);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0, 0.0))) - cr;
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
    return length(pa - ba * h);
}

fn trough_rim(
    distance: f32,
    center: vec2<f32>,
    flat_ext: vec2<f32>,
    radius: f32,
    half_perim: f32,
) -> vec2<f32> {
    let right_side = distance > half_perim;
    var d = distance;
    if (right_side) {
        d = 2.0 * half_perim - distance;
    }
    let bottom_side = d > half_perim * 0.5;
    if (bottom_side) {
        d = half_perim - d;
    }
    let a = clamp((d - flat_ext.x) / max(radius, 1e-4), 0.0, FRAC_PI_2);
    let x = min(flat_ext.x, d) + radius * sin(a);
    let y = min(flat_ext.y, half_perim * 0.5 - d) + radius * cos(a);
    let sx = select(-x, x, right_side);
    let sy = select(-y, y, bottom_side);
    return center + vec2<f32>(sx, sy);
}

fn water_sdf(
    p_local: vec2<f32>,
    size_local: vec2<f32>,
    t: f32,
    water_r: f32,
    phase_shift: f32,
    lift: f32,
) -> f32 {
    let center = size_local * 0.5;
    let w = center.x - TRACK_INSET;
    let h = center.y - TRACK_INSET;
    let radius = min(water_r, min(w * 0.5, h * 0.5));
    let wave = 4.0 * t * (1.0 - t);

    if (wave <= 0.0005) {
        let cell_w = center.x - TRACK_INSET;
        let cell_h = 2.0 * (center.y - TRACK_INSET);
        let x0 = select(TRACK_INSET, center.x, t > 0.5);
        let box_center = vec2<f32>(x0 + cell_w * 0.5, TRACK_INSET + cell_h * 0.5);
        return sd_rounded_box(p_local - box_center, vec2<f32>(cell_w * 0.5, cell_h * 0.5), radius);
    }

    let trough_dist = sd_rounded_box(p_local - center, vec2<f32>(w, h), radius);

    let flat_ext = vec2<f32>(w - radius, h - radius);
    let half_perim = 2.0 * (flat_ext.x + flat_ext.y) + PI * radius;
    let offset = t * half_perim;
    let a = trough_rim(offset, center, flat_ext, radius, half_perim);
    let b = trough_rim(offset + half_perim, center, flat_ext, radius, half_perim);
    let span = max(distance(a, b), 1e-4);
    let along = (b - a) / span;
    // Outward normal points away from the liquid into the empty half of the trough.
    let outward = vec2<f32>(along.y, -along.x);

    let turn = radius * (1.0 - 0.35 * wave);
    let inner_span = max(span - 2.0 * turn, 1e-3);
    let u = clamp((dot(p_local - a, along) - turn) / inner_span, 0.0, 1.0);

    let phase = (t - 0.5) * TAU - phase_shift;
    let mean = 0.5 * sin(phase);
    let crest = sin(TAU * u - phase) - mean;
    let env_s = sin(PI * u);
    let envelope = env_s * env_s;
    let wave_h = wave * envelope * radius * (0.85 * crest + lift);

    let surface_dist = dot(p_local - a, outward) - wave_h;

    // Smooth-intersect the trough wall and the free liquid surface to round the meniscus corners.
    let k = max(0.32 * turn, 0.5);
    let sm = max(k - abs(trough_dist - surface_dist), 0.0) / k;
    return max(trough_dist, surface_dist) + sm * sm * k * 0.25;
}

fn icons_sdf(p_local: vec2<f32>, center: vec2<f32>) -> vec2<f32> {
    let cell_offset = (center.x - TRACK_INSET) * 0.5;
    let lc = vec2<f32>(center.x - cell_offset, center.y);
    let rc = vec2<f32>(center.x + cell_offset, center.y);

    var d_list = 1e5;
    for (var i: i32 = -1; i <= 1; i = i + 1) {
        let ry = f32(i) * 4.0;
        let dot_d = length(p_local - vec2<f32>(lc.x - 4.5, lc.y + ry)) - 0.9;
        let bar_d = sd_segment(
            p_local,
            vec2<f32>(lc.x - 1.9, lc.y + ry),
            vec2<f32>(lc.x + 5.0, lc.y + ry),
        ) - 0.65;
        d_list = min(d_list, min(dot_d, bar_d));
    }

    let q = abs(p_local - rc) - vec2<f32>(3.0, 3.0);
    let tile_outer = sd_rounded_box(q, vec2<f32>(2.1, 2.1), 1.0);
    let d_cards = abs(tile_outer + 0.35) - 0.60;

    return vec2<f32>(d_list, d_cards);
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let scale = input.params.x;
    let progress = input.params.y;
    let track_r_phys = input.params.z;
    let water_r_local = input.params.w;

    // Snap the outer track bounds to physical pixels just like Iced's native Quad shader.
    let snapped_min = round(input.rect.xy + vec2<f32>(0.001, 0.001));
    let snapped_max = round(input.rect.xy + input.rect.zw + vec2<f32>(0.001, 0.001));
    let rect_size = max(snapped_max - snapped_min, vec2<f32>(1.0, 1.0));
    let half_phys = rect_size * 0.5;
    let p_phys = input.position.xy - (snapped_min + half_phys);

    let d_track = sd_rounded_box(p_phys, half_phys, track_r_phys);
    let track_cov = clamp(0.5 - d_track, 0.0, 1.0);
    if (track_cov <= 0.0) {
        return vec4<f32>(0.0);
    }

    let size_local = rect_size / scale;
    let p_local = (input.position.xy - snapped_min) / scale;

    // Base track fill
    var col = premul(input.track.rgb, input.track.a);

    // Secondary out-of-phase wave during transition
    let wave = 4.0 * progress * (1.0 - progress);
    if (wave > 0.0005 && input.wave2_col.a > 0.001) {
        let d_wave2 = water_sdf(p_local, size_local, progress, water_r_local, FRAC_PI_2, 0.46) * scale;
        let cov2 = clamp(0.5 - d_wave2, 0.0, 1.0);
        col = over(premul(input.wave2_col.rgb, input.wave2_col.a * cov2), col);
    }

    // Primary water body with 3-stop vertical gradient and inner reflection rim
    let d_water = water_sdf(p_local, size_local, progress, water_r_local, 0.0, 0.0) * scale;
    let water_cov = clamp(0.5 - d_water, 0.0, 1.0);
    if (water_cov > 0.0) {
        let grad_span = max(size_local.y - 2.0 * TRACK_INSET, 1.0);
        let gy = clamp((p_local.y - TRACK_INSET) / grad_span, 0.0, 1.0);
        var body_c: vec4<f32>;
        if (gy < 0.46) {
            body_c = mix(input.stop0, input.stop1, smoothstep(0.0, 0.46, gy));
        } else {
            body_c = mix(input.stop1, input.stop2, smoothstep(0.46, 1.0, gy));
        }
        var water_layer = premul(body_c.rgb, body_c.a);
        let rim_w = 0.9 * scale;
        let rim_cov = clamp(0.5 - abs(d_water + rim_w * 0.5) + rim_w * 0.5, 0.0, 1.0);
        let rim_pm = premul(input.rim_col.rgb, input.rim_col.a * rim_cov);
        water_layer = over(rim_pm, water_layer);
        col = over(water_layer * water_cov, col);
    }

    // List and Grid icons
    let d_icons = icons_sdf(p_local, size_local * 0.5) * scale;
    let list_cov = clamp(0.5 - d_icons.x, 0.0, 1.0);
    if (list_cov > 0.0) {
        col = over(premul(input.list_col.rgb, input.list_col.a * list_cov), col);
    }
    let cards_cov = clamp(0.5 - d_icons.y, 0.0, 1.0);
    if (cards_cov > 0.0) {
        col = over(premul(input.cards_col.rgb, input.cards_col.a * cards_cov), col);
    }

    // Outer 1px track border composited cleanly inside the outer contour
    let border_w = 1.0 * scale;
    let border_factor = clamp(0.5 + d_track + border_w, 0.0, 1.0);
    let border_pm = premul(input.border.rgb, input.border.a);
    let border_over_col = over(border_pm, col);
    col = mix(col, border_over_col, border_factor);

    return col * track_cov;
}
"#;

impl shader::Pipeline for LiquidPipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("oshell.liquid_toggle.shader"),
            source: wgpu::ShaderSource::Wgsl(LIQUID_TOGGLE_WGSL.into()),
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("oshell.liquid_toggle.layout"),
            bind_group_layouts: &[],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("oshell.liquid_toggle.pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: LiquidInstance::STRIDE,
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
                        8 => Float32x4,
                        9 => Float32x4,
                        10 => Float32x4,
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
            label: Some("oshell.liquid_toggle.instances"),
            size: INITIAL_CAPACITY as u64 * LiquidInstance::STRIDE,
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

impl shader::Primitive for LiquidPrimitive {
    type Pipeline = LiquidPipeline;

    fn prepare(
        &self,
        pipeline: &mut Self::Pipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        viewport: &shader::Viewport,
    ) {
        let scale = viewport.scale_factor();
        let instance = LiquidInstance {
            rect: [
                bounds.x * scale,
                bounds.y * scale,
                bounds.width * scale,
                bounds.height * scale,
            ],
            track: self.track,
            border: self.border,
            stop0: self.stop0,
            stop1: self.stop1,
            stop2: self.stop2,
            rim_col: self.rim_col,
            wave2_col: self.wave2_col,
            list_col: self.list_col,
            cards_col: self.cards_col,
            params: [scale, self.progress, TRACK_RADIUS * scale, WATER_RADIUS],
        };

        let slot = pipeline.instances.len();
        pipeline.instances.push(instance);
        self.slot.store(slot as u32, Ordering::Relaxed);

        if pipeline.instances.len() > pipeline.capacity {
            let new_capacity = (pipeline.capacity * 2).max(pipeline.instances.len());
            pipeline.buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("oshell.liquid_toggle.instances"),
                size: new_capacity as u64 * LiquidInstance::STRIDE,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            pipeline.capacity = new_capacity;
            let mut all =
                Vec::with_capacity(pipeline.instances.len() * LiquidInstance::STRIDE as usize);
            for item in &pipeline.instances {
                all.extend_from_slice(&item.to_bytes());
            }
            queue.write_buffer(&pipeline.buffer, 0, &all);
        } else {
            queue.write_buffer(
                &pipeline.buffer,
                slot as u64 * LiquidInstance::STRIDE,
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

#[cfg(test)]
mod tests {
    use super::*;
    use iced::advanced::{clipboard, renderer::Headless};
    use iced::widget::canvas::path::lyon_path::iterator::PathIterator;
    use std::time::Duration;

    #[test]
    fn liquid_shader_module_compiles_with_naga() {
        let module = wgpu::naga::front::wgsl::parse_str(LIQUID_TOGGLE_WGSL)
            .expect("valid WGSL syntax");
        let mut validator = wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::default(),
        );
        validator.validate(&module).expect("valid WGSL semantics");
    }

    #[test]
    fn flow_reverses_in_place_and_stops_without_overshoot() {
        let mut state = ToggleState::new(HostDisplay::List);
        state.target = HostDisplay::Cards;
        assert!(state.step_dt(FLOW_SECONDS * 0.5));
        assert_eq!(state.progress, 0.5);

        state.target = HostDisplay::List;
        assert!(state.step_dt(FLOW_SECONDS * 0.25));
        assert_eq!(state.progress, 0.25);
        assert!(!state.step_dt(FLOW_SECONDS));
        assert_eq!(state.progress, 0.0);

        state.target = HostDisplay::Cards;
        let now = Instant::now();
        state.last_tick = Some(now);
        assert!(!state.advance(now + Duration::from_millis(500)));
        assert_eq!(state.progress, 1.0);
        assert!(state.last_tick.is_none());
    }

    #[test]
    fn hover_and_press_leave_the_water_in_place() {
        let mut state = ToggleState::new(HostDisplay::Cards);
        state.hovered = true;
        state.pressed = true;
        assert!(!state.step_dt(0.15));
        assert_eq!((state.press, state.hover, state.progress), (1.0, 1.0, 1.0));
        state.pressed = false;
        assert!(!state.step_dt(0.15));
        assert_eq!((state.press, state.progress), (0.0, 1.0));
    }

    #[test]
    fn water_flows_across_the_bottom_and_preserves_its_area() {
        let size = Size::new(
            SWITCHER_WIDTH,
            super::super::WORKSPACE_TOOLBAR_HEIGHT as f32,
        );
        let water = |t| Water::new(size, smoothstep(t));
        let mid = water(0.5);
        let left = Point::new(TRACK_INSET, mid.center.y);
        let right = Point::new(size.width - TRACK_INSET, mid.center.y);
        assert!(mid.rim(mid.offset).distance(left) < 0.001);
        assert!(mid.rim(mid.offset + mid.half_perimeter).distance(right) < 0.001);

        let area = |water: Water| {
            let path = water.shape(0.0, 0.0);
            let double_area: f32 = path
                .raw()
                .iter()
                .flattened(0.05)
                .map(|edge| {
                    let a = edge.from();
                    let b = edge.to();
                    a.x * b.y - b.x * a.y
                })
                .sum();
            double_area.abs() * 0.5
        };
        let initial = area(water(0.0));
        for i in 1..=100 {
            let ratio = area(water(i as f32 / 100.0)) / initial;
            assert!((0.97..=1.03).contains(&ratio), "area ratio {ratio} at {i}%");
        }
    }

    #[test]
    fn mouse_and_touch_toggle_once_on_release_inside() {
        let renderer = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(Renderer::new(
                iced::Font::DEFAULT,
                iced::Pixels(13.0),
                Some("tiny-skia"),
            ))
            .expect("headless software renderer");
        let mut view = display_switcher(HostDisplay::List, 32);
        let mut tree = Tree::new(view.as_widget());
        let node = layout::Node::new(Size::new(SWITCHER_WIDTH, 32.0));
        let mut dispatch = |event, cursor| {
            let mut messages = Vec::new();
            view.as_widget_mut().update(
                &mut tree,
                &event,
                Layout::new(&node),
                cursor,
                &renderer,
                &mut clipboard::Null,
                &mut Shell::new(&mut messages),
                &node.bounds(),
            );
            if let [Message(HostEvent::SetDisplay(display))] = messages.as_slice() {
                view = display_switcher(*display, 32);
                tree.diff(view.as_widget());
            }
            messages
        };
        let over = mouse::Cursor::Available(Point::new(15.0, 16.0));
        let down = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let up = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
        assert!(dispatch(down.clone(), over).is_empty());
        assert!(dispatch(up.clone(), mouse::Cursor::Unavailable).is_empty());
        assert!(dispatch(down, over).is_empty());
        assert!(matches!(
            dispatch(up, over).as_slice(),
            [Message(HostEvent::SetDisplay(HostDisplay::Cards))]
        ));

        let id = touch::Finger(1);
        let position = Point::new(50.0, 16.0);
        let press = Event::Touch(touch::Event::FingerPressed { id, position });
        let lift = Event::Touch(touch::Event::FingerLifted { id, position });
        let lost = Event::Touch(touch::Event::FingerLost { id, position });
        let outside = mouse::Cursor::Unavailable;
        assert!(dispatch(press.clone(), outside).is_empty());
        assert!(dispatch(lost, outside).is_empty());
        assert!(dispatch(lift.clone(), outside).is_empty());
        assert!(dispatch(press, outside).is_empty());
        assert!(matches!(
            dispatch(lift, outside).as_slice(),
            [Message(HostEvent::SetDisplay(HostDisplay::List))]
        ));
    }
}
