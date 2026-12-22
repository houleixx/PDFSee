use super::*;
use std::collections::BTreeSet;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Manual,
    Fixed,
    Ranges,
}

#[derive(Default)]
pub(super) struct Settings {
    pub mode: Mode,
    pub cuts: BTreeSet<u16>,
    pub size: String,
    pub range: String,
    pub ranges: String,
    pub plan: Option<Result<Plan, String>>,
}

pub(super) struct Plan {
    pub pages: Vec<usize>,
    pub ends: Vec<usize>,
    markers: Vec<bool>,
    outputs: Vec<Output>,
    used: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Output {
    #[default]
    Omitted,
    Part(usize),
    Multiple,
}

impl Settings {
    pub fn new() -> Self {
        Self {
            size: "1".into(),
            ..Default::default()
        }
    }
    pub fn build(&self, count: u16) -> Result<Plan, String> {
        let n = usize::from(count);
        let parse = |input: &str| pdfsee::pages::parse(input, n);
        let (pages, mut ends) = match self.mode {
            Mode::Manual => (
                parse("")?,
                self.cuts.iter().map(|&p| p as usize).collect::<Vec<_>>(),
            ),
            Mode::Fixed => {
                let size = self
                    .size
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .filter(|s| (1..=10_000).contains(s))
                    .ok_or_else(|| {
                        tr(
                            "Enter 1 to 10,000 pages per file.",
                            "每份页数应在 1 至 10000 之间。",
                        )
                        .to_owned()
                    })?;
                let pages = parse(&self.range)?;
                let ends = (size..pages.len()).step_by(size).collect();
                (pages, ends)
            }
            Mode::Ranges => {
                if self.ranges.split([',', '，']).any(|s| s.trim().is_empty()) {
                    return Err(tr(
                        "Enter ranges such as 1-3, 5.",
                        "请输入页码范围，例如 1-3, 5。",
                    )
                    .into());
                }
                let pages = parse(&self.ranges)?;
                let mut ends = Vec::new();
                let mut total = 0;
                for group in self.ranges.split([',', '，']) {
                    total += parse(group)?.len();
                    ends.push(total);
                }
                ends.pop();
                (pages, ends)
            }
        };
        let mut markers = vec![false; n];
        // Reordered or repeated pages cannot be represented by cuts in the source grid.
        let show_cuts = pages.windows(2).all(|pair| pair[0] < pair[1]);
        let label_parts = self.mode == Mode::Ranges || !show_cuts || pages.len() != n;
        let mut outputs = if !label_parts {
            Vec::new()
        } else {
            vec![Output::Omitted; n]
        };
        let mut used = 0;
        let mut start = 0;
        ends.push(pages.len());
        for (i, &end) in ends.iter().enumerate() {
            if end <= start || end > pages.len() {
                return Err(tr("Invalid split position.", "分割位置无效。").into());
            }
            if show_cuts && end < pages.len() {
                markers[pages[end - 1]] = true;
            }
            if label_parts {
                let part = Output::Part(i + 1);
                for &page in &pages[start..end] {
                    if outputs[page] == Output::Omitted {
                        outputs[page] = part;
                        used += 1;
                    } else if outputs[page] != part {
                        outputs[page] = Output::Multiple;
                    }
                }
            }
            start = end;
        }
        Ok(Plan {
            pages,
            ends,
            markers,
            outputs,
            used,
        })
    }

    pub fn reset_document(&mut self) {
        self.cuts.clear();
        self.range.clear();
        self.ranges.clear();
        self.plan = None;
    }

    pub fn toolbar(&mut self, ui: &mut egui::Ui, count: u16) {
        let width = ui.available_width().min(294.);
        let mut changed = workspace::segments(
            ui,
            &mut self.mode,
            &[
                (Mode::Manual, tr("Manual", "手动拆分")),
                (Mode::Fixed, tr("Every N pages", "按页数")),
                (Mode::Ranges, tr("By range", "按范围")),
            ],
            egui::vec2(width, 28.),
        );
        let width = match self.mode {
            Mode::Manual => 124.,
            Mode::Fixed => 278.,
            Mode::Ranges => 190.,
        };
        ui.allocate_ui_with_layout(
            egui::vec2(width, 28.),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                workspace::reader_field_style(ui);
                match self.mode {
                    Mode::Manual => {
                        if workspace::text_action(
                            ui,
                            tr("Reset cuts", "清除分割线"),
                            false,
                            !self.cuts.is_empty(),
                        )
                        .clicked()
                        {
                            self.cuts.clear();
                            changed = true;
                        }
                    }
                    Mode::Fixed => {
                        ui.label(tr("Pages per file", "每份页数"));
                        changed |= field(ui, &mut self.size, 54., "1");
                        changed |= field(ui, &mut self.range, 130., tr("All pages", "全部页码"));
                    }
                    Mode::Ranges => {
                        changed |= field(ui, &mut self.ranges, 170., "1-3, 5");
                    }
                }
            },
        );
        if changed || self.plan.is_none() {
            self.plan = Some(self.build(count));
        }
    }

    pub fn hint(&self, ui: &mut egui::Ui, palette: &Palette) {
        if let Some(Err(err)) = &self.plan {
            ui.colored_label(palette.accent, err);
            return;
        }
        let hint = match self.mode {
            Mode::Manual => tr(
                "Click scissors after a page to add or remove a split.",
                "点击页间剪刀可添加或取消分割线。",
            ),
            Mode::Fixed => tr(
                "Optional page range, e.g. 1-6, 9. Leave blank for all pages.",
                "可填页码，如 1-6, 9。留空拆分全部页面。",
            ),
            Mode::Ranges => tr(
                "One PDF per range. Use 5 for page 5. Unlisted pages are skipped.",
                "用逗号分组，如 1-3, 5。每组一份 PDF，未列出的页不导出。",
            ),
        };
        workspace::toolbar_hint(ui, palette, hint);
    }

    pub fn caption(&self, page: u16) -> (String, bool) {
        let output = self
            .plan
            .as_ref()
            .and_then(|p| p.as_ref().ok())
            .and_then(|p| p.outputs.get(page as usize));
        let number = page + 1;
        let label = match output {
            None => return (number.to_string(), false),
            Some(Output::Omitted) => tr("Skipped", "不导出").to_owned(),
            Some(Output::Multiple) => tr("Multiple", "多份").to_owned(),
            Some(Output::Part(i)) if crate::localization::chinese_ui() => format!("第 {i} 份"),
            Some(Output::Part(i)) => format!("Part {i}"),
        };
        (
            format!("{number} · {label}"),
            output == Some(&Output::Omitted),
        )
    }

    pub fn divider(
        &mut self,
        ui: &mut egui::Ui,
        tile: egui::Rect,
        page: u16,
        count: u16,
        palette: &Palette,
    ) {
        let manual = self.mode == Mode::Manual;
        let mut active = self
            .plan
            .as_ref()
            .and_then(|p| p.as_ref().ok())
            .is_some_and(|p| p.markers[page as usize]);
        if !manual && !active {
            return;
        }
        let center = tile.right_center() + egui::vec2(14., 0.);
        let rect = egui::Rect::from_center_size(center, egui::Vec2::splat(26.));
        let mut hover = false;
        if manual {
            let response = ui
                .interact(rect, ui.id().with(("cut", page)), egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(if active {
                    tr("Remove split", "取消分割")
                } else {
                    tr("Split here", "在此拆分")
                });
            hover = response.hovered() || response.has_focus();
            if response.clicked() {
                if !self.cuts.remove(&(page + 1)) {
                    self.cuts.insert(page + 1);
                }
                active = !active;
                self.plan = Some(self.build(count));
            }
        }
        let ink = if active || hover {
            palette.accent
        } else {
            palette.secondary_label
        };
        if active {
            for (start, end) in [
                (tile.top() + 4., rect.top()),
                (rect.bottom(), tile.bottom() - 4.),
            ] {
                let mut y = start;
                while y < end {
                    ui.painter().vline(
                        center.x,
                        y..=(y + 4.).min(end),
                        egui::Stroke::new(1.5, ink),
                    );
                    y += 7.;
                }
            }
        }
        if active || hover {
            ui.painter().circle_filled(center, 12., palette.selected);
        }
        workspace::image(ui.ctx(), Tool::Split.icon(), 15.)
            .tint(ink)
            .paint_at(ui, rect.shrink(5.5));
    }

    pub fn footer(&self, ui: &mut egui::Ui, footer: &workspace::ToolFooter, count: u16) -> bool {
        let files = self
            .plan
            .as_ref()
            .and_then(|p| p.as_ref().ok())
            .map_or(0, |p| p.ends.len());
        let used = self
            .plan
            .as_ref()
            .and_then(|p| p.as_ref().ok())
            .filter(|p| !p.outputs.is_empty())
            .map(|p| p.used);
        let status = if let Some(used) = used {
            if crate::localization::chinese_ui() {
                format!("选用 {used} / {count} 页 · 输出 {files} 份 PDF")
            } else {
                format!("{used} / {count} pages used · {files} PDFs")
            }
        } else if crate::localization::chinese_ui() {
            format!("共 {count} 页 · 输出 {files} 份 PDF")
        } else {
            format!("{count} pages · {files} PDFs")
        };
        let enabled = files > 0 && (self.mode != Mode::Manual || files > 1);
        footer.export(ui, &status, Tool::Split, enabled)
    }
}

fn field(ui: &mut egui::Ui, text: &mut String, width: f32, hint: &str) -> bool {
    ui.add(
        egui::TextEdit::singleline(text)
            .desired_width(width)
            .hint_text(crate::workspace::field_hint(ui, hint))
            .margin(egui::Margin::symmetric(6, 4))
            .min_size(egui::vec2(0., 28.))
            .vertical_align(egui::Align::Center),
    )
    .changed()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_modes_preserve_groups_and_order() {
        let mut s = Settings::default();
        s.cuts.extend([1, 4]);
        assert_eq!(s.build(6).unwrap().ends, [1, 4, 6]);
        s.mode = Mode::Fixed;
        s.size = "2".into();
        s.range = "6-3,1".into();
        let plan = s.build(6).unwrap();
        assert_eq!(plan.ends, [2, 4, 5]);
        assert_eq!(plan.pages, [5, 4, 3, 2, 0]);
        s.mode = Mode::Ranges;
        s.ranges = "1,3-5，4-2".into();
        let plan = s.build(6).unwrap();
        assert_eq!(plan.ends, [1, 4, 7]);
        assert_eq!(plan.pages, [0, 2, 3, 4, 3, 2, 1]);
        assert_eq!(plan.outputs[2], Output::Multiple);
        assert!(!plan.markers.contains(&true));
        s.ranges = "1-3,5".into();
        assert_eq!(
            s.build(5).unwrap().markers,
            [false, false, true, false, false]
        );
        s.ranges = "1,3,5".into();
        assert_eq!(
            s.build(5).unwrap().markers,
            [true, false, true, false, false]
        );
        for input in ["1-2,5-5", "1-2,5"] {
            s.ranges = input.into();
            let plan = s.build(5).unwrap();
            assert_eq!(plan.pages, [0, 1, 4]);
            assert_eq!(plan.ends, [2, 3]);
            assert_eq!(plan.used, 3);
            assert_eq!(
                plan.outputs,
                [
                    Output::Part(1),
                    Output::Part(1),
                    Output::Omitted,
                    Output::Omitted,
                    Output::Part(2)
                ]
            );
            assert_eq!(plan.markers, [false, true, false, false, false]);
        }
        for invalid in ["", "1,", "0-2", "3-7"] {
            s.ranges = invalid.into();
            assert!(s.build(6).is_err());
        }
    }
}
