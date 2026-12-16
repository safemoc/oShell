use iced::{
    Color, Element, Fill, Point, Rectangle, Renderer, Size, Theme, mouse,
    widget::{Row, canvas, stack},
};

use super::{HOSTS_PANEL, UiColor};

pub(crate) const PAGE_INSET: u32 = 10;
pub(crate) const PAGE_TOP_INSET: u32 = 4;
pub(crate) const PAGE_GAP: u32 = 8;
const PANEL_RADIUS: f32 = 12.0;

pub(crate) fn page_padding() -> iced::Padding {
    iced::padding::all(PAGE_INSET)
        .vertical(PAGE_TOP_INSET)
        .left(2)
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
    stack![canvas(PanelPaint(color)).width(Fill).height(Fill), content]
        .width(Fill)
        .height(Fill)
        .into()
}

// Size the backing canvas from the actual content, including shrink-wrapped cards.
pub(crate) fn card<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    color: UiColor,
    radius: f32,
) -> Element<'a, Message> {
    stack![content.into()]
        .push_under(canvas(CardPaint { color, radius }).width(Fill).height(Fill))
        .into()
}

struct CardPaint {
    color: UiColor,
    radius: f32,
}

impl<Message> canvas::Program<Message> for CardPaint {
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
        paint(
            &mut frame,
            bounds.size(),
            self.radius,
            Some(content_fill(self.color, theme, false)),
            Color::TRANSPARENT,
            0.0,
        );
        vec![frame.into_geometry()]
    }
}

pub(super) fn paint(
    frame: &mut canvas::Frame,
    size: Size,
    radius: f32,
    fill: Option<Color>,
    border: Color,
    thickness: f32,
) {
    let thickness = thickness.clamp(0.0, size.width.min(size.height) / 2.0);
    if thickness > 0.0 {
        if fill.is_some() {
            frame.fill(&panel_path(size, radius), border);
        } else {
            let half = thickness / 2.0;
            let inset = Size::new(size.width - thickness, size.height - thickness);
            frame.with_save(|frame| {
                frame.translate(iced::Vector::new(half, half));
                frame.stroke(
                    &panel_path(inset, (radius - half).max(0.0)),
                    canvas::Stroke::default()
                        .with_color(border)
                        .with_width(thickness),
                );
            });
        }
    }
    if let Some(color) = fill {
        let inner = Size::new(size.width - 2.0 * thickness, size.height - 2.0 * thickness);
        if inner.width > 0.0 && inner.height > 0.0 {
            frame.with_save(|frame| {
                frame.translate(iced::Vector::new(thickness, thickness));
                frame.fill(&panel_path(inner, (radius - thickness).max(0.0)), color);
            });
        }
    }
}

struct PanelPaint(UiColor);

impl<Message> canvas::Program<Message> for PanelPaint {
    type State = ();

    fn draw(
        &self,
        _: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        frame.fill(
            &panel_path(bounds.size(), PANEL_RADIUS),
            content_fill(self.0, theme, true),
        );
        vec![frame.into_geometry()]
    }
}

fn content_fill(role: UiColor, theme: &Theme, continuous: bool) -> Color {
    let base = role.resolve(theme);
    // Apply the wallpaper setting only to large continuous surfaces, not input,
    // popover or terminal colors. A regular palette carries full opacity.
    use super::LARGE_PANEL;
    let same = |other: UiColor| role.dark == other.dark && role.light == other.light;
    if same(HOSTS_PANEL) || (continuous && same(LARGE_PANEL)) {
        base.scale_alpha(theme.palette().background.a)
    } else {
        base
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
