use super::*;
mod storage;
use crate::page_view::Orientation;
use seal::POINTS_PER_MM;

#[derive(Clone, Copy)]
enum Drag {
    Move(Vec2),
    Resize(f32),
    Rotate {
        base: f32,
        start: egui::Pos2,
        offset: Vec2,
        width: f32,
        moved: bool,
    },
}

const SEAL_OUTLINE: Color32 = Color32::from_gray(0xa0);
const SEAL_HANDLE: Color32 = Color32::from_gray(0x80);
const SEAL_HANDLE_ACTIVE: Color32 = Color32::from_gray(0x55);
const OPACITY_GAP: f32 = 18.;
const OPACITY_HALO: Color32 = Color32::from_rgba_premultiplied(32, 45, 58, 64);
const HANDLE_RADIUS: f32 = 10.;
const ROTATE_HIT: f32 = 13.;
const CORNER_HIT: f32 = 12.;

fn snapped_angle(degrees: f32, shift: bool) -> i16 {
    let right_angle = (degrees / 90.).round() * 90.;
    let angle = if shift {
        (degrees / 15.).round() * 15.
    } else if (degrees - right_angle).abs() <= 3. {
        right_angle
    } else {
        degrees.round()
    };
    (angle as i16 + 180).rem_euclid(360) - 180
}

pub(crate) struct InsertSeal {
    last_handle_click: Option<f64>,
    original: Option<(String, Vec2, f32, i16, u8)>,
    pub(crate) preview: Option<egui::TextureHandle>,
    page: u16,
    points: Vec2,
    orientation: Orientation,
    signed: bool,
    stamp: Stamp,
    texture: egui::TextureHandle,
    paper: Option<RgbaImage>,
    blend: Option<Blend>,
    width: f32,
    angle: i16,
    offset: Vec2,
    drag: Option<Drag>,
    viewport: Option<Rect>,
}

impl InsertSeal {
    pub(crate) fn new(
        ctx: &Context,
        path: &Path,
        page: u16,
        size: Vec2,
        orientation: Orientation,
        signed: bool,
    ) -> Result<Self, String> {
        let image = crate::image_convert::decode(path)?;
        let mut stamp = Stamp::from_image(image, 40, 100);
        let Ink::Image(image) = &mut stamp.ink else {
            unreachable!()
        };
        Seal::default().remove_white(image);
        if image.pixels().all(|p| p[3] == 0) {
            return Err(tr(
                "No visible seal in this image.",
                "去除白底后图片为空，请选择其他印章图片。",
            )
            .into());
        }
        let texture = preview_texture(ctx, image);
        Ok(Self {
            original: None,
            preview: None,
            paper: None,
            blend: None,
            page,
            points: orientation.displayed_size(size),
            orientation,
            signed,
            stamp,
            texture,
            width: 40.,
            angle: 0,
            offset: Vec2::ZERO,
            drag: None,
            last_handle_click: None,
            viewport: None,
        })
    }

    pub(crate) fn set_paper(&mut self, image: RgbaImage) {
        self.paper = Some(match self.orientation {
            Orientation::Original => image,
            Orientation::Right => image::imageops::rotate90(&image),
            Orientation::Left => image::imageops::rotate270(&image),
            Orientation::UpsideDown => image::imageops::rotate180(&image),
        });
        self.blend = None;
    }

    // Work in displayed PDF points. Undo the reader-only rotation on export.
    fn rotation(&self) -> i16 {
        Self::rotation_for(self.orientation)
    }
    fn rotation_for(orientation: Orientation) -> i16 {
        match orientation {
            Orientation::Original => 0,
            Orientation::Right => 90,
            Orientation::UpsideDown => 180,
            Orientation::Left => -90,
        }
    }

    fn extent_per_mm(&self) -> Vec2 {
        let (sin, cos) = f32::from(self.angle).to_radians().sin_cos();
        let aspect = self.texture.aspect_ratio();
        POINTS_PER_MM
            * (egui::vec2(cos.abs(), sin.abs()) + egui::vec2(sin.abs(), cos.abs()) / aspect)
    }

    fn place(&mut self, offset: Vec2) {
        let extent = self.extent_per_mm();
        self.width = self.width.min((self.points / extent).min_elem());
        self.stamp.size =
            egui::vec2(1., 1. / self.texture.aspect_ratio()) * (self.width * POINTS_PER_MM);
        let limit = ((self.points - extent * self.width) * 0.5).max(Vec2::ZERO);
        self.offset = offset.clamp(-limit, limit);
        let inverse = egui::emath::Rot2::from_angle(-f32::from(self.rotation()).to_radians());
        self.stamp.placement = Placement::Free(inverse * (self.offset / self.points));
    }

    pub(crate) fn edit(&self) -> pdf::Edit<'_> {
        pdf::Edit::InsertSeal(self)
    }

    pub(crate) fn changed(&self) -> bool {
        self.original
            .as_ref()
            .is_none_or(|(_, offset, width, angle, opacity)| {
                (*offset - self.offset).length() > 0.001
                    || (*width - self.width).abs() > 0.001
                    || *angle != self.angle
                    || *opacity != self.stamp.opacity
            })
    }

    pub(crate) fn status(&self) -> String {
        format!(
            "{:.1} mm   {}°   ·   {}{}",
            self.width,
            self.angle,
            tr(
                "Drag corners to resize. Rotate with handle (Shift: 15°), double-click to reset. Enter applies, Esc cancels.",
                "拖四角缩放，拖圆柄旋转（Shift 每档 15°），双击圆柄回正，回车确认，Esc 取消"
            ),
            if self.signed {
                tr(" · May invalidate signatures", " · 可能导致原签名失效")
            } else {
                ""
            }
        )
    }

    pub(crate) fn outcome(&self, ctx: &Context) -> Option<bool> {
        let viewport = self.viewport?;
        ctx.input(|i| {
            if i.key_pressed(egui::Key::Escape)
                || i.key_pressed(egui::Key::Delete)
                || i.key_pressed(egui::Key::Backspace)
            {
                return Some(false);
            }
            let outside = i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !viewport.contains(p));
            (outside
                || i.key_pressed(egui::Key::Enter)
                || (i.modifiers.command
                    && [egui::Key::S, egui::Key::W, egui::Key::P, egui::Key::O]
                        .iter()
                        .any(|k| i.key_pressed(*k))))
            .then_some(true)
        })
    }

    fn handles(
        &self,
        center: egui::Pos2,
        scale: f32,
        clip: Rect,
    ) -> ([egui::Pos2; 4], egui::Pos2, egui::Pos2) {
        let rot = egui::emath::Rot2::from_angle(f32::from(self.angle).to_radians());
        let half = self.stamp.size * (scale * 0.5);
        let corners = [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)]
            .map(|(x, y)| center + rot * (half * egui::vec2(x, y)));
        let mut stem = center;
        let mut knob = center;
        for i in 0..4 {
            stem = corners[i].lerp(corners[(i + 1) % 4], 0.5);
            knob = stem + (stem - center).normalized() * 25.;
            if clip.shrink(HANDLE_RADIUS + 2.).contains(knob) {
                break;
            }
        }
        (corners, stem, knob)
    }

    fn opacity_rect(&self, center: egui::Pos2, scale: f32, clip: Rect) -> Rect {
        let (corners, _, knob) = self.handles(center, scale, clip);
        let bounds = Rect::from_points(&corners).union(Rect::from_center_size(
            knob,
            Vec2::splat(HANDLE_RADIUS * 2.),
        ));
        let width = 194_f32.min((clip.width() - 8.).max(1.));
        let height = 30.;
        let left = (center.x - width * 0.5).clamp(
            clip.left() + 4.,
            (clip.right() - width - 4.).max(clip.left() + 4.),
        );
        let below = bounds.bottom() + OPACITY_GAP;
        let above = bounds.top() - height - OPACITY_GAP;
        let top = if below + height <= clip.bottom() - 4. {
            below
        } else if above >= clip.top() + 4. {
            above
        } else {
            (clip.bottom() - height - 4.).max(clip.top() + 4.)
        };
        Rect::from_min_size(egui::pos2(left, top), egui::vec2(width, height))
    }

    fn opacity_control(&mut self, ui: &mut Ui, bar: Rect, palette: &workspace::Palette) {
        ui.painter().add(
            egui::Shadow {
                offset: [0, 2],
                blur: 8,
                spread: 0,
                color: Color32::from_black_alpha(30),
            }
            .as_shape(bar, 8),
        );
        ui.painter().rect(
            bar,
            8.,
            palette.paper,
            egui::Stroke::new(1., palette.rule),
            egui::StrokeKind::Inside,
        );
        let mut controls = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("seal-opacity")
                .max_rect(bar.shrink2(egui::vec2(9., 4.)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        controls.visuals_mut().dark_mode = false;
        controls.set_clip_rect(bar.intersect(ui.clip_rect()));
        controls.spacing_mut().item_spacing.x = 6.;
        controls.spacing_mut().interact_size.y = 16.;
        controls.label(
            egui::RichText::new(tr("Opacity", "不透明度"))
                .size(11.)
                .color(palette.label),
        );
        controls.spacing_mut().slider_width = (controls.available_width() - 40.).max(24.);
        style_slider(
            &mut controls,
            &mut self.stamp.opacity,
            5..=100,
            palette,
            SliderFocus::KeyboardHalo(OPACITY_HALO),
        );
        controls.label(
            egui::RichText::new(format!("{}%", self.stamp.opacity))
                .size(11.)
                .color(palette.label),
        );
    }

    fn hit(&self, pos: egui::Pos2, center: egui::Pos2, scale: f32, clip: Rect) -> Option<Drag> {
        let (corners, _, knob) = self.handles(center, scale, clip);
        let delta = pos - center;
        if knob.distance(pos) <= ROTATE_HIT {
            return Some(Drag::Rotate {
                base: f32::from(self.angle).to_radians() - delta.angle(),
                start: pos,
                offset: self.offset,
                width: self.width,
                moved: false,
            });
        }
        if corners
            .iter()
            .any(|p| p.distance(pos) <= CORNER_HIT && p.distance(pos) < delta.length())
        {
            return Some(Drag::Resize(self.width / delta.length().max(1.)));
        }
        let local = egui::emath::Rot2::from_angle(-f32::from(self.angle).to_radians()) * delta;
        ((local.abs() - self.stamp.size * (scale * 0.5)).max_elem() <= 0.)
            .then_some(Drag::Move(delta))
    }

    // Process absolute positions, including the release of a drag between frames.
    pub(crate) fn show(&mut self, ui: &mut Ui, rect: Rect) -> bool {
        let clip = ui.clip_rect();
        let scale = rect.width() / self.points.x;
        if self.viewport.is_none() && self.original.is_none() {
            self.place((rect.intersect(clip).center() - rect.center()) / scale);
        }
        self.viewport = Some(clip);
        let bar = self.opacity_rect(rect.center() + self.offset * scale, scale, clip);
        let mut finish = false;
        ui.input(|input| {
            for event in &input.events {
                match *event {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        ..
                    } if clip.contains(pos) && !bar.contains(pos) => {
                        self.drag = self.hit(pos, rect.center() + self.offset * scale, scale, clip);
                        if !matches!(self.drag, Some(Drag::Rotate { .. })) {
                            self.last_handle_click = None;
                        }
                        if self.drag.is_none() {
                            finish = true;
                            break;
                        }
                    }
                    egui::Event::PointerMoved(pos)
                    | egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        ..
                    } => {
                        let center = rect.center() + self.offset * scale;
                        match self.drag {
                            Some(Drag::Move(grab)) => {
                                self.place((pos - rect.center() - grab) / scale)
                            }
                            Some(Drag::Resize(factor)) => {
                                self.width = (pos.distance(center) * factor).max(3.);
                                self.place(self.offset);
                            }
                            Some(Drag::Rotate {
                                base,
                                start,
                                offset,
                                width,
                                moved,
                            }) => {
                                if moved || pos.distance(start) > 2. {
                                    self.last_handle_click = None;
                                    self.drag = Some(Drag::Rotate {
                                        base,
                                        start,
                                        offset,
                                        width,
                                        moved: true,
                                    });
                                    // Page bounds may temporarily constrain the size and center.
                                    let pivot = rect.center() + offset * scale;
                                    self.angle = snapped_angle(
                                        ((pos - pivot).angle() + base).to_degrees(),
                                        input.modifiers.shift,
                                    );
                                    self.width = width;
                                    self.place(offset);
                                } else if matches!(event, egui::Event::PointerButton { .. })
                                    && input.pointer.primary_clicked()
                                {
                                    if self
                                        .last_handle_click
                                        .is_some_and(|t| input.time - t <= 0.3)
                                    {
                                        self.angle = 0;
                                        self.place(offset);
                                        self.last_handle_click = None;
                                    } else {
                                        self.last_handle_click = Some(input.time);
                                    }
                                }
                            }
                            None => {}
                        }
                        if matches!(event, egui::Event::PointerButton { .. }) {
                            self.drag = None;
                        }
                    }
                    egui::Event::PointerGone | egui::Event::WindowFocused(false) => {
                        self.drag = None
                    }
                    _ => {}
                }
            }
        });
        let center = rect.center() + self.offset * scale;
        let target = Rect::from_center_size(center, self.stamp.size * scale);
        let texture = if let (Some(paper), Ink::Image(image)) = (&self.paper, &self.stamp.ink) {
            let rotation = egui::emath::Rot2::from_angle(f32::from(self.angle).to_radians());
            let quad = Quad {
                origin: center - rotation * (target.size() * 0.5),
                right: rotation * egui::vec2(target.width(), 0.),
                down: rotation * egui::vec2(0., target.height()),
            };
            let surface = Surface::paper(&self.texture, paper, rect);
            &Blend::update(
                &mut self.blend,
                ui.ctx(),
                image,
                quad,
                false,
                &[surface],
                false,
            )
            .texture
        } else {
            &self.texture
        };
        egui::Image::new(texture)
            .tint(Color32::WHITE.gamma_multiply(f32::from(self.stamp.opacity) / 100.))
            .rotate(f32::from(self.angle).to_radians(), Vec2::splat(0.5))
            .paint_at(ui, target);
        let (corners, stem, knob) = self.handles(center, scale, clip);
        let painter = ui.painter();
        // The floating controls sit on the PDF paper in either application theme.
        let palette = workspace::Palette {
            paper: Color32::WHITE,
            label: Color32::from_rgb(55, 62, 72),
            rule: Color32::from_rgb(221, 226, 232),
            ..workspace::Palette::for_dark_mode(false)
        };
        let outline = egui::Stroke::new(1., SEAL_OUTLINE);
        let stroke = egui::Stroke::new(1., SEAL_HANDLE);
        let highlight = egui::Stroke::new(1.5, SEAL_HANDLE_ACTIVE);
        let bar = self.opacity_rect(center, scale, clip);
        let dragging = match self.drag {
            Some(Drag::Rotate { moved, .. }) => moved,
            Some(_) => ui.input(|i| i.pointer.is_decidedly_dragging()),
            None => false,
        };
        let hover = ui
            .ctx()
            .pointer_hover_pos()
            .filter(|p| clip.contains(*p) && (dragging || !bar.contains(*p)));
        painter.add(egui::Shape::closed_line(corners.to_vec(), outline));
        painter.line_segment([stem, knob], outline);
        for pos in corners {
            let hovered = hover.is_some_and(|p| pos.distance(p) <= CORNER_HIT);
            painter.circle(
                pos,
                3.8,
                Color32::WHITE,
                if hovered { highlight } else { stroke },
            );
        }
        let rotating = matches!(self.drag, Some(Drag::Rotate { .. }));
        let active = rotating || hover.is_some_and(|p| knob.distance(p) <= ROTATE_HIT);
        let (fill, icon) = if active {
            (highlight.color, Color32::WHITE)
        } else {
            (Color32::WHITE, stroke.color)
        };
        painter.circle(
            knob,
            HANDLE_RADIUS,
            fill,
            if active { highlight } else { stroke },
        );
        workspace::image(ui.ctx(), workspace::toolbar_icon!("rotate-cw"), 14.)
            .tint(icon)
            .paint_at(ui, Rect::from_center_size(knob, Vec2::splat(14.)));
        self.opacity_control(ui, bar, &palette);
        if let Some(pos) = hover {
            ui.ctx().set_cursor_icon(
                match self.drag.or_else(|| self.hit(pos, center, scale, clip)) {
                    Some(Drag::Resize(_)) => egui::CursorIcon::ResizeNwSe,
                    Some(Drag::Rotate { .. }) => egui::CursorIcon::Grab,
                    Some(Drag::Move(_)) => egui::CursorIcon::Move,
                    None => egui::CursorIcon::Default,
                },
            );
        }
        if rotating && dragging {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            if let Some(pos) = ui.ctx().pointer_hover_pos() {
                let badge = Rect::from_min_size(pos + egui::vec2(16., 16.), egui::vec2(50., 24.));
                let origin = badge.min.min(clip.max - badge.size()).max(clip.min);
                let badge = Rect::from_min_size(origin, badge.size());
                ui.painter()
                    .rect_filled(badge, 6., Color32::from_black_alpha(205));
                ui.painter().text(
                    badge.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("{}°", self.angle),
                    egui::FontId::proportional(13.),
                    Color32::WHITE,
                );
            }
        }
        finish
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotated_seal_stays_inside_page_and_white_is_transparent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stamp.png");
        let mut image = RgbaImage::from_pixel(80, 40, Rgba([255; 4]));
        image.save(&path).unwrap();
        let ctx = Context::default();
        let load = || {
            InsertSeal::new(
                &ctx,
                &path,
                0,
                egui::vec2(100., 150.),
                Orientation::Original,
                false,
            )
        };
        assert!(load().is_err());
        image.put_pixel(1, 1, Rgba([220, 0, 0, 255]));
        image.save(&path).unwrap();
        let mut seal = load().unwrap();
        seal.angle = 37;
        seal.place(Vec2::splat(500.));
        let Ink::Image(image) = &seal.stamp.ink else {
            unreachable!()
        };
        assert_eq!(image.get_pixel(0, 0)[3], 0);
        for corner in seal.stamp.corners(seal.points, seal.angle, false) {
            assert!((corner.abs() - seal.points * 0.5).max_elem() < 0.001);
        }
    }

    #[test]
    fn rotation_snaps_and_wraps() {
        for (degrees, angle) in [
            (-2., 0),
            (87., 90),
            (183., -180),
            (272., -90),
            (356., -4),
            (364., 4),
        ] {
            assert_eq!(snapped_angle(degrees, false), angle);
        }
        assert_eq!(snapped_angle(38., true), 45);
        assert_eq!(snapped_angle(-22., true), -15);
    }

    #[test]
    fn inline_seal_moves_resizes_rotates_and_commits_on_blank_click() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stamp.png");
        RgbaImage::from_pixel(80, 80, Rgba([190, 0, 0, 255]))
            .save(&path)
            .unwrap();
        let ctx = Context::default();
        let size = egui::vec2(600., 800.);
        let rect = Rect::from_min_size(egui::Pos2::ZERO, size);
        let mut seal = InsertSeal::new(&ctx, &path, 0, size, Orientation::Original, false).unwrap();
        let halo_visible = std::cell::Cell::new(false);
        let bar_visible = std::cell::Cell::new(false);
        let frame = |seal: &mut InsertSeal, events| {
            let mut finish = false;
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(rect),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| finish = seal.show(ui, rect));
                },
            );
            let bar = seal.opacity_rect(rect.center() + seal.offset, 1., rect);
            halo_visible.set(
                output
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape, egui::Shape::Circle(c) if c.fill == OPACITY_HALO)),
            );
            let thumb = workspace::Palette::for_dark_mode(false).primary;
            assert_ne!(SEAL_OUTLINE, thumb);
            assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Path(path) if path.closed && path.points.len() == 4 && path.stroke.color == egui::epaint::ColorMode::Solid(SEAL_OUTLINE))));
            assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Circle(c) if c.fill == thumb && bar.contains(c.center))));
            bar_visible.set(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect == bar && r.fill == Color32::WHITE)));
            finish
        };
        for visuals in [egui::Visuals::light(), egui::Visuals::dark()] {
            ctx.set_visuals(visuals);
            frame(&mut seal, vec![]);
            assert!(bar_visible.get());
        }
        let drag = |seal: &mut InsertSeal, from, to| {
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            };
            frame(
                seal,
                vec![
                    button(from, true),
                    egui::Event::PointerMoved(to),
                    button(to, false),
                ],
            )
        };
        let center = rect.center() + egui::vec2(80., 90.);
        assert!(!drag(&mut seal, rect.center(), center));
        assert_eq!(seal.offset, center - rect.center());
        let corner = seal.handles(center, 1., rect).0[2];
        assert!(!drag(&mut seal, corner, center + (corner - center) * 1.5));
        assert!((seal.width - 60.).abs() < 0.01);
        let knob = seal.handles(center, 1., rect).2;
        assert!(!drag(&mut seal, knob, center + egui::vec2(100., 0.)));
        assert_eq!(seal.angle, 90);
        let bar = seal.opacity_rect(center, 1., rect);
        assert!(bar.top() > center.y);
        let press = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut seal, vec![]);
        for pos in [
            center,
            seal.handles(center, 1., rect).0[0],
            seal.handles(center, 1., rect).2,
        ] {
            assert!(!frame(&mut seal, vec![press(pos, true)]));
            assert!(!frame(
                &mut seal,
                vec![egui::Event::PointerMoved(pos + egui::vec2(10., 10.))]
            ));
            assert!(bar_visible.get());
            assert!(!frame(&mut seal, vec![press(pos, false)]));
            assert!(bar_visible.get());
        }
        let start = bar.center() + egui::vec2(38., 0.);
        let end = bar.center() - egui::vec2(15., 0.);
        assert!(!frame(
            &mut seal,
            vec![egui::Event::PointerMoved(start), press(start, true)]
        ));
        assert!(!frame(&mut seal, vec![egui::Event::PointerMoved(end)]));
        assert!(!frame(&mut seal, vec![press(end, false)]));
        assert!(!halo_visible.get());
        // Repaint while focus stays on the released slider, before any key event.
        let first = seal.stamp.opacity;
        for _ in 0..3 {
            assert!(!frame(&mut seal, vec![]));
            assert!(!halo_visible.get());
            assert_eq!(seal.stamp.opacity, first);
        }
        for target in [start, end] {
            let from = if target == start { end } else { start };
            assert!(!frame(&mut seal, vec![press(from, true)]));
            assert!(!frame(&mut seal, vec![egui::Event::PointerMoved(target)]));
            assert!(!frame(&mut seal, vec![press(target, false)]));
            assert!(!frame(&mut seal, vec![]));
            assert_eq!(seal.stamp.opacity > first, target == start);
            assert_eq!(seal.angle, 90);
        }
        let opacity = seal.stamp.opacity;
        assert!(!frame(
            &mut seal,
            vec![egui::Event::Key {
                key: egui::Key::ArrowRight,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        ));
        assert!(halo_visible.get());
        assert!(!frame(&mut seal, vec![]));
        assert!(halo_visible.get());
        assert!(seal.stamp.opacity > opacity);
        assert!(
            (10..70).contains(&seal.stamp.opacity),
            "{}",
            seal.stamp.opacity
        );
        assert_eq!(seal.offset, center - rect.center());
        let knob = seal.handles(center, 1., rect).2;
        assert!(!drag(&mut seal, knob, knob));
        assert_eq!(seal.angle, 90);
        assert!(!drag(&mut seal, knob, knob));
        assert_eq!(seal.angle, 0);
        assert_eq!(seal.offset, center - rect.center());
        let blank = egui::pos2(50., 50.);
        assert!(drag(&mut seal, blank, blank));
    }

    #[test]
    #[ignore = "requires the PDFium 7350 shared library"]
    fn saved_seal_multiplies_over_text_and_preserves_alpha() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transparency.png");
        let image = RgbaImage::from_fn(120, 40, |x, _| match x {
            0..=39 => Rgba([255; 4]),
            40..=79 => Rgba([210, 0, 0, 128]),
            _ => Rgba([210, 0, 0, 255]),
        });
        image.save(&path).unwrap();
        let mut fixture = engine.create_new_pdf().unwrap();
        let font = fixture.fonts_mut().helvetica();
        {
            let mut page = fixture
                .pages_mut()
                .create_page_at_end(PdfPagePaperSize::a4())
                .unwrap();
            for x in [250., 290., 330.] {
                page.objects_mut()
                    .create_text_object(
                        PdfPoints::new(x),
                        PdfPoints::new(414.),
                        "H",
                        font,
                        PdfPoints::new(20.),
                    )
                    .unwrap();
            }
        }
        let doc =
            pdf::Document::from_snapshot(engine, fixture.save_to_bytes().unwrap(), None).unwrap();
        let size = doc.reader_page_sizes()[0];
        let mut seal = InsertSeal::new(
            &Context::default(),
            &path,
            0,
            size,
            Orientation::Original,
            false,
        )
        .unwrap();
        seal.width = 120. / POINTS_PER_MM;
        seal.place(egui::vec2(300., size.y - 421.) - size * 0.5);
        let (edited, _) = doc.edited(engine, None, 0, seal.edit()).unwrap();
        let saved =
            pdf::Document::from_snapshot(engine, edited.reader_snapshot().unwrap(), None).unwrap();
        let before = doc.render_image(0).unwrap().into_rgb8();
        let after = saved.render_image(0).unwrap().into_rgb8();
        for (x, expected) in [(250., 255i16), (290., 127), (330., 0)] {
            let scale = before.width() as f32 / size.x;
            let row = ((size.y - 421.) * scale) as u32;
            let column = ((x * scale) as u32..((x + 15.) * scale) as u32)
                .find(|&col| before.get_pixel(col, row)[0] < 3)
                .unwrap();
            let red = after.get_pixel(column, row)[0];
            assert!(red <= 3, "black text at {x}: {red}");
            let paper = after.get_pixel(column, row + (13. * scale) as u32);
            assert!(
                (i16::from(paper[1]) - expected).abs() <= 3,
                "white paper at {x}: {paper:?}"
            );
        }
    }

    #[test]
    #[ignore = "requires the PDFium 7350 shared library"]
    fn inserted_seal_survives_save_and_undo_on_rotated_page() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("seal.png");
        RgbaImage::from_pixel(100, 50, Rgba([210, 0, 0, 255]))
            .save(&path)
            .unwrap();
        let mut fixture = engine.create_new_pdf().unwrap();
        for _ in 0..2 {
            fixture
                .pages_mut()
                .create_page_at_end(PdfPagePaperSize::a4())
                .unwrap();
        }
        fixture
            .pages()
            .get(1)
            .unwrap()
            .set_rotation(PdfPageRenderRotation::Degrees90);
        let doc =
            pdf::Document::from_snapshot(engine, fixture.save_to_bytes().unwrap(), None).unwrap();
        let size = doc.reader_page_sizes()[1];
        let mut seal = InsertSeal::new(
            &Context::default(),
            &path,
            1,
            size,
            Orientation::Right,
            false,
        )
        .unwrap();
        seal.place(seal.points * egui::vec2(0.25, -0.25));
        let (edited, mut undo) = doc.edited(engine, None, 1, seal.edit()).unwrap();
        let saved =
            pdf::Document::from_snapshot(engine, edited.reader_snapshot().unwrap(), None).unwrap();
        let sample = |d: &pdf::Document, page| {
            let image = d.render_image(page).unwrap().into_rgba8();
            image.get_pixel(image.width() / 4, image.height() / 4)[1]
        };
        assert!(sample(&saved, 1) < 20);
        assert!(InsertSeal::has_seals(&edited.reader_snapshot().unwrap()));
        let (mut again, background) = InsertSeal::reopen(
            &Context::default(),
            &saved,
            None,
            1,
            size,
            Orientation::Original,
            -size * 0.25,
        )
        .unwrap()
        .unwrap();
        assert!(!again.changed());
        assert_eq!(
            sample(
                &pdf::Document::from_snapshot(engine, background, None).unwrap(),
                1
            ),
            255
        );
        again.stamp.opacity = 40;
        assert!(again.changed());
        let (faded, _) = saved.edited(engine, None, 1, again.edit()).unwrap();
        assert!(sample(&faded, 1).abs_diff(153) < 3);
        let (mut again, _) = InsertSeal::reopen(
            &Context::default(),
            &faded,
            None,
            1,
            size,
            Orientation::Original,
            -size * 0.25,
        )
        .unwrap()
        .unwrap();
        assert_eq!(again.stamp.opacity, 40);
        assert!(!again.changed());
        again.stamp.opacity = 100;
        again.angle = 35;
        again.width = 27.;
        again.place(Vec2::ZERO);
        let (moved, mut previous) = faded.edited(engine, None, 1, again.edit()).unwrap();
        assert_eq!(sample(&moved, 1), 255);
        let (restored, _) = InsertSeal::reopen(
            &Context::default(),
            &moved,
            None,
            1,
            size,
            Orientation::Original,
            Vec2::ZERO,
        )
        .unwrap()
        .unwrap();
        assert_eq!(restored.angle, 35);
        assert!((restored.width - 27.).abs() < 0.01);
        assert_eq!(restored.stamp.opacity, 100);
        assert!(sample(&previous.restore(engine, None).unwrap(), 1).abs_diff(153) < 3);
        assert_eq!(sample(&saved, 0), 255);
        assert_eq!(sample(&undo.restore(engine, None).unwrap(), 1), 255);
    }
}
