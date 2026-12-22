use super::*;
use crate::image_convert::{self, InsertPaper, Paper};

#[derive(Clone)]
pub(super) struct Target {
    index: usize,
    path: PathBuf,
    version: pdf::SourceVersion,
    revision: u64,
}

impl Target {
    pub(super) fn new(index: usize, open: &OpenDocument<'_>) -> Self {
        Self {
            index,
            path: open.path.clone(),
            version: open.source_version,
            revision: open.revision,
        }
    }
    pub(super) fn resolve(&self, reader: &Reader<'_>) -> Result<usize, String> {
        let matches = |doc: &&OpenDocument<'_>| {
            doc.path == self.path
                && doc.source_version == self.version
                && doc.revision == self.revision
        };
        if reader.documents.get(self.index).filter(matches).is_some() {
            return Ok(self.index);
        }
        reader
            .documents
            .iter()
            .position(|doc| matches(&doc))
            .ok_or_else(|| {
                tr(
                    "The source PDF changed. Please start again.",
                    "源 PDF 已更改，请重新操作。",
                )
                .into()
            })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sheet {
    Neighbor,
    A4,
    Letter,
    Custom,
    Original,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    Paper,
    Portrait,
    Landscape,
}

pub(super) struct InsertDialog {
    target: Target,
    gap: u16,
    paths: Vec<PathBuf>,
    image_paths: Vec<PathBuf>,
    sample: usize,
    texture: Option<(egui::TextureHandle, [f64; 2])>,
    preview_error: Option<String>,
    reference: Option<(u16, f64, f64)>,
    sheet: Sheet,
    direction: Direction,
    width_mm: f64,
    height_mm: f64,
}

const POINTS_PER_MM: f64 = 72.0 / 25.4;

fn reference_page(gap: u16, count: u16) -> Option<u16> {
    (count > 0 && gap <= count).then(|| gap.saturating_sub(1))
}

impl InsertDialog {
    fn load_sample(&mut self, ctx: &egui::Context) {
        self.texture = None;
        self.preview_error = None;
        match image_convert::decode(&self.image_paths[self.sample]) {
            Ok(image) => {
                let dimensions = [f64::from(image.width()), f64::from(image.height())];
                let small = image.thumbnail(640, 640).into_rgba8();
                let color = egui::ColorImage::from_rgba_unmultiplied(
                    [small.width() as usize, small.height() as usize],
                    small.as_raw(),
                );
                self.texture = Some((
                    ctx.load_texture("insert-image-preview", color, egui::TextureOptions::LINEAR),
                    dimensions,
                ));
            }
            Err(error) => self.preview_error = Some(error),
        }
    }

    fn paper(&self) -> Option<InsertPaper> {
        let (mut width, mut height) = match self.sheet {
            Sheet::Original => return Some(InsertPaper::Original),
            Sheet::Neighbor => self.reference.map(|(_, w, h)| (w, h))?,
            Sheet::A4 | Sheet::Letter => {
                let p = if self.sheet == Sheet::A4 {
                    Paper::A4
                } else {
                    Paper::Letter
                }
                .layout(1., 1.);
                (p.page_width, p.page_height)
            }
            Sheet::Custom => (
                self.width_mm * POINTS_PER_MM,
                self.height_mm * POINTS_PER_MM,
            ),
        };
        if ![width, height]
            .iter()
            .all(|value| value.is_finite() && (1.0..=14_400.0).contains(value))
        {
            return None;
        }
        if (self.direction == Direction::Portrait && width > height)
            || (self.direction == Direction::Landscape && width < height)
        {
            std::mem::swap(&mut width, &mut height);
        }
        Some(InsertPaper::Fixed { width, height })
    }

    fn paint_preview(&self, ui: &mut egui::Ui, palette: &Palette) {
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 225.), egui::Sense::hover());
        ui.painter().rect_filled(rect, 6, palette.reader);
        if let (Some(paper), Some((texture, [w, h]))) = (self.paper(), self.texture.as_ref()) {
            let layout = paper.layout(*w, *h);
            let scale = ((rect.width() - 20.) / layout.page_width as f32)
                .min((rect.height() - 20.) / layout.page_height as f32)
                .max(0.);
            let sheet = egui::Rect::from_center_size(
                rect.center(),
                egui::vec2(layout.page_width as f32, layout.page_height as f32) * scale,
            );
            ui.painter().rect_filled(sheet, 0, egui::Color32::WHITE);
            let image = egui::Rect::from_min_size(
                sheet.min
                    + egui::vec2(
                        layout.x as f32,
                        (layout.page_height - layout.y - layout.height) as f32,
                    ) * scale,
                egui::vec2(layout.width as f32, layout.height as f32) * scale,
            );
            ui.painter().image(
                texture.id(),
                image,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                egui::Color32::WHITE,
            );
            ui.label(format!(
                "{:.1} × {:.1} mm",
                layout.page_width / POINTS_PER_MM,
                layout.page_height / POINTS_PER_MM
            ));
        }
    }
}

impl Reader<'_> {
    pub(super) fn choose_insert_at(&mut self, index: usize, gap: u16) {
        let target = Target::new(index, &self.documents[index]);
        self.choose_files(
            FileDialog::files(
                tr("PDF and images", "PDF 和图片"),
                &["pdf", "png", "jpg", "jpeg"],
            )
            .multiple(),
            move |reader, ctx, paths| {
                let index = target.resolve(reader)?;
                reader.prepare_insert(ctx, index, gap, paths)
            },
        );
    }

    pub(super) fn prepare_insert(
        &mut self,
        ctx: &egui::Context,
        index: usize,
        gap: u16,
        paths: Vec<PathBuf>,
    ) -> Result<(), String> {
        if paths.is_empty() {
            return Ok(());
        }
        let open = &self.documents[index];
        let count = open.document.page_count();
        if gap > count {
            return Err(tr("Invalid insertion point.", "无效的插入位置。").into());
        }
        let image_paths: Vec<_> = paths
            .iter()
            .filter(|path| image_convert::supports(path))
            .cloned()
            .collect();
        if image_paths.is_empty() {
            return self.apply_edit_at(ctx, index, pdf::Edit::InsertFiles { gap, paths: &paths });
        }
        let reference = reference_page(gap, count)
            .and_then(|p| open.document.page_size(p).ok().map(|(w, h)| (p, w, h)))
            .filter(|(_, w, h)| {
                w.is_finite()
                    && h.is_finite()
                    && (1.0..=14_400.0).contains(w)
                    && (1.0..=14_400.0).contains(h)
            });
        let (width_mm, height_mm) = reference
            .map(|(_, w, h)| (w / POINTS_PER_MM, h / POINTS_PER_MM))
            .unwrap_or((210., 297.));
        let mut dialog = InsertDialog {
            target: Target::new(index, open),
            gap,
            paths,
            image_paths,
            sample: 0,
            texture: None,
            preview_error: None,
            reference,
            sheet: if reference.is_some() {
                Sheet::Neighbor
            } else {
                Sheet::A4
            },
            direction: Direction::Paper,
            width_mm,
            height_mm,
        };
        dialog.load_sample(ctx);
        self.insert_pages = Some(dialog);
        Ok(())
    }

    pub(super) fn show_insert_pages(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.insert_pages.take() else {
            return;
        };
        let palette = Palette::new(ctx);
        let mut commit = false;
        let mut cancel = false;
        let modal = workspace::show_dialog(ctx, "insert-image-pages", |ui| {
            ui.set_width((ctx.screen_rect().width() - 90.).clamp(280., 660.));
            ui.heading(tr("Insert Image Pages", "插入图片页"));
            ui.weak(if form.gap == 0 {
                tr("Before page 1", "插入到第 1 页之前").to_owned()
            } else {
                format!("{} {}", tr("After page", "插入到此页之后："), form.gap)
            });
            ui.separator();
            let wide = ui.available_width() >= 535.;
            let columns = if wide { 2 } else { 1 };
            ui.columns(columns, |panes| {
                let options = &mut panes[0];
                options.strong(tr("Paper size", "纸张大小"));
                if let Some((p, w, h)) = form.reference {
                    let label = format!(
                        "{} · {} · {:.1} × {:.1} mm",
                        tr("Match adjacent page", "跟随相邻页"),
                        p + 1,
                        w / POINTS_PER_MM,
                        h / POINTS_PER_MM
                    );
                    options.radio_value(&mut form.sheet, Sheet::Neighbor, label);
                }
                for (value, label) in [
                    (Sheet::A4, "A4"),
                    (Sheet::Letter, "US Letter"),
                    (Sheet::Custom, tr("Custom", "自定义")),
                    (Sheet::Original, tr("Original image size", "按原图尺寸")),
                ] {
                    options.radio_value(&mut form.sheet, value, label);
                }
                if form.sheet == Sheet::Custom {
                    options.horizontal(|ui| {
                        ui.label(tr("Width", "宽"));
                        ui.add(
                            egui::DragValue::new(&mut form.width_mm)
                                .range(1.0..=5080.0)
                                .speed(0.5)
                                .suffix(" mm"),
                        );
                        ui.label(tr("Height", "高"));
                        ui.add(
                            egui::DragValue::new(&mut form.height_mm)
                                .range(1.0..=5080.0)
                                .speed(0.5)
                                .suffix(" mm"),
                        );
                    });
                }
                options.add_space(8.);
                options.add_enabled_ui(form.sheet != Sheet::Original, |ui| {
                    ui.strong(tr("Orientation", "页面方向"));
                    let width = ui.available_width();
                    workspace::segments(
                        ui,
                        &mut form.direction,
                        &[
                            (Direction::Paper, tr("As paper", "随纸张")),
                            (Direction::Portrait, tr("Portrait", "纵向")),
                            (Direction::Landscape, tr("Landscape", "横向")),
                        ],
                        egui::vec2(width, 28.),
                    );
                });
                options.weak(tr(
                    "Images fit proportionally without cropping.",
                    "图片等比缩放、居中，不裁切。",
                ));
                let preview = &mut panes[columns - 1];
                preview.strong(tr("New page preview", "新页预览"));
                let mut sample = form.sample;
                if form.image_paths.len() > 1 {
                    preview.horizontal(|ui| {
                        if ui.add_enabled(sample > 0, egui::Button::new("‹")).clicked() {
                            sample -= 1;
                        }
                        ui.label(format!("{} / {}", sample + 1, form.image_paths.len()));
                        if ui
                            .add_enabled(
                                sample + 1 < form.image_paths.len(),
                                egui::Button::new("›"),
                            )
                            .clicked()
                        {
                            sample += 1;
                        }
                    });
                }
                if sample != form.sample {
                    form.sample = sample;
                    form.load_sample(ctx);
                }
                if let Some(error) = &form.preview_error {
                    preview.label(error);
                }
                form.paint_preview(preview, &palette);
            });
            ui.separator();
            ui.horizontal(|ui| {
                cancel = ui
                    .add(workspace::button_surface(
                        egui::Button::new(tr("Cancel", "取消")),
                        palette.action_background,
                        egui::Stroke::new(1.0_f32, palette.rule),
                    ))
                    .clicked();
                let confirm = ui.add_enabled(
                    form.paper().is_some() && form.preview_error.is_none(),
                    egui::Button::new(
                        egui::RichText::new(tr("Insert pages", "插入页面"))
                            .color(egui::Color32::WHITE)
                            .strong(),
                    )
                    .fill(palette.primary)
                    .corner_radius(workspace::BUTTON_CORNER_RADIUS),
                );
                #[cfg(test)]
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("test-confirm-insert"), confirm.rect));
                commit = confirm.clicked();
            });
        });
        if commit {
            let result = form.target.resolve(self).and_then(|index| {
                self.apply_edit_at(
                    ctx,
                    index,
                    pdf::Edit::InsertSized {
                        gap: form.gap,
                        paths: &form.paths,
                        paper: form.paper().unwrap(),
                    },
                )
            });
            self.error = result.err();
        } else if !cancel && !modal.dismissed {
            self.insert_pages = Some(form);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjacent_sheet_is_pinned_to_existing_page() {
        assert_eq!(reference_page(0, 3), Some(0));
        assert_eq!(reference_page(2, 3), Some(1));
        assert_eq!(reference_page(3, 3), Some(2));
        assert_eq!(reference_page(4, 3), None);
        assert_eq!(reference_page(0, 0), None);
    }
}
