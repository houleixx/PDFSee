use super::*;

fn load(
    ui: &Ui,
    open: &OpenDocument<'_>,
    c: &mut Controls,
    index: usize,
    thumb: bool,
) -> Option<(egui::TextureHandle, Size)> {
    let index = index as u16;
    let gray = c.output.gray;
    if let Some(s) = c
        .cache
        .iter()
        .find(|s| s.index == index && s.gray == gray && s.thumb == thumb)
    {
        return Some((s.texture.clone(), s.page_size));
    }
    let (width, height) = open.document.page_size(index).ok()?;
    let mut page = if thumb {
        open.document.thumbnail(index)
    } else {
        open.document.render_reader_preview(index)
    }
    .ok()?;
    if gray {
        printing::grayscale(&mut page.pixels);
    }
    let texture = page_texture(ui.ctx(), page);
    let page_size = Size { width, height };
    if c.cache.len() >= 24 {
        c.cache.pop_front();
    }
    c.cache.push_back(Sheet {
        index,
        gray,
        thumb,
        texture: texture.clone(),
        page_size,
    });
    Some((texture, page_size))
}
fn grid(
    ui: &mut Ui,
    dialog: &mut PrintOptions,
    open: &OpenDocument<'_>,
    pages: &[usize],
    size: egui::Vec2,
    p: &Palette,
) {
    let c = &mut dialog.print_controls;
    let count = usize::from(open.document.page_count());
    let cols = (size.x / 185.).floor().clamp(2., 3.) as usize;
    let w = (size.x - 18.) / cols as f32;
    let h = (w * 1.32).min(220.).min((size.y / 2. - 6.).max(145.));
    let mut toggle = None;
    let mut selected = vec![false; count];
    for &i in pages {
        selected[i] = true;
    }
    egui::ScrollArea::vertical()
        .id_salt("print-grid")
        .max_height(size.y)
        .auto_shrink([false, false])
        .show_rows(ui, h, count.div_ceil(cols), |ui, rows| {
            for row in rows {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.;
                    for i in row * cols..((row + 1) * cols).min(count) {
                        let (r, response) =
                            ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::click());
                        let tile = r.shrink(4.);
                        if response.clicked() {
                            toggle = Some(i);
                        }
                        let active = selected[i];
                        ui.painter().rect(
                            tile,
                            5,
                            if active { p.selected } else { p.paper },
                            egui::Stroke::new(1., if active { p.selected_border } else { p.rule }),
                            egui::StrokeKind::Inside,
                        );
                        if let Some((tex, _)) = load(ui, open, c, i, true) {
                            let mut area = tile.shrink(7.);
                            area.max.y -= 19.;
                            let scale = (area.size() / tex.size_vec2()).min_elem();
                            ui.painter().image(
                                tex.id(),
                                egui::Rect::from_center_size(
                                    area.center(),
                                    tex.size_vec2() * scale,
                                ),
                                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                                Color32::WHITE,
                            );
                        }
                        if active {
                            let mark = tile.right_top() + egui::vec2(-15., 15.);
                            ui.painter().rect_filled(
                                egui::Rect::from_center_size(mark, egui::Vec2::splat(18.)),
                                4,
                                p.primary,
                            );
                            ui.painter().add(egui::Shape::line(
                                vec![
                                    mark + egui::vec2(-5., 0.),
                                    mark + egui::vec2(-1., 4.),
                                    mark + egui::vec2(5., -4.),
                                ],
                                egui::Stroke::new(1.8, Color32::WHITE),
                            ));
                        }
                        ui.painter().text(
                            tile.center_bottom() - egui::vec2(0., 12.),
                            egui::Align2::CENTER_CENTER,
                            (i + 1).to_string(),
                            egui::FontId::proportional(13.),
                            if active { p.accent } else { p.label },
                        );
                    }
                });
            }
        });
    if let Some(i) = toggle {
        let mut list = pages.to_vec();
        if c.reverse {
            list.reverse();
        }
        if selected[i] {
            list.retain(|&x| x != i)
        } else if list.is_sorted() {
            list.insert(list.partition_point(|v| *v < i), i);
        } else {
            list.push(i);
        }
        c.selection = Pages::Range;
        c.parity = Parity::All;
        c.position = 0;
        dialog.range = list
            .iter()
            .map(|i| (i + 1).to_string())
            .collect::<Vec<_>>()
            .join(", ");
    }
}
pub(super) fn preview(
    ui: &mut Ui,
    dialog: &mut PrintOptions,
    open: &OpenDocument<'_>,
    size: egui::Vec2,
    p: &Palette,
) {
    let pages = dialog.print_controls.pages(&dialog.range, open);
    let c = &mut dialog.print_controls;
    ui.set_width(size.x);
    ui.set_height(size.y);
    let gap = 22.;
    ui.spacing_mut().item_spacing.y = gap;
    let view = c.view;
    ui.vertical_centered(|ui| {
        workspace::segments(
            ui,
            &mut c.view,
            &[
                (View::Single, tr("Single", "单页预览")),
                (View::Pair, tr("Front / back", "正反面")),
                (View::Grid, tr("Select pages", "缩略图选页")),
            ],
            egui::vec2(size.x.min(305.), 35.),
        );
    });
    if view != c.view {
        c.position = 0;
        c.zoom = 0;
    }
    let area = egui::vec2(size.x, size.y - 35. - 45. - 2. * gap);
    if c.view == View::Grid {
        grid(
            ui,
            dialog,
            open,
            pages.as_deref().unwrap_or_default(),
            area,
            p,
        );
        ui.horizontal(|ui| {
            if ui.button(tr("Select all", "全选")).clicked() {
                dialog.print_controls.selection = Pages::All;
                dialog.print_controls.parity = Parity::All;
            }
            if ui.button(tr("Clear", "清空")).clicked() {
                dialog.print_controls.selection = Pages::Range;
                dialog.range.clear();
            }
        });
        return;
    }
    let pages = match pages {
        Ok(p) => p,
        Err(e) => {
            ui.label(e);
            return;
        }
    };
    let out = c.output;
    let pair = c.view == View::Pair;
    let step = if pair && out.sides != Sides::Single {
        2
    } else {
        1
    };
    let total = out.faces(pages.len()).div_ceil(step);
    c.position = c.position.min(total - 1);
    let zoom = 1. + c.zoom as f32 * 0.25;
    #[cfg(windows)]
    let printable = c.picker.area;
    #[cfg(target_os = "linux")]
    let printable = None;
    let columns = if pair { 2 } else { 1 };
    ui.allocate_ui_with_layout(area, Layout::top_down(Align::Center), |ui| {
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .max_width(area.x)
            .max_height(area.y)
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.;
                    let size = egui::vec2(
                        (area.x * zoom.max(1.) - 2.) / columns as f32,
                        (area.y
                            - if pair || out.sides != Sides::Single || out.per_side > 1 {
                                28.
                            } else {
                                4.
                            })
                            * zoom.max(1.),
                    );
                    for j in 0..columns {
                        let face = c.position * step + j;
                        let indices = if j == 1 && step == 1 {
                            &[][..]
                        } else {
                            out.face(&pages, face)
                        };
                        let textures = indices
                            .iter()
                            .filter_map(|&i| load(ui, open, c, i, false))
                            .collect::<Vec<_>>();
                        ui.allocate_ui_with_layout(size, Layout::top_down(Align::Center), |ui| {
                            if textures.len() != indices.len() {
                                ui.label(tr("Preview unavailable", "无法预览此页"));
                                return;
                            }
                            let items = textures
                                .iter()
                                .map(|(tex, sz)| (tex, *sz))
                                .collect::<Vec<_>>();
                            printing::preview(
                                ui,
                                dialog.paper,
                                dialog.landscape,
                                dialog.layout,
                                &items,
                                out.per_side,
                                printable,
                                size * zoom.min(1.),
                            );
                            let side = if out.sides == Sides::Single && c.view != View::Pair {
                                ""
                            } else if (pair && j == 0) || (!pair && face % 2 == 0) {
                                tr("Front · ", "正面 · ")
                            } else {
                                tr("Back · ", "背面 · ")
                            };
                            let nums = if indices.is_empty() {
                                tr("Blank", "留白").into()
                            } else {
                                indices
                                    .iter()
                                    .map(|i| (i + 1).to_string())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            };
                            if pair || out.sides != Sides::Single || indices.len() > 1 {
                                ui.label(format!("{side}{nums}"));
                            }
                        });
                    }
                });
            });
    });
    ui.horizontal(|ui| {
        let compact = size.x < 380.;
        let width = if compact { 216. } else { 375. };
        ui.add_space(((size.x - width) / 2.).max(0.));
        egui::Frame::new()
            .fill(p.paper)
            .corner_radius(7)
            .inner_margin(egui::Margin::symmetric(18, 10))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = if compact { 2. } else { 15. };
                ui.spacing_mut().interact_size.y = 25.;
                let button = |t: &str| {
                    egui::Button::new(RichText::new(t).size(16.))
                        .frame(false)
                        .min_size(egui::vec2(20., 24.))
                };
                if ui.add_enabled(c.position > 0, button("‹")).clicked() {
                    c.position -= 1;
                }
                let mut page = c.position + 1;
                if ui
                    .add_sized(
                        [34., 24.],
                        egui::DragValue::new(&mut page).range(1..=total).speed(0.2),
                    )
                    .changed()
                {
                    c.position = page - 1;
                }
                ui.label(format!(
                    "/ {total} {}",
                    if compact {
                        ""
                    } else if pair {
                        tr("sheets", "张")
                    } else {
                        tr("sides", "面")
                    }
                ));
                if ui
                    .add_enabled(c.position + 1 < total, button("›"))
                    .clicked()
                {
                    c.position += 1;
                }
                ui.separator();
                if ui.add(button("−")).clicked() {
                    c.zoom = (c.zoom - 1).max(-2);
                }
                ui.label(format!("{}%", (100. * zoom) as i32));
                if ui.add(button("+")).clicked() {
                    c.zoom = (c.zoom + 1).min(6);
                }
                let (r, fit) = ui.allocate_exact_size(egui::Vec2::splat(20.), egui::Sense::click());
                let stroke = egui::Stroke::new(1.2, p.label);
                ui.painter().rect_stroke(
                    r.shrink2(egui::vec2(6., 4.)),
                    1,
                    stroke,
                    egui::StrokeKind::Inside,
                );
                for dx in [-1., 1.] {
                    for dy in [-1., 1.] {
                        let v = r.center() + egui::vec2(dx * 8., dy * 8.);
                        ui.painter().add(egui::Shape::line(
                            vec![v - egui::vec2(dx * 4., 0.), v, v - egui::vec2(0., dy * 4.)],
                            stroke,
                        ));
                    }
                }
                if fit.on_hover_text(tr("Fit preview", "适合窗口")).clicked() {
                    c.zoom = 0;
                }
            });
    });
}
