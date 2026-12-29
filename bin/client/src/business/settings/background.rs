use std::{path::PathBuf, sync::Arc};

use iced::{
    ContentFit, Element, Fill, Rectangle, Renderer, Size, Task, Theme,
    advanced::{Layout, Widget, image, layout, mouse, renderer, widget::Tree},
    widget::{column, container, row, slider, stack},
};

use crate::{
    config,
    style::{
        self, CANVAS, MUTED, TEXT, caption, control::button, input, secondary, ui_input, ui_text,
    },
    system::background::{self as local, Align, Fit, Preferences, Slot},
};

#[derive(Debug, Clone)]
pub(crate) enum Edit {
    Path(String),
    Choose,
    Import,
    Loaded(u64, Result<Option<Prepared>, String>),
    Opacity(u8),
    Panel(u8),
    Fit(Fit),
    X(Align),
    Y(Align),
    Apply,
    Reset,
}

#[derive(Debug, Clone)]
pub(crate) struct Prepared {
    handle: image::Handle,
    bytes: Arc<Vec<u8>>,
}

impl From<local::Media> for Prepared {
    fn from(media: local::Media) -> Self {
        let (w, h) = media.pixels.dimensions();
        Self {
            handle: image::Handle::from_rgba(w, h, media.pixels.into_raw()),
            bytes: Arc::new(media.bytes),
        }
    }
}

pub(super) struct Background {
    saved: Preferences,
    draft: Preferences,
    handle: Option<image::Handle>,
    path: String,
    notice: String,
    loading: bool,
    generation: u64,
}

impl Default for Background {
    fn default() -> Self {
        let saved = config::background().normalized();
        let handle = saved.slot.and_then(|slot| {
            let path = slot.path().ok()?;
            local::read(&path)
                .ok()
                .map(|image| Prepared::from(image).handle)
        });
        let notice = if saved.slot.is_some() && handle.is_none() {
            "背景副本无法读取，已使用默认渐变。".into()
        } else {
            String::new()
        };
        Self {
            saved,
            draft: saved,
            handle,
            path: String::new(),
            notice,
            loading: false,
            generation: 0,
        }
    }
}

impl Background {
    pub(super) fn abandon_draft(&mut self) {
        self.draft = self.saved;
    }

    pub(super) fn cleared(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.loading = false;
        self.saved = Preferences::default();
        self.draft = self.saved;
        self.handle = None;
        self.path.clear();
        self.notice.clear();
        local::discard_all();
    }

    pub(super) fn update(&mut self, message: Edit) {
        match message {
            Edit::Path(path) => self.path = path,
            Edit::Opacity(value) => self.draft.opacity = value,
            Edit::Panel(value) => self.draft.panel_opacity = value,
            Edit::Fit(value) => self.draft.fit = value,
            Edit::X(value) => self.draft.x = value,
            Edit::Y(value) => self.draft.y = value,
            Edit::Apply => {
                self.persist(self.draft, "已应用，重启后保留。");
            }
            Edit::Reset => {
                if self.persist(Preferences::default(), "已恢复默认渐变。") {
                    self.cleared();
                    self.notice = "已恢复默认渐变。".into();
                }
            }
            Edit::Loaded(generation, result) if generation == self.generation && self.loading => {
                self.loading = false;
                match result {
                    Ok(Some(image)) => {
                        let slot = Slot::next(self.saved.slot);
                        let previous = self.saved.slot;
                        match local::store(slot, &image.bytes) {
                            Ok(())
                                if self.persist(
                                    Preferences {
                                        slot: Some(slot),
                                        ..self.draft
                                    },
                                    "已应用，图片副本已保存在本机。",
                                ) =>
                            {
                                self.handle = Some(image.handle);
                                self.path.clear();
                                if let Some(old) = previous {
                                    local::discard(old);
                                }
                            }
                            Ok(()) => local::discard(slot),
                            Err(error) => self.notice = format!("图片没有保存：{error}"),
                        }
                    }
                    Ok(None) => self.notice.clear(),
                    Err(error) => self.notice = error,
                }
            }
            _ => {}
        }
    }

    fn persist(&mut self, next: Preferences, status: &str) -> bool {
        match config::save_background(next.normalized()) {
            Ok(()) => {
                self.saved = next.normalized();
                self.draft = self.saved;
                self.notice = status.into();
                true
            }
            Err(error) => {
                self.notice = format!("未保存：{error}");
                false
            }
        }
    }

    pub(super) fn import(&mut self, picker: bool) -> Task<Edit> {
        if self.loading {
            return Task::none();
        }
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.loading = true;
        self.notice = if picker {
            "正在选择图片…"
        } else {
            "正在读取图片…"
        }
        .into();
        let input = PathBuf::from(self.path.trim());
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    let path = if picker {
                        local::choose()?
                    } else {
                        Some(input)
                    };
                    path.map(|path| local::read(&path).map(Prepared::from))
                        .transpose()
                })
                .await
                .unwrap_or_else(|_| Err("读取背景图片失败。".into()))
            },
            move |result| Edit::Loaded(generation, result),
        )
    }

    pub(super) fn layer(&self) -> Option<Raster> {
        self.handle.as_ref().map(|handle| Raster {
            handle: handle.clone(),
            prefs: self.saved,
        })
    }

    pub(super) fn panel_opacity(&self) -> Option<u8> {
        if self.handle.is_some() && self.saved.opacity > 0 {
            Some(self.saved.panel_opacity)
        } else {
            None
        }
    }

    pub(super) fn view(&self, entry: &'static str) -> Element<'_, Edit> {
        let draft = self.draft;
        let preview_content = container(
            container(
                ui_text(if self.handle.is_some() {
                    "内容预览 · Aa"
                } else {
                    "当前使用默认渐变"
                })
                .style(TEXT.text_style()),
            )
            .padding([8, 16])
            .style(move |theme| {
                let mut tint = style::HOSTS_PANEL.resolve(theme);
                if self.handle.is_some() && draft.opacity > 0 {
                    tint.a = f32::from(draft.panel_opacity) / 100.0;
                }
                style::surface(theme, tint, 8)
            }),
        )
        .center(Fill);
        let mut preview = stack![preview_content];
        if let Some(handle) = &self.handle {
            preview = preview.push_under(Element::new(Raster {
                handle: handle.clone(),
                prefs: draft,
            }));
        }
        let preview = container(preview.width(Fill).height(180))
            .width(Fill)
            .max_width(640)
            .style(|theme| style::surface(theme, CANVAS, 8))
            .clip(true);
        let mut content = column![
            super::settings_label(entry).style(TEXT.text_style()),
            preview
        ]
        .spacing(12);
        let active = self.handle.is_some() && !self.loading;

        if entry == "背景媒体" {
            content = content.push(caption("选一张本地 PNG、JPEG 或 WebP 图片（≤16 MB、最长边 4096 像素）。原图不会被修改。"))
                .push(ui_input("也可粘贴图片的完整路径", &self.path).on_input(Edit::Path).style(input).padding([8, 10]))
                .push(row![
                    action("选择图片", (!self.loading).then_some(Edit::Choose)),
                    action("使用此路径", (!self.loading && !self.path.trim().is_empty()).then_some(Edit::Import)),
                    action("恢复默认渐变", (!self.loading && (self.handle.is_some() || self.saved.slot.is_some())).then_some(Edit::Reset)),
                ].spacing(8).wrap());
        } else if self.handle.is_none() {
            content = content.push(caption("先在「背景媒体」中选择一张图片，再调整这一项。"));
        } else {
            let controls: Element<'_, Edit> = match entry {
                "背景不透明度" => column![
                    caption(format!("图片可见度：{}%", draft.opacity)),
                    slider(0..=100, draft.opacity, Edit::Opacity)
                ]
                .spacing(8)
                .into(),
                "内容底色不透明度" => column![
                    caption(format!(
                        "内容面板底色：{}%（不改变文字、终端和输入框）",
                        draft.panel_opacity
                    )),
                    slider(65..=100, draft.panel_opacity, Edit::Panel)
                ]
                .spacing(8)
                .into(),
                "填充方式" => column![
                    caption("铺满可能裁切图片；完整显示保留全图；拉伸不保留比例。"),
                    row([
                        choice("铺满", draft.fit == Fit::Cover, Edit::Fit(Fit::Cover)),
                        choice(
                            "完整显示",
                            draft.fit == Fit::Contain,
                            Edit::Fit(Fit::Contain)
                        ),
                        choice("拉伸", draft.fit == Fit::Stretch, Edit::Fit(Fit::Stretch)),
                    ])
                    .spacing(8)
                    .wrap()
                ]
                .spacing(8)
                .into(),
                _ => {
                    let line =
                        |label, options: [&'static str; 3], axis, edit: fn(Align) -> Edit| {
                            row![
                                caption(label).width(52),
                                row([Align::Start, Align::Center, Align::End]
                                    .into_iter()
                                    .zip(options)
                                    .map(|(a, b)| choice(b, a == axis, edit(a))))
                                .spacing(6)
                            ]
                            .spacing(6)
                            .align_y(iced::Center)
                        };
                    column![
                        caption("调整图片留白或裁切的位置。拉伸填满时没有空余位置。"),
                        line("水平", ["左", "居中", "右"], draft.x, Edit::X),
                        line("垂直", ["上", "居中", "下"], draft.y, Edit::Y),
                    ]
                    .spacing(8)
                    .into()
                }
            };
            content = content.push(controls).push(action(
                "应用",
                (active && draft != self.saved).then_some(Edit::Apply),
            ));
        }
        if !self.notice.is_empty() {
            content = content.push(caption(&self.notice).style(MUTED.text_style()));
        }
        content.into()
    }
}

fn action(label: &'static str, edit: Option<Edit>) -> Element<'static, Edit> {
    button(ui_text(label))
        .style(secondary)
        .padding([6, 10])
        .on_press_maybe(edit)
        .into()
}

fn choice(label: &'static str, active: bool, edit: Edit) -> Element<'static, Edit> {
    button(ui_text(label))
        .style(if active { style::selected } else { secondary })
        .padding([6, 10])
        .on_press(edit)
        .into()
}

pub(crate) struct Raster {
    handle: image::Handle,
    prefs: Preferences,
}

impl<Message> Widget<Message, Theme, Renderer> for Raster {
    fn size(&self) -> Size<iced::Length> {
        Size::new(Fill, Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.resolve(Fill, Fill, Size::ZERO))
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use image::Renderer as _;
        let bounds = layout.bounds();
        if self.prefs.opacity == 0 {
            return;
        }
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        let Some(source) = renderer.measure_image(&self.handle) else {
            return;
        };
        let area = placement(
            bounds,
            Size::new(source.width as f32, source.height as f32),
            self.prefs,
        );
        renderer.draw_image(
            image::Image::new(self.handle.clone()).opacity(f32::from(self.prefs.opacity) / 100.0),
            area,
            clip,
        );
    }
}

fn placement(bounds: Rectangle, source: Size, prefs: Preferences) -> Rectangle {
    let size = match prefs.fit {
        Fit::Cover => ContentFit::Cover,
        Fit::Contain => ContentFit::Contain,
        Fit::Stretch => ContentFit::Fill,
    }
    .fit(source, bounds.size());
    let offset = |align, diff| match align {
        Align::Start => 0.0,
        Align::Center => diff / 2.0,
        Align::End => diff,
    };
    Rectangle {
        x: bounds.x + offset(prefs.x, bounds.width - size.width),
        y: bounds.y + offset(prefs.y, bounds.height - size.height),
        width: size.width,
        height: size.height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchors_cropping_and_letterbox_for_both_axes() {
        let bounds = Rectangle::new(iced::Point::new(10., 20.), Size::new(100., 100.));
        let source = Size::new(300., 150.);
        let prefs = Preferences {
            x: Align::End,
            y: Align::Start,
            ..Preferences::default()
        };
        let covered = placement(bounds, source, prefs);
        assert_eq!(covered.x, -90.);
        assert_eq!(covered.width, 200.);
        let contained = placement(
            bounds,
            source,
            Preferences {
                fit: Fit::Contain,
                y: Align::End,
                ..prefs
            },
        );
        assert_eq!(contained.y, 70.);
        assert_eq!(contained.height, 50.);
        assert_eq!(
            placement(
                bounds,
                source,
                Preferences {
                    fit: Fit::Stretch,
                    ..prefs
                }
            ),
            bounds
        );
    }
}
