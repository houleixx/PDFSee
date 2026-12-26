use super::*;
use egui::{pos2, vec2, CursorIcon, Pos2, Sense, Stroke, StrokeKind};

const UV: Rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.));

#[derive(Clone, Copy)]
struct Drag {
    layer: usize,
    start: Pos2,
    paper: Rect,
    spread: f32,
    corner: Option<Vec2>,
    width: u8,
    grabbed: bool,
    offset: Vec2,
}

fn corners(rect: Rect) -> [Pos2; 4] {
    [
        rect.left_top(),
        rect.right_top(),
        rect.left_bottom(),
        rect.right_bottom(),
    ]
}

impl Layer {
    pub(super) fn image(&self) -> Option<&RgbaImage> {
        match &self.picture.as_ref()?.stamp.ink {
            Ink::Image(img) => Some(img),
            _ => None,
        }
    }

    fn paint<'a>(
        &'a mut self,
        ui: &Ui,
        rect: Rect,
        uv: Rect,
        slot: usize,
        under: &mut Vec<Surface<'a>>,
    ) {
        let Some(Picture {
            stamp: Stamp {
                ink: Ink::Image(image),
                ..
            },
            ..
        }) = &self.picture
        else {
            return;
        };
        let extent = self.seal.extent(image);
        let size = vec2(image.width() as f32, image.height() as f32);
        let scale = rect.size() / (extent.size() * uv.size());
        let offset = extent.min.to_vec2() + extent.size() * uv.min.to_vec2();
        let rot = egui::emath::Rot2::from_angle(f32::from(self.seal.rotation).to_radians());
        let quad = Quad {
            origin: rect.min + (rot * (-size * 0.5) - offset) * scale,
            right: (rot * vec2(size.x, 0.)) * scale,
            down: (rot * vec2(0., size.y)) * scale,
        };
        // Slot zero holds the single-page preview. Each visible sheet has
        // its own paper and needs a separate, bounded blend cache.
        if self.textures.len() <= slot {
            self.textures.resize_with(slot + 1, || None);
        }
        let blend = Blend::update(
            &mut self.textures[slot],
            ui.ctx(),
            image,
            quad,
            self.seal.clear_white,
            under,
            slot != 0,
        );
        let tint = Color32::WHITE.gamma_multiply(self.seal.opacity as f32 / 100.);
        if self.seal.rotation == 0 {
            ui.painter().image(blend.texture.id(), rect, uv, tint);
        } else {
            let mut mesh = egui::Mesh::with_texture(blend.texture.id());
            mesh.add_rect_with_uv(UV, UV, tint);
            for vertex in &mut mesh.vertices {
                vertex.pos = quad.at(vertex.uv.x, vertex.uv.y);
            }
            ui.painter().with_clip_rect(rect).add(mesh);
        }
        under.push(blend.surface(rect, self.seal.opacity));
    }

    fn paint_slice<'a>(
        &'a mut self,
        ui: &Ui,
        rect: Rect,
        part: usize,
        count: usize,
        slot: usize,
        under: &mut Vec<Surface<'a>>,
    ) {
        let Some(image) = self.image() else { return };
        // Match Seal::slice, including uneven image widths and rotation.
        let width = self.seal.extent(image).width().round() as usize;
        if count < 2 || count > width || part >= count {
            return;
        }
        let edge = |i: usize| (i * width / count) as f32 / width as f32;
        self.paint(
            ui,
            rect,
            Rect::from_min_max(pos2(edge(part), 0.), pos2(edge(part + 1), 1.)),
            slot,
            under,
        );
    }

    fn bounds(&self, paper: Rect, size: Vec2, count: usize) -> Option<Rect> {
        let stamp = self.seal.dimensions(self.image()?, count);
        let scale = paper.height() / size.y;
        Some(Rect::from_center_size(
            paper.center() + self.seal.center(stamp, size) * scale,
            stamp * scale,
        ))
    }

    fn stack_bounds(&self, paper: Rect, size: Vec2, count: usize, spread: f32) -> Option<Rect> {
        let back = self.bounds(paper, size, count)?;
        let front = back.translate(vec2(if self.seal.right { -spread } else { spread }, 0.));
        Some(back.union(front))
    }
}

// Sheet zero is the front sheet, not an empty cover. The last sheet is
// positioned at paper; show at most 24 evenly sampled pages for large groups.
fn stack_sheet(paper: Rect, right: bool, spread: f32, i: usize, sheets: usize) -> Rect {
    let offset = spread * (1. - i as f32 / (sheets - 1) as f32);
    paper.translate(vec2(if right { -offset } else { offset }, 0.))
}

impl SealLayout {
    fn manipulate(
        &mut self,
        ui: &Ui,
        size: Vec2,
        parts: usize,
        geometry: impl Fn(&Self) -> (Rect, f32),
    ) {
        self.manipulate_with_sheets(ui, size, parts, 1, geometry);
    }

    fn manipulate_with_sheets(
        &mut self,
        ui: &Ui,
        size: Vec2,
        parts: usize,
        stack_count: usize,
        geometry: impl Fn(&Self) -> (Rect, f32),
    ) {
        let (paper, spread) = geometry(self);
        let stack = parts == 1;
        let bounds = |i: usize| {
            if stack_count > 1 {
                self.layers[i].stack_bounds(paper, size, stack_count, spread)
            } else {
                self.layers[i].bounds(paper, size, parts)
            }
        };
        let Some(selected) = bounds(self.selected) else {
            return;
        };
        let front = paper.translate(vec2(
            if self.current().seal.right {
                -spread
            } else {
                spread
            },
            0.,
        ));
        let response = ui.interact(
            paper.union(front).expand(7.),
            ui.id().with(("seal-canvas", stack)),
            Sense::click_and_drag(),
        );
        let key = response.id.with("drag");
        let handle = |p: Pos2| {
            corners(selected)
                .into_iter()
                .find(|c| stack && c.distance(p) <= 7.)
        };
        let hit = |p: Pos2| {
            // Give thin slices a wider target, but prefer a direct hit.
            let find = |padding| {
                (0..self.layers.len())
                    .rev()
                    .find(|&i| bounds(i).is_some_and(|r| r.expand(padding).contains(p)))
            };
            if stack {
                find(0.)
            } else {
                find(0.).or_else(|| find(5.))
            }
        };
        if let Some(p) = response.hover_pos() {
            let cursor = if let Some(c) = handle(p) {
                if (c.x - selected.center().x) * (c.y - selected.center().y) > 0. {
                    CursorIcon::ResizeNwSe
                } else {
                    CursorIcon::ResizeNeSw
                }
            } else if hit(p).is_some() {
                CursorIcon::Grab
            } else {
                CursorIcon::Crosshair
            };
            ui.ctx().set_cursor_icon(cursor);
        }
        // Fast drags can begin and end before egui promotes a click to a drag.
        // Capture the press while it still has its original canvas coordinates.
        let (press, release, pointer, down) = ui.input(|i| {
            let event = |down: bool| {
                i.events.iter().rev().find_map(|e| match e {
                    egui::Event::PointerButton {
                        button: egui::PointerButton::Primary,
                        pressed,
                        pos,
                        ..
                    } if *pressed == down => Some(*pos),
                    _ => None,
                })
            };
            (
                event(true),
                event(false),
                i.pointer.interact_pos(),
                i.pointer.primary_down(),
            )
        });
        if press.is_some() {
            ui.data_mut(|d| d.remove::<Drag>(key));
        }
        if let Some(start) = press.filter(|p| {
            ui.is_enabled()
                && response.interact_rect.contains(*p)
                && ui.ctx().layer_id_at(*p) == Some(ui.layer_id())
        }) {
            let corner = handle(start).map(|c| c - selected.center());
            let index = if corner.is_some() {
                Some(self.selected)
            } else {
                hit(start)
            };
            let layer = index.unwrap_or(self.selected);
            // Manipulation uses the logical full-seal rectangle. Translate the
            // grab point from the visible slices' union without changing the
            // existing inset/position calculation or introducing a grab jump.
            let rect = self.layers[layer].bounds(paper, size, parts).unwrap();
            let drag = Drag {
                layer,
                start,
                paper,
                spread,
                corner,
                width: self.layers[layer].seal.width,
                grabbed: index.is_some(),
                offset: if index.is_some() {
                    start - rect.center()
                } else {
                    Vec2::ZERO
                },
            };
            self.selected = layer;
            ui.ctx().request_repaint();
            ui.data_mut(|d| d.insert_temp(key, drag));
        }
        let Some(drag) = ui.data_mut(|d| {
            let drag = d.get_temp::<Drag>(key);
            if !down || release.is_some() {
                d.remove::<Drag>(key);
            }
            drag
        }) else {
            return;
        };
        if drag.layer != self.selected || !ui.is_enabled() {
            return;
        }
        let Some(p) = release.or(pointer.filter(|_| down)) else {
            return;
        };
        if p.distance(drag.start) < 1. && (release.is_none() || drag.grabbed) {
            return;
        }
        let layer = self.current();
        let Some(image) = layer.image() else { return };
        let mut seal = layer.seal;
        if let Some(corner) = drag.corner {
            let ratio = 1. + (p - drag.start).dot(corner) / corner.length_sq().max(0.01);
            seal.width = (drag.width as f32 * ratio).round().clamp(10., 80.) as u8;
        } else {
            // Auto-fit changes scale and centering. Solve the new paper
            // bounds before painting, always starting from the press frame.
            let dimensions = seal.dimensions(image, parts);
            let drag_limit = layer.drag_limit_mm.unwrap_or(MAX_SPREAD_MM);
            let (mut paper, mut spread) = (drag.paper, drag.spread);
            for _ in 0..10 {
                let scale = paper.height() / size.y;
                let stamp = dimensions * scale;
                let center = p - drag.offset;
                let right = seal.right;
                seal.place(center, paper, stamp.y);
                if drag.grabbed && (stack || self.arrangement == Arrangement::Free) {
                    // A wide stack can extend past the midpoint of the back sheet.
                    // Keep the original edge while dragging across exposed sheets.
                    if stack || self.layers.len() > 1 || self.manual_spread_mm.is_some() {
                        seal.right = right;
                    }
                    let distance = if seal.right {
                        paper.right() - center.x
                    } else {
                        center.x - paper.left()
                    };
                    let tilt = Seal { inset: 0, ..seal }.margin(size.y - stamp.y / scale);
                    let mm = ((distance - stamp.x * 0.5) / scale - tilt) / POINTS_PER_MM;
                    let visible =
                        ((paper.width() + spread - stamp.x) / scale - tilt) / POINTS_PER_MM;
                    let limit = drag_limit.min(visible.floor() as u8);
                    seal.inset = (mm.round() as u8).min(limit);
                }

                if !stack || !drag.grabbed || self.manual_spread_mm.is_some() {
                    break;
                }
                self.layers[self.selected].seal = seal;
                let next = geometry(self);
                if next == (paper, spread) {
                    break;
                }
                (paper, spread) = next;
            }
            if down {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            }
        }
        self.update(seal);
        ui.ctx().request_repaint();
    }

    // The entire stamp must lie inside the exposed strip.
    pub(super) fn spread(&self) -> f32 {
        if let Some(mm) = self.manual_spread_mm {
            return f32::from(mm) * POINTS_PER_MM;
        }
        self.layers
            .iter()
            .map(|layer| self.footprint_mm(layer, layer.seal) + f32::from(layer.seal.inset))
            .fold(0., f32::max)
            * POINTS_PER_MM
    }

    fn stack_spread(&self, count: usize, size: Vec2) -> f32 {
        let sheets = count.min(24);
        let mut step = self.spread() / sheets as f32;
        // Every exposed sheet must have room for its own slice (including
        // inset and diagonal displacement), even when the spread is locked.
        for layer in &self.layers {
            if let Some(image) = layer.image() {
                let slice = layer.seal.dimensions(image, count);
                step = step.max(slice.x + layer.seal.margin(size.y - slice.y));
            }
        }
        step * (sheets - 1) as f32
    }

    fn spread_controls(&mut self, ui: &mut Ui, palette: &workspace::Palette) {
        let mut automatic = self.manual_spread_mm.is_none();
        let minimum = self.minimum_spread();
        let mut mm = self.manual_spread_mm.unwrap_or_else(|| {
            ((self.spread() / POINTS_PER_MM - 0.0001).ceil() as u16).max(minimum)
        });
        let initial = mm;
        let width = ui.available_width().min(340.);
        ui.allocate_ui_with_layout(
            vec2(width, 24.),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 6.;
                ui.label(tr("Spread", "展开宽度")).on_hover_text(tr(
                    "Sheets expand as needed to show every slice. Narrowing the spread may reduce seal insets.",
                    "叠页间距会自动扩展以显示每页切片。缩小展开宽度时，超出区域的印章会自动减小内缩。",
                ));
                ui.spacing_mut().slider_width =
                    (ui.available_width() - STYLE_VALUE_WIDTH - 72.).max(30.);
                slider_with_value(
                    ui,
                    &mut mm,
                    minimum
                        ..=u16::from(MAX_SPREAD_MM)
                            .max(initial)
                            .max(minimum.saturating_add(1)),
                    " mm",
                    palette,
                );
                if mm != initial {
                    automatic = false;
                }
                workspace::form_checkbox(ui, &mut automatic, tr("Auto", "自动"));
            },
        );
        self.manual_spread_mm = (!automatic).then_some(mm);
        self.constrain_spread();
    }

    fn stack(
        &mut self,
        ui: &Ui,
        preview: &Preview,
        rect: Rect,
        doc: &pdf::Document<'_>,
        pages: &[u16],
        spread: f32,
    ) {
        let count = pages.len();
        let palette = workspace::Palette::new(ui.ctx());
        let right = self.current().seal.right;
        let front = rect.translate(vec2(if right { -spread } else { spread }, 0.));
        // The exposed strips represent the group. Limit fine lines on large documents.
        let sheets = count.min(24);
        self.sheets
            .retain(|page, _| pages.binary_search(page).is_ok());
        let mut loaded = false;
        let outer = rect.union(front);
        ui.painter().add(
            egui::Shadow {
                offset: [0, 3],
                blur: 12,
                spread: 0,
                color: Color32::from_black_alpha(35),
            }
            .as_shape(outer, 0),
        );
        for i in (0..sheets).rev() {
            let sheet = stack_sheet(rect, right, spread, i, sheets);
            let sample = i * (count - 1) / (sheets - 1);
            let part = if right { sample } else { count - 1 - sample };
            let page = pages[part];
            // Rasterize at most one new sheet per frame, keeping the canvas responsive.
            if i != 0 && !loaded && !self.sheets.contains_key(&page) {
                let thumbnail = doc.thumbnail(page).ok().and_then(|image| {
                    let pixels = RgbaImage::from_raw(
                        image.size[0] as u32,
                        image.size[1] as u32,
                        image.pixels,
                    )?;
                    Some((page_texture(ui.ctx(), pixels.clone()), pixels))
                });
                self.sheets.insert(page, thumbnail);
                loaded = true;
                ui.ctx().request_repaint();
            }
            let mut under = Vec::new();
            if i == 0 {
                under.push(Surface::paper(&preview.texture, &preview.image, sheet));
                ui.painter()
                    .image(preview.texture.id(), sheet, UV, Color32::WHITE);
            } else if let Some(Some((tex, pixels))) = self.sheets.get(&page) {
                under.push(Surface::paper(tex, pixels, sheet));
                ui.painter().image(tex.id(), sheet, UV, Color32::WHITE);
            } else {
                ui.painter().rect_filled(sheet, 0, Color32::WHITE);
            }
            ui.painter().rect_stroke(
                sheet,
                0,
                Stroke::new(0.8, Color32::from_gray(196)),
                StrokeKind::Inside,
            );
            // Paint the exact per-page slice before the next sheet is drawn,
            // including the front sheet. The old full-image overlay covered
            // only the N-1 exposed strips and made one page look unstamped.
            for layer in &mut self.layers {
                if let Some(bounds) = layer.bounds(sheet, preview.size, count) {
                    layer.paint_slice(ui, bounds, part, count, i + 1, &mut under);
                }
            }
        }
        if let Some(bounds) = self
            .current()
            .stack_bounds(rect, preview.size, count, spread)
        {
            let stroke = Stroke::new(1., palette.primary);
            ui.painter()
                .rect_stroke(bounds, 1, stroke, StrokeKind::Outside);
            for c in corners(bounds) {
                ui.painter().rect(
                    Rect::from_center_size(c, Vec2::splat(7.)),
                    2,
                    Color32::WHITE,
                    stroke,
                    StrokeKind::Inside,
                );
            }
        }
    }

    fn single(
        &mut self,
        ui: &Ui,
        preview: &Preview,
        rect: Rect,
        index: Option<usize>,
        total: usize,
    ) {
        ui.painter()
            .image(preview.texture.id(), rect, UV, Color32::WHITE);
        let Some(index) = index else { return };
        let (part, count) = self.current().seal.part(index, total);
        self.manipulate(ui, preview.size, count, |_| (rect, 0.));
        let mut under = vec![Surface::paper(&preview.texture, &preview.image, rect)];
        for layer in &mut self.layers {
            let Some(bounds) = layer.bounds(rect, preview.size, count) else {
                continue;
            };
            layer.paint_slice(ui, bounds, part, count, 0, &mut under);
        }
    }

    pub(in crate::watermark) fn preview(
        &mut self,
        ui: &mut Ui,
        doc: &pdf::Document<'_>,
        pages: &[u16],
        page: &mut u16,
        cache: &mut Option<Preview>,
        max_height: f32,
    ) {
        let palette = workspace::Palette::new(ui.ctx());
        workspace::segments(
            ui,
            &mut self.stacked,
            &[
                (true, tr("Stack", "叠页预览")),
                (false, tr("Single page", "单页检查")),
            ],
            vec2(ui.available_width().min(224.), 28.),
        );
        ui.add_space(7.);
        let stack = self.stacked && pages.len() >= 2;
        let seal = self.current().seal;
        if stack && !pages.contains(page) {
            *page = pages[0];
        }
        let index = pages.binary_search(page).ok();
        for layer in &mut self.layers {
            layer.seal = layer.seal.on_page(index.unwrap_or(0), pages.len());
        }
        let (part, count) = index.map(|i| seal.part(i, pages.len())).unwrap_or((0, 1));
        let start = index.unwrap_or(0) - part;
        let front = if stack {
            pages[if seal.right { start } else { start + count - 1 }]
        } else {
            *page
        };
        if cache.as_ref().is_none_or(|p| p.page != front) {
            *cache = doc
                .page_size(front)
                .and_then(|(w, h)| {
                    let image = doc.render_watermark_preview(front)?;
                    Ok(Preview {
                        page: front,
                        texture: page_texture(ui.ctx(), image.clone()),
                        image,
                        size: vec2(w as f32, h as f32),
                        drag_image: None,
                        marked: None,
                    })
                })
                .ok();
        }
        let Some(preview) = cache else {
            ui.label(tr("Preview unavailable.", "无法显示预览。"));
            return;
        };
        let top = ui.cursor().top();
        if stack {
            self.spread_controls(ui, &palette);
            ui.add_space(4.);
        }
        let height = (max_height - 66. - (ui.cursor().top() - top)).max(100.);
        let (canvas, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let geometry = |layout: &Self| {
            let spread = if stack {
                layout.stack_spread(count, preview.size)
            } else {
                0.
            };
            let right = layout.current().seal.right;
            let scale = ((canvas.width() - 16.).max(1.) / (preview.size.x + spread))
                .min((height - 12.) / preview.size.y);
            let pixels = spread * scale;
            let rect = Rect::from_center_size(
                canvas.center() + vec2(if right { pixels } else { -pixels } / 2., 0.),
                preview.size * scale,
            );
            (rect, pixels)
        };
        let mut clipped = ui.new_child(egui::UiBuilder::new().max_rect(canvas));
        clipped.shrink_clip_rect(canvas);
        if stack {
            self.manipulate_with_sheets(&clipped, preview.size, 1, count, geometry);
            // Paint the updated sheets and the seal in the same frame.
            let (rect, pixels) = geometry(self);
            self.stack(
                &clipped,
                preview,
                rect,
                doc,
                &pages[start..start + count],
                pixels,
            );
        } else {
            self.single(&clipped, preview, geometry(self).0, index, pages.len());
        }
        ui.add_space(3.);
        let hint = if pages.is_empty() {
            tr("Select at least two pages", "请选择至少两页")
        } else if self.stamp().is_none() {
            tr("Choose a seal image", "选择图片后预览印章")
        } else if stack {
            tr(
                "Drag to move · Resize at corners",
                "拖动印章定位，拖动四角缩放",
            )
        } else {
            tr("Check page slices", "检查每页的印章切片")
        };
        ui.colored_label(palette.secondary_label, egui::RichText::new(hint).size(12.));
        let (prev, next, label) = if stack {
            let label = if chinese_ui() {
                format!(
                    "第 {}–{} 张 · 共 {} 张",
                    start + 1,
                    start + count,
                    pages.len()
                )
            } else {
                format!("{}–{} / {}", start + 1, start + count, pages.len())
            };
            (
                start.checked_sub(1).map(|i| pages[i]),
                pages.get(start + count).copied(),
                label,
            )
        } else {
            (
                page.checked_sub(1),
                (*page + 1 < doc.page_count()).then_some(*page + 1),
                format!("{} / {}", *page + 1, doc.page_count()),
            )
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let width = (ui.available_width() - 64.).clamp(64., 154.);
            ui.add_space(((ui.available_width() - width - 64.) / 2.).max(0.));
            if page_button(ui, &palette, false, prev.is_some()) {
                *page = prev.unwrap();
            }
            ui.add_sized([width, 28.], egui::Label::new(label).truncate());
            if page_button(ui, &palette, true, next.is_some()) {
                *page = next.unwrap();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stack_paints_each_selected_page_slice_including_front_sheet() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stack.pdf");
        let mut fixture = engine.create_new_pdf().unwrap();
        for _ in 0..25 {
            fixture
                .pages_mut()
                .create_page_at_end(PdfPagePaperSize::a4())
                .unwrap();
        }
        fixture.save_to_file(&path).unwrap();
        let doc = pdf::Document::open(engine, &path, None).unwrap();
        let (w, h) = doc.page_size(0).unwrap();
        let size = vec2(w as f32, h as f32);
        let ctx = Context::default();
        let image = doc.render_watermark_preview(0).unwrap();
        let preview = Preview {
            page: 0,
            texture: page_texture(&ctx, image.clone()),
            image,
            size,
            drag_image: None,
            marked: None,
        };
        let scale = 0.4;
        let paper = Rect::from_min_size(pos2(600., 70.), size * scale);
        for count in [2usize, 3, 5, 25] {
            let pages: Vec<u16> = (0..count as u16).collect();
            for (right, inset, manual, rotation) in [
                (true, 0, None, 0),
                (false, 0, None, 0),
                (true, 12, Some(100), 0),
                (false, 12, Some(100), 17),
            ] {
                let mut layout = SealLayout::default();
                layout.import(
                    Picture {
                        filename: "stamp.png".into(),
                        stamp: Stamp::from_image(
                            DynamicImage::ImageRgba8(RgbaImage::from_pixel(
                                97,
                                91,
                                Rgba([220, 12, 20, 255]),
                            )),
                            40,
                            100,
                        ),
                        thumbnail: None,
                    },
                    false,
                );
                layout.update(Seal {
                    right,
                    inset,
                    rotation,
                    ..Default::default()
                });
                layout.manual_spread_mm = manual;
                let spread = layout.stack_spread(count, size) * scale;
                let sheets = count.min(24);
                // The three-page regression must also preserve the paper behind
                // each slice. Use different backgrounds to detect shared textures.
                if count == 3 && rotation == 0 {
                    for page in 0..3 {
                        let gray = [0, 128, 64][page as usize];
                        let pixels = RgbaImage::from_pixel(10, 10, Rgba([gray, gray, gray, 255]));
                        layout
                            .sheets
                            .insert(page, Some((page_texture(&ctx, pixels.clone()), pixels)));
                    }
                }
                let output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600., 900.))),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            layout.stack(ui, &preview, paper, &doc, &pages, spread);
                        });
                    },
                );
                let layer = layout.current();
                let ids: Vec<_> = layer
                    .textures
                    .iter()
                    .flatten()
                    .map(|b| b.texture.id())
                    .collect();
                let meshes: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Mesh(m) if ids.contains(&m.texture_id) => {
                            Some((m, s.clip_rect))
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(meshes.len(), sheets, "count={count} right={right}");
                let width = layer.seal.extent(layer.image().unwrap()).width().round() as usize;
                for (i, (mesh, clip)) in (0..sheets).rev().zip(meshes) {
                    let sheet = stack_sheet(paper, right, spread, i, sheets);
                    let sample = i * (count - 1) / (sheets - 1);
                    let part = if right { sample } else { count - 1 - sample };
                    if count == 3 && rotation == 0 {
                        let paper_gray = if i == 0 { 255 } else { [0, 128, 64][part] };
                        let (_, delta) = output
                            .textures_delta
                            .set
                            .iter()
                            .find(|(id, _)| *id == mesh.texture_id)
                            .unwrap();
                        let egui::ImageData::Color(image) = &delta.image else {
                            panic!("expected a color seal texture")
                        };
                        let center = (part * width / count + (part + 1) * width / count) / 2;
                        let pixel = image[(center, image.height() / 2)];
                        assert_eq!(
                            pixel.r(),
                            multiply(220, paper_gray),
                            "sheet {i}, part {part}"
                        );
                    }
                    let bounds = layer.bounds(sheet, size, count).unwrap();
                    // No later sheet obscures any portion of this slice.
                    if i > 0 {
                        let nearer = stack_sheet(paper, right, spread, i - 1, sheets);
                        if right {
                            assert!(bounds.left() >= nearer.right() - 0.01);
                        } else {
                            assert!(bounds.right() <= nearer.left() + 0.01);
                        }
                    }
                    assert!(sheet.expand(0.01).contains_rect(bounds));
                    if rotation == 0 {
                        let min_u = mesh
                            .vertices
                            .iter()
                            .map(|v| v.uv.x)
                            .fold(f32::INFINITY, f32::min);
                        let max_u = mesh
                            .vertices
                            .iter()
                            .map(|v| v.uv.x)
                            .fold(f32::NEG_INFINITY, f32::max);
                        assert!(
                            (min_u - (part * width / count) as f32 / width as f32).abs() < 0.0001
                        );
                        assert!(
                            (max_u - ((part + 1) * width / count) as f32 / width as f32).abs()
                                < 0.0001
                        );
                        assert!(mesh
                            .vertices
                            .iter()
                            .all(|v| bounds.expand(0.01).contains(v.pos)));
                    } else {
                        assert!(bounds.expand(0.01).contains_rect(clip));
                        assert!(clip.expand(0.01).contains_rect(bounds));
                    }
                }
            }
        }
    }

    #[test]
    fn dragging_a_visible_stack_slice_keeps_its_position_and_changes_inset() {
        for right in [false, true] {
            let ctx = Context::default();
            let mut layout = SealLayout::default();
            layout.import(
                Picture {
                    filename: "stamp.png".into(),
                    stamp: Stamp::from_image(
                        DynamicImage::ImageRgba8(RgbaImage::from_pixel(
                            97,
                            91,
                            Rgba([220, 12, 20, 255]),
                        )),
                        40,
                        100,
                    ),
                    thumbnail: None,
                },
                false,
            );
            layout.update(Seal {
                right,
                ..Default::default()
            });
            layout.manual_spread_mm = Some(100);
            let size = vec2(210., 297.) * POINTS_PER_MM;
            let paper = Rect::from_min_size(pos2(300., 50.), size * 0.5);
            let geometry = |layout: &SealLayout| (paper, layout.stack_spread(3, size) * 0.5);
            let frame = |layout: &mut SealLayout, events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 900.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            layout.manipulate_with_sheets(ui, size, 1, 3, geometry);
                        });
                    },
                )
            };
            frame(&mut layout, vec![]);
            let front = stack_sheet(paper, right, geometry(&layout).1, 0, 3);
            let start = layout.current().bounds(front, size, 3).unwrap().center();
            let end = start + vec2(if right { -1. } else { 1. } * 10. * POINTS_PER_MM * 0.5, 0.);
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: Default::default(),
            };
            frame(
                &mut layout,
                vec![egui::Event::PointerMoved(start), button(start, true)],
            );
            assert_eq!(layout.current().seal.inset, 0);
            frame(&mut layout, vec![egui::Event::PointerMoved(end)]);
            frame(&mut layout, vec![button(end, false)]);
            assert_eq!(
                (
                    layout.current().seal.right,
                    layout.current().seal.position,
                    layout.current().seal.inset
                ),
                (right, 50, 10)
            );
        }
    }

    #[test]
    fn small_seal_groups_export_every_page_without_touching_source() {
        let engine = pdf::test_engine();
        let dir = tempfile::tempdir().unwrap();
        for (count, grouped, group, right) in [
            (2, false, 5, true),
            (3, false, 5, true),
            (3, false, 5, false),
            (3, true, 2, false),
            (7, true, 3, true),
        ] {
            let path = dir
                .path()
                .join(format!("input-{count}-{grouped}-{right}.pdf"));
            let output = dir
                .path()
                .join(format!("output-{count}-{grouped}-{right}.pdf"));
            let mut fixture = engine.create_new_pdf().unwrap();
            for _ in 0..count {
                fixture
                    .pages_mut()
                    .create_page_at_end(PdfPagePaperSize::a4())
                    .unwrap();
            }
            fixture.save_to_file(&path).unwrap();
            let source = std::fs::read(&path).unwrap();
            let input = pdf::Document::open(engine, &path, None).unwrap();
            let mut form = Form::seal();
            let layout = form.seal.as_mut().unwrap();
            layout.import(
                Picture {
                    filename: "stamp.png".into(),
                    stamp: Stamp::from_image(
                        DynamicImage::ImageRgba8(RgbaImage::from_pixel(
                            97,
                            91,
                            Rgba([220, 12, 20, 255]),
                        )),
                        40,
                        100,
                    ),
                    thumbnail: None,
                },
                false,
            );
            layout.update(Seal {
                right,
                grouped,
                group,
                ..Default::default()
            });
            if count == 3 {
                // Exercise the complete form on a real three-page file, including
                // the front page and both asynchronously populated sheet textures.
                let ctx = Context::default();
                crate::localization::install_fonts(&ctx);
                workspace::install_styles(&ctx);
                form.opening = false;
                let sizes = input.reader_page_sizes();
                let draw = |form: &mut Form| {
                    ctx.run(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1080., 900.))),
                            ..Default::default()
                        },
                        |ctx| {
                            egui::CentralPanel::default().show(ctx, |ui| {
                                form.show(ui, &input, 0, &sizes);
                            });
                        },
                    )
                };
                draw(&mut form);
                draw(&mut form);
                let output = draw(&mut form);
                let layout = form.seal.as_ref().unwrap();
                assert_eq!(
                    form.preview.as_ref().unwrap().page,
                    if right { 0 } else { 2 }
                );
                assert_eq!(layout.sheets.values().flatten().count(), 2);
                let textures = &layout.current().textures;
                let mut ranges = Vec::new();
                for slot in 1..=3 {
                    let id = textures[slot].as_ref().unwrap().texture.id();
                    let bounds = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Mesh(m) if m.texture_id == id => {
                                Some(m.calc_bounds().intersect(shape.clip_rect))
                            }
                            _ => None,
                        })
                        .expect("missing page slice");
                    assert!(bounds.is_positive());
                    ranges.push(bounds);
                }
                assert!(ranges.windows(2).all(|pair| if right {
                    pair[0].right() <= pair[1].left() + 0.01
                } else {
                    pair[1].right() <= pair[0].left() + 0.01
                }));
                form.seal.as_mut().unwrap().stacked = false;
                for page in 0..3 {
                    form.page = page;
                    let output = draw(&mut form);
                    assert_eq!(form.preview.as_ref().unwrap().page, page);
                    let id = form.seal.as_ref().unwrap().current().textures[0]
                        .as_ref()
                        .unwrap()
                        .texture
                        .id();
                    assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Mesh(m) if m.texture_id == id && m.calc_bounds().intersect(s.clip_rect).is_positive())));
                }
            }
            let pages = form.pages(0, input.page_count()).unwrap();
            assert_eq!(pages.len(), count);
            let staged =
                pdf::Document::from_snapshot(engine, input.watermark_snapshot().unwrap(), None)
                    .unwrap();
            staged
                .apply_copy_plan(
                    &form.copy_plan().unwrap(),
                    &pages,
                    &crate::background::Progress::default(),
                )
                .unwrap();
            staged.save_edited_copy(&path, &output).unwrap();
            let saved = pdf::Document::open(engine, &output, None).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), source);
            assert_eq!(saved.page_count() as usize, count);
            let mut red = Vec::new();
            for page in pages {
                let actual = saved.render_watermark_preview(page).unwrap();
                red.push(
                    actual
                        .pixels()
                        .filter(|p| p[0] > 150 && p[1] < 100 && p[2] < 100)
                        .count(),
                );
            }
            assert!(red.iter().all(|&n| n > 100), "{count} pages: {red:?}");
        }
    }

    #[test]
    fn spread_slider_locks_sheet_spacing_until_auto_is_restored() {
        let ctx = Context::default();
        let mut layout = SealLayout::default();
        layout.import(
            Picture {
                filename: "stamp".into(),
                stamp: Stamp::from_image(
                    DynamicImage::ImageRgba8(RgbaImage::from_pixel(
                        96,
                        96,
                        Rgba([200, 10, 20, 255]),
                    )),
                    40,
                    100,
                ),
                thumbnail: None,
            },
            false,
        );
        assert!((layout.spread() / POINTS_PER_MM - 40.).abs() < 0.01);
        let frame = |layout: &mut SealLayout, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(260., 120.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.vertical_centered(|ui| {
                            layout.spread_controls(ui, &workspace::Palette::new(ctx))
                        });
                    });
                },
            )
        };
        frame(&mut layout, vec![]);
        let view = frame(&mut layout, vec![]);
        let track = view
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.rect.height() == 4. && r.rect.width() > 40. => {
                    Some(r.rect)
                }
                _ => None,
            })
            .unwrap();
        let auto = view
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == tr("Auto", "自动") => {
                    Some(t.visual_bounding_rect())
                }
                _ => None,
            })
            .unwrap();
        assert!(auto.right() <= 260.);
        let click = |layout: &mut SealLayout, pos| {
            for pressed in [true, false] {
                frame(
                    layout,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            pressed,
                            button: egui::PointerButton::Primary,
                            modifiers: Default::default(),
                        },
                    ],
                );
            }
        };
        click(&mut layout, track.center());
        let locked = layout.spread();
        assert!(locked > 90. * POINTS_PER_MM);
        layout.update(Seal {
            width: 75,
            rotation: 30,
            ..layout.current().seal
        });
        assert_eq!(layout.spread(), locked);
        click(&mut layout, auto.center());
        assert!(layout.manual_spread_mm.is_none());
        assert_ne!(layout.spread(), locked);
        assert!(layout.spread() >= 75. * POINTS_PER_MM);
    }

    #[test]
    fn manual_spread_contains_all_three_seals_after_drag_resize_and_rotation() {
        for right in [false, true] {
            let mut layout = SealLayout::default();
            layout.stack_height = 297. * POINTS_PER_MM;
            layout.stack_pages = 8;
            for i in 0..3 {
                layout.import(
                    Picture {
                        filename: "seal.png".into(),
                        stamp: Stamp::from_image(
                            DynamicImage::ImageRgba8(RgbaImage::from_pixel(
                                128,
                                128,
                                Rgba([220, 12, 20, 255]),
                            )),
                            42,
                            100,
                        ),
                        thumbnail: None,
                    },
                    i > 0,
                );
                layout.update(Seal {
                    right,
                    width: 42,
                    inset: [200, 140, 120][i],
                    position: [24, 50, 82][i],
                    ..Default::default()
                });
            }
            layout.manual_spread_mm = Some(105);
            layout.constrain_spread();
            assert!(layout.layers.iter().all(|l| l.seal.inset == 63));
            let size = vec2(210., 297.) * POINTS_PER_MM;
            let paper = Rect::from_min_size(pos2(180., 50.), vec2(210., 297.));
            let strip = Rect::from_min_size(
                pos2(
                    if right {
                        paper.right() - 105.
                    } else {
                        paper.left()
                    },
                    paper.top(),
                ),
                vec2(105., 297.),
            );
            let check = |layout: &SealLayout| {
                assert_eq!(layout.manual_spread_mm, Some(105));
                for layer in &layout.layers {
                    let bounds = layer.bounds(paper, size, 1).unwrap();
                    assert!(
                        strip.expand(0.001).contains_rect(bounds),
                        "{strip:?} {bounds:?}"
                    );
                }
            };
            check(&layout);
            let ctx = Context::default();
            let draw = |layout: &mut SealLayout, events| {
                let _ = ctx.run(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            layout.manipulate(ui, size, 1, |_| (paper, 105.));
                        });
                    },
                );
                check(layout);
            };
            draw(&mut layout, vec![]);
            let start = layout.current().bounds(paper, size, 1).unwrap().center();
            let end = start + vec2(if right { -100. } else { 100. }, 0.);
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: Default::default(),
            };
            draw(&mut layout, vec![button(start, true)]);
            draw(&mut layout, vec![egui::Event::PointerMoved(end)]);
            draw(&mut layout, vec![button(end, false)]);
            assert_eq!(layout.current().seal.inset, 63);
            layout.update(Seal {
                rotation: 45,
                ..layout.current().seal
            });
            check(&layout);
            assert!(layout.current().seal.inset < 63);
            layout.update(Seal {
                width: 80,
                ..layout.current().seal
            });
            check(&layout);
            assert!(layout.current().seal.width < 80);
            layout.arrangement = Arrangement::Diagonal;
            layout.angle = 12;
            layout.reverse = !right;
            layout.update(Seal {
                width: 60,
                rotation: 0,
                position: 90,
                ..layout.current().seal
            });
            check(&layout);
            layout.update(Seal {
                position: 0,
                ..layout.current().seal
            });
            assert!(layout.current().seal.position > 0);
            check(&layout);
            layout.manual_spread_mm = None;
            layout.update(Seal {
                inset: 120,
                ..layout.current().seal
            });
            assert!(layout.spread() / POINTS_PER_MM > 220.);
        }
    }

    #[test]
    fn wide_stack_drags_across_midpoint_and_respects_narrowest_page() {
        for right in [false, true] {
            let ctx = Context::default();
            crate::localization::install_fonts(&ctx);
            workspace::install_styles(&ctx);
            let mut form = Form::seal();
            let layout = form.seal.as_mut().unwrap();
            layout.import(
                Picture {
                    filename: "seal.png".into(),
                    stamp: Stamp::from_image(DynamicImage::new_rgba8(96, 96), 40, 100),
                    thumbnail: None,
                },
                false,
            );
            layout.manual_spread_mm = Some(180);
            layout.update(Seal {
                right,
                ..layout.current().seal
            });
            let size = vec2(210., 297.) * POINTS_PER_MM;
            let sizes = [size, vec2(160.5, 297.) * POINTS_PER_MM];
            let paper = Rect::from_min_size(pos2(560., 40.), vec2(210., 297.));
            let draw = |form: &mut Form, events| {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1040., 800.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.set_width(270.);
                            assert!(form.settings(ui, 0, 2, 3, &sizes).0.is_ok());
                            let layout = form.seal.as_mut().unwrap();
                            layout.manipulate(ui, size, 1, |layout| {
                                (paper, layout.spread() / POINTS_PER_MM)
                            });
                        });
                    },
                );
            };
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: Default::default(),
            };
            draw(&mut form, vec![]);
            let start = form
                .seal
                .as_ref()
                .unwrap()
                .current()
                .bounds(paper, size, 1)
                .unwrap()
                .center();
            draw(
                &mut form,
                vec![egui::Event::PointerMoved(start), button(start, true)],
            );
            for (distance, expected) in [(120., 120), (170., 140), (95., 95)] {
                let end = start + vec2(if right { -distance } else { distance }, 0.);
                draw(&mut form, vec![egui::Event::PointerMoved(end)]);
                draw(&mut form, vec![]);
                let seal = form.seal.as_ref().unwrap().current().seal;
                assert_eq!((seal.right, seal.inset), (right, expected));
            }
            let end = start + vec2(if right { -95. } else { 95. }, 0.);
            draw(&mut form, vec![button(end, false)]);
            assert_eq!(form.seal.as_ref().unwrap().current().seal.inset, 95);
        }
    }

    #[test]
    fn drag_preview_moves_seal_without_jumping_at_grab() {
        let ctx = egui::Context::default();
        let mut layout = SealLayout::default();
        let stamp = Stamp::from_image(DynamicImage::new_rgba8(96, 96), 40, 100);
        layout.import(
            Picture {
                filename: "seal".into(),
                stamp,
                thumbnail: None,
            },
            false,
        );
        let rect = Rect::from_min_size(egui::pos2(20., 20.), egui::vec2(300., 400.));
        let mut frame = |events| {
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        layout.manipulate(ui, rect.size(), 2, |_| (rect, 0.));
                    });
                },
            );
            let seal = layout.current().seal;
            (seal.right, seal.position)
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let start = egui::pos2(300., 250.);
        let end = egui::pos2(50., 250.);
        frame(vec![]);
        frame(vec![egui::Event::PointerMoved(start), button(start, true)]);
        assert_eq!(frame(vec![egui::Event::PointerMoved(end)]), (false, 50));
        assert_eq!(frame(vec![button(end, false)]), (false, 50));
        let top = egui::pos2(290., 30.);
        assert_eq!(
            frame(vec![
                egui::Event::PointerMoved(top),
                button(top, true),
                button(top, false)
            ]),
            (true, 0)
        );
    }

    #[test]
    fn select_drag_resize_and_arrange_independent_seals() {
        let ctx = Context::default();
        let mut layout = SealLayout::default();
        let picture = Picture {
            filename: "first".into(),
            stamp: Stamp::from_image(DynamicImage::new_rgba8(90, 90), 40, 100),
            thumbnail: None,
        };
        layout.import(picture, false);
        layout.add(layout.current().clone());
        layout.distribute();
        let paper = Rect::from_min_size(pos2(30., 30.), vec2(300., 500.));
        let size = paper.size() * 2.;
        let frame = |layout: &mut SealLayout, events| {
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .show(ctx, |ui| layout.manipulate(ui, size, 1, |_| (paper, 0.)));
                },
            );
        };
        let drag = |layout: &mut SealLayout, a, b| {
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(layout, vec![egui::Event::PointerMoved(a), button(a, true)]);
            frame(layout, vec![egui::Event::PointerMoved(b)]);
            frame(layout, vec![button(b, false)]);
        };
        frame(&mut layout, vec![]);
        let first = layout.layers[0].bounds(paper, size, 1).unwrap();
        let second = layout.layers[1].seal;
        drag(&mut layout, first.center(), first.center() - vec2(0., 40.));
        assert_eq!(layout.selected, 0);
        assert!(layout.current().seal.position < 33);
        let grab = layout.current().bounds(paper, size, 1).unwrap().center() + vec2(8., -6.);
        let position = layout.current().seal.position;
        drag(&mut layout, grab, grab - vec2(10. * POINTS_PER_MM, 0.));
        assert_eq!(layout.current().seal.inset, 20);
        assert_eq!(layout.current().seal.position, position);
        assert!(layout.layers[1].seal == second);
        let handle = layout.current().bounds(paper, size, 1).unwrap().left_top();
        drag(&mut layout, handle, handle - vec2(10., 10.));
        assert!(layout.current().seal.width > 40);
        let handle = layout
            .current()
            .bounds(paper, size, 1)
            .unwrap()
            .right_bottom();
        let end = handle - vec2(8., 8.);
        let width = layout.current().seal.width;
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(
            &mut layout,
            vec![
                button(handle, true),
                egui::Event::PointerMoved(end),
                button(end, false),
            ],
        );
        assert!(layout.current().seal.width < width);
        assert!(layout.layers[1].seal == second);
        layout.remove();
        assert!(layout.current().seal == second);
        layout.remove();
        assert!(layout.stamp().is_none());
    }
}
