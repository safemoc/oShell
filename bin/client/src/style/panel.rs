use iced::{
    Element, Fill, Point, Rectangle, Renderer, Size, Theme, mouse,
    widget::{canvas, stack},
};

use super::UiColor;

pub(crate) fn continuous<'a, Message: 'a>(
    content: Element<'a, Message>,
    color: UiColor,
) -> Element<'a, Message> {
    stack![canvas(PanelPaint(color)).width(Fill).height(Fill), content]
        .width(Fill)
        .height(Fill)
        .into()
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
        frame.fill(&panel_path(bounds.size()), self.0.resolve(theme));
        vec![frame.into_geometry()]
    }
}

fn panel_path(size: Size) -> canvas::Path {
    let width = size.width;
    let height = size.height;
    let radius = 12.0_f32.min(width / 2.0).min(height / 2.0);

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
