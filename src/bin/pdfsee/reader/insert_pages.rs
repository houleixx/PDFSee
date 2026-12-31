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

fn sheet_size(width: f64, height: f64) -> String {
    let mm = |points: f64| {
        let value = format!("{:.1}", points / POINTS_PER_MM);
        value.trim_end_matches(".0").to_owned()
    };
    format!("{} × {} mm", mm(width), mm(height))
}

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

    fn paper_row(
        &mut self,
        ui: &mut egui::Ui,
        sheet: Sheet,
        name: &str,
        dimensions: Option<String>,
    ) {
        let row = ui.horizontal(|ui| {
            workspace::radio_value(ui, &mut self.sheet, sheet, name);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(text) = dimensions {
                    let ink = Palette::new(ui.ctx()).secondary_label;
                    ui.add(
                        egui::Label::new(egui::RichText::new(text).size(12.).color(ink))
                            .selectable(false),
                    );
                }
            });
        });
        if row
            .response
            .interact(egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            self.sheet = sheet;
        }
    }

    fn options(&mut self, ui: &mut egui::Ui, palette: &Palette) {
        workspace::form_label(ui, tr("Paper size", "纸张大小"));
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 26.;
            ui.spacing_mut().item_spacing.y = 2.;
            if let Some((page, w, h)) = self.reference {
                let label = if crate::localization::chinese_ui() {
                    format!("与第 {} 页相同", page + 1)
                } else {
                    format!("Match page {}", page + 1)
                };
                self.paper_row(ui, Sheet::Neighbor, &label, Some(sheet_size(w, h)));
            }
            for (sheet, name, paper) in [
                (Sheet::A4, "A4", Paper::A4),
                (Sheet::Letter, "US Letter", Paper::Letter),
            ] {
                let size = paper.layout(1., 1.);
                self.paper_row(
                    ui,
                    sheet,
                    name,
                    Some(sheet_size(size.page_width, size.page_height)),
                );
            }
            self.paper_row(ui, Sheet::Custom, tr("Custom", "自定义"), None);
            self.paper_row(
                ui,
                Sheet::Original,
                tr("Original image size", "按原图尺寸"),
                None,
            );
        });
        if self.sheet == Sheet::Custom {
            ui.horizontal_wrapped(|ui| {
                workspace::reader_field_style(ui);
                ui.spacing_mut().interact_size.y = 28.;
                ui.label(tr("Width", "宽"));
                ui.add(
                    egui::DragValue::new(&mut self.width_mm)
                        .range(1.0..=5080.0)
                        .speed(0.5)
                        .suffix(" mm"),
                );
                ui.label(tr("Height", "高"));
                ui.add(
                    egui::DragValue::new(&mut self.height_mm)
                        .range(1.0..=5080.0)
                        .speed(0.5)
                        .suffix(" mm"),
                );
            });
        }
        ui.add_space(14.);
        ui.add_enabled_ui(self.sheet != Sheet::Original, |ui| {
            workspace::form_label(ui, tr("Orientation", "页面方向"));
            let width = ui.available_width();
            workspace::segments(
                ui,
                &mut self.direction,
                &[
                    (Direction::Paper, tr("As paper", "随纸张")),
                    (Direction::Portrait, tr("Portrait", "纵向")),
                    (Direction::Landscape, tr("Landscape", "横向")),
                ],
                egui::vec2(width, 28.),
            );
        });
        ui.add_space(5.);
        ui.colored_label(
            palette.secondary_label,
            tr(
                "Images fit proportionally without cropping.",
                "图片等比缩放，居中放置，不裁切。",
            ),
        );
    }

    fn preview(&mut self, ui: &mut egui::Ui, palette: &Palette) {
        let height = (ui.ctx().screen_rect().height() - 240.).clamp(196., 256.);
        workspace::form_label(ui, tr("Page preview", "页面预览"));
        let mut sample = self.sample;
        if self.image_paths.len() > 1 {
            ui.horizontal(|ui| {
                if workspace::text_action(ui, tr("Previous", "上一张"), false, sample > 0).clicked()
                {
                    sample -= 1;
                }
                ui.label(format!("{} / {}", sample + 1, self.image_paths.len()));
                if workspace::text_action(
                    ui,
                    tr("Next", "下一张"),
                    false,
                    sample + 1 < self.image_paths.len(),
                )
                .clicked()
                {
                    sample += 1;
                }
            });
        }
        if sample != self.sample {
            self.sample = sample;
            self.load_sample(ui.ctx());
        }
        if let Some(error) = &self.preview_error {
            ui.colored_label(palette.accent, error);
            return;
        }
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), height),
            egui::Sense::hover(),
        );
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
            ui.painter().rect_filled(
                sheet.translate(egui::vec2(0., 1.)).expand(1.),
                1.,
                egui::Color32::from_black_alpha(30),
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
            ui.add_space(3.);
            ui.vertical_centered(|ui| {
                ui.colored_label(
                    palette.secondary_label,
                    sheet_size(layout.page_width, layout.page_height),
                );
            });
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
        let open = self
            .documents
            .get(index)
            .ok_or_else(|| tr("Open a PDF first.", "请先打开 PDF。").to_owned())?;
        let count = open.document.page_count();
        if gap > count {
            return Err(tr("Invalid insertion point.", "无效的插入位置。").into());
        }
        let image_paths: Vec<_> = paths
            .iter()
            .filter(|path| image_convert::supports(path))
            .cloned()
            .collect();
        let target = Target::new(index, open);
        self.confirm_inputs(
            ctx,
            paths,
            tr("Continue inserting", "继续插入"),
            move |reader, ctx, paths| {
                let index = target.resolve(reader)?;
                reader.prepare_confirmed_insert(ctx, index, gap, paths, image_paths)
            },
        )
    }

    fn prepare_confirmed_insert(
        &mut self,
        ctx: &egui::Context,
        index: usize,
        gap: u16,
        paths: Vec<PathBuf>,
        image_paths: Vec<PathBuf>,
    ) -> Result<(), String> {
        let open = &self.documents[index];
        if image_paths.is_empty() {
            return self.apply_edit_at(ctx, index, pdf::Edit::InsertFiles { gap, paths: &paths });
        }
        let reference = reference_page(gap, open.document.page_count())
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
        let modal = workspace::show_dialog(ctx, "insert-image-pages", |ui| {
            ui.set_width((ctx.screen_rect().width() - 90.).clamp(280., 660.));
            workspace::dialog_heading(ui, tr("Insert Image Pages", "插入图片页"));
            let position = if form.gap == 0 {
                tr("Insert before page 1", "插入到第 1 页之前").to_owned()
            } else if crate::localization::chinese_ui() {
                format!("插入到第 {} 页之后", form.gap)
            } else {
                format!("Insert after page {}", form.gap)
            };
            ui.colored_label(palette.secondary_label, position);
            ui.add_space(8.);
            ui.separator();
            ui.add_space(8.);
            egui::ScrollArea::vertical()
                .max_height((ctx.screen_rect().height() - 200.).max(130.))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if ui.available_width() >= 550. {
                        let spacing = ui.spacing().item_spacing.x;
                        ui.spacing_mut().item_spacing.x = 26.;
                        ui.columns(2, |panes| {
                            for pane in panes.iter_mut() {
                                pane.spacing_mut().item_spacing.x = spacing;
                            }
                            form.options(&mut panes[0], &palette);
                            form.preview(&mut panes[1], &palette);
                        });
                    } else {
                        form.options(ui, &palette);
                        ui.add_space(14.);
                        form.preview(ui, &palette);
                    }
                });
            workspace::confirm_buttons(
                ui,
                tr("Insert pages", "插入页面"),
                form.paper().is_some() && form.preview_error.is_none(),
            )
        });
        let (confirm, cancel) = modal.inner;
        #[cfg(test)]
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("test-confirm-insert"), confirm.rect));
        if confirm.clicked() && !cancel && !modal.dismissed {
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
