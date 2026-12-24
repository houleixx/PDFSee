use super::*;
use std::collections::BTreeSet;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Manual,
    Fixed,
    Ranges,
    Bookmarks,
}

#[derive(Default)]
pub(super) struct Settings {
    pub mode: Mode,
    pub cuts: BTreeSet<u16>,
    pub size: String,
    pub range: String,
    pub ranges: String,
    pub bookmarks: Option<Vec<pdf::Bookmark>>,
    depth: usize,
    merge_intro: bool,
    pub plan: Option<Result<Plan, String>>,
}

pub(super) struct Plan {
    pub titles: Vec<String>,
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

fn mode_switch_width(available: f32, preferred: f32, min_tabs: f32) -> f32 {
    // A wide system font can require more than the usual 294 pt for the labels.
    preferred.min(294.).max(min_tabs).min(available)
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
        let mut titles = Vec::new();
        let (pages, mut ends) = match self.mode {
            Mode::Manual => (
                parse("")?,
                self.cuts.iter().map(|&p| p as usize).collect::<Vec<_>>(),
            ),
            Mode::Fixed => {
                let size = self.pages_per_file().ok_or_else(|| {
                    tr(
                        "Enter an integer from 1 to 10,000.",
                        "请输入 1 至 10000 之间的整数。",
                    )
                    .to_owned()
                })?;
                let pages = parse(&self.range)?;
                let ends = (size..pages.len()).step_by(size).collect();
                (pages, ends)
            }
            Mode::Bookmarks => {
                let mut starts = std::collections::BTreeMap::new();
                for bookmark in self
                    .bookmarks
                    .iter()
                    .flatten()
                    .filter(|b| b.depth == self.depth)
                {
                    if let Some(page) = bookmark.page.filter(|p| *p < count) {
                        starts
                            .entry(page as usize)
                            .or_insert(bookmark.title.as_str());
                    }
                }
                if starts.is_empty() {
                    return Err(tr(
                        "No usable bookmarks at this level.",
                        "该层级没有可定位的书签。",
                    )
                    .into());
                }
                if !self.merge_intro {
                    starts.entry(0).or_insert(tr("Preface", "前言"));
                }
                titles = starts.values().map(|title| title.to_string()).collect();
                (parse("")?, starts.keys().skip(1).copied().collect())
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
            titles,
            pages,
            ends,
            markers,
            outputs,
            used,
        })
    }

    fn pages_per_file(&self) -> Option<usize> {
        self.size
            .trim()
            .parse()
            .ok()
            .filter(|n| (1..=10_000).contains(n))
    }

    pub fn changed(&self) -> bool {
        self.mode != Mode::Manual
            || !self.cuts.is_empty()
            || self.size != "1"
            || !self.range.is_empty()
            || !self.ranges.is_empty()
    }

    pub fn reset_document(&mut self) {
        self.bookmarks = None;
        self.cuts.clear();
        self.range.clear();
        self.ranges.clear();
        self.plan = None;
    }

    pub fn toolbar(
        &mut self,
        ui: &mut egui::Ui,
        count: u16,
        load_bookmarks: impl FnOnce() -> Vec<pdf::Bookmark>,
    ) {
        let available = ui.available_width();
        let short = available < 800.;
        let choices = [
            (
                Mode::Manual,
                if short {
                    tr("Manual", "手动")
                } else {
                    tr("Manual", "手动拆分")
                },
            ),
            (
                Mode::Fixed,
                if short {
                    tr("By count", "按页数")
                } else {
                    tr("Every N pages", "按页数")
                },
            ),
            (Mode::Ranges, tr("Range", "按范围")),
            (Mode::Bookmarks, tr("Bookmarks", "按书签")),
        ];
        let font = egui::FontId::new(13., workspace::action_font(ui, false).family);
        let tab_widths = choices.map(|(_, label)| {
            ui.painter()
                .layout_no_wrap(label.into(), font.clone(), ui.visuals().text_color())
                .size()
                .x
                + 10.
        });
        let min_tabs = tab_widths.iter().sum::<f32>();
        let gap = ui.spacing().item_spacing.x;
        let size_label = if short {
            tr("Pages", "每份")
        } else {
            tr("Pages per file", "每份页数")
        };
        let label_width = ui
            .painter()
            .layout_no_wrap(
                size_label.into(),
                egui::TextStyle::Body.resolve(ui.style()),
                ui.visuals().text_color(),
            )
            .size()
            .x;
        let fixed = label_width + 66. + 2. * gap;
        let bookmark_width = if crate::localization::chinese_ui() {
            184.
        } else {
            208.
        };
        let min_fields = (fixed + 88.).max(bookmark_width).max(190.);
        let full = workspace::ThumbnailZoom::toolbar_width(ui, false);
        let compact = available < min_tabs + gap + min_fields + full + 2.;
        let budget = available - gap - workspace::ThumbnailZoom::toolbar_width(ui, compact) - 2.;
        // Keep the mode switch stable when changing modes. Below this width the
        // preview button also appears, so allow the controls to wrap naturally.
        let fields = if available >= 630. && budget >= min_tabs + min_fields {
            budget
        } else {
            available - gap
        };
        let width = mode_switch_width(available, fields - fixed - 142., min_tabs);
        // A long label such as "Bookmarks" should not reserve its width four times.
        let equal = width / choices.len() as f32;
        let widths = if tab_widths.iter().all(|&w| w <= equal) || width < min_tabs {
            [equal; 4]
        } else {
            tab_widths.map(|w| w + (width - min_tabs) / choices.len() as f32)
        };
        let mut size_field = None;
        let mut range_field = None;
        let mut changed = workspace::segments_with_widths(
            ui,
            &mut self.mode,
            &choices,
            egui::vec2(width, 28.),
            &widths,
        );
        let width: f32 = match self.mode {
            Mode::Manual => 124.,
            Mode::Fixed => (fields - width).clamp(min_fields, fixed + 142.),
            Mode::Ranges => 190.,
            Mode::Bookmarks => bookmark_width,
        };
        ui.allocate_ui_with_layout(
            egui::vec2(width.min(ui.max_rect().width()), 28.),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                workspace::reader_field_style(ui);
                ui.visuals_mut().selection.stroke =
                    egui::Stroke::new(1., workspace::Palette::new(ui.ctx()).secondary_label);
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
                        ui.label(size_label);
                        size_field =
                            Some(field(ui, &mut workspace::Digits(&mut self.size), 66., ""));
                        let width = ui.available_width().clamp(52., 142.);
                        range_field = Some(field(
                            ui,
                            &mut self.range,
                            width,
                            tr("All pages", "全部页码"),
                        ));
                    }
                    Mode::Bookmarks => {
                        // Read on the selection frame so the preview never shows a temporary empty plan.
                        if self.bookmarks.is_none() {
                            self.bookmarks = Some(load_bookmarks());
                            changed = true;
                        }
                        let old = self.depth;
                        let label = |level: usize| {
                            [
                                tr("Level 1", "一级书签"),
                                tr("Level 2", "二级书签"),
                                tr("Level 3", "三级书签"),
                            ][level]
                        };
                        workspace::field_combo(
                            ui,
                            "bookmark-depth",
                            98.,
                            label(self.depth),
                            |ui| {
                                for level in 0..3 {
                                    workspace::field_option(
                                        ui,
                                        &mut self.depth,
                                        level,
                                        label(level),
                                    );
                                }
                            },
                            false,
                        );
                        changed |= old != self.depth;
                        changed |= workspace::form_checkbox(
                            ui,
                            &mut self.merge_intro,
                            tr("Join intro", "合并前言"),
                        )
                        .on_hover_text(tr(
                            "Include pages before the first bookmark in the first chapter.",
                            "将首个书签之前的页面并入第一章，取消勾选则单独导出。",
                        ))
                        .changed();
                    }
                    Mode::Ranges => {
                        range_field = Some(field(ui, &mut self.ranges, 182., "1-3, 5"));
                    }
                }
            },
        );
        changed |= size_field
            .iter()
            .chain(range_field.iter())
            .any(egui::Response::changed);
        if changed || self.plan.is_none() {
            self.plan = Some(self.build(count));
        }
        if let Some(Err(error)) = &self.plan {
            if let Some(size) = size_field.filter(|_| self.pages_per_file().is_none()) {
                workspace::field_error(ui, &size, error);
            } else if let Some(range) = range_field {
                workspace::field_error(ui, &range, error);
            }
        } else if let Some(range) = range_field {
            let hint = match self.mode {
                Mode::Manual | Mode::Bookmarks => return,
                Mode::Fixed => tr(
                    "Enter pages such as 1-3, 5. Leave blank for all pages.",
                    "可填页码，如 1-3, 5。留空拆分全部页面。",
                ),
                Mode::Ranges => tr(
                    "Separate groups with commas, e.g. 1-3, 5. Each group creates one PDF. Unlisted pages are skipped.",
                    "用逗号分组，如 1-3, 5。每组一份 PDF，未列出的页不导出。",
                ),
            };
            range.on_hover_text(hint);
        }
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
                    tr("Click to remove this split", "点击取消此处分割线")
                } else {
                    tr("Click to split here", "点击在此添加分割线")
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
        if self.mode == Mode::Bookmarks {
            if let Some(Err(reason)) = &self.plan {
                return footer.export(ui, reason, Tool::Split, false);
            }
        }
        let enabled = files > 0 && (self.mode != Mode::Manual || files > 1);
        footer.export(ui, &status, Tool::Split, enabled)
    }
}

fn field(
    ui: &mut egui::Ui,
    text: &mut dyn egui::TextBuffer,
    width: f32,
    hint: &str,
) -> egui::Response {
    ui.add(
        egui::TextEdit::singleline(text)
            .desired_width(width - 6. - f32::from(workspace::ERROR_INSET))
            .hint_text(workspace::field_hint(ui, hint))
            .margin(egui::Margin {
                right: workspace::ERROR_INSET,
                ..egui::Margin::symmetric(6, 4)
            })
            .min_size(egui::vec2(0., 28.))
            .vertical_align(egui::Align::Center),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numeric_input_rejects_letters_and_mixed_pastes() {
        use egui::TextBuffer;
        let mut value = "1".to_owned();
        let mut digits = workspace::Digits(&mut value);
        assert_eq!(digits.insert_text("a", 1), 0);
        assert_eq!(digits.insert_text("1-3", 1), 0);
        assert_eq!(digits.insert_text("0000", 1), 4);
        assert_eq!(value, "10000");
    }

    #[test]
    fn mode_switch_accommodates_wide_linux_fonts() {
        let wide = 311.15625;
        assert_eq!(mode_switch_width(880., 420., wide), wide);
        assert_eq!(mode_switch_width(880., 250., wide), wide);
        assert_eq!(mode_switch_width(280., 250., wide), 280.);
        assert_eq!(mode_switch_width(880., 420., 200.), 294.);
    }

    #[test]
    fn switching_split_modes_keeps_preview_at_same_height() {
        let ctx = egui::Context::default();
        crate::localization::install_fonts(&ctx);
        workspace::install_styles(&ctx);
        let mut settings = Settings::new();
        for width in [755., 960.] {
            let mut baseline = None;
            for mode in [
                Mode::Manual,
                Mode::Fixed,
                Mode::Ranges,
                Mode::Bookmarks,
                Mode::Manual,
            ] {
                settings.mode = mode;
                settings.plan = None;
                let frame = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 500.),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.spacing_mut().interact_size.y = 28.;
                            ui.spacing_mut().item_spacing = egui::vec2(6., 5.);
                            let row = ui.horizontal_wrapped(|ui| {
                                settings.toolbar(ui, 8, || {
                                    vec![pdf::Bookmark {
                                        title: "Chapter".into(),
                                        depth: 0,
                                        page: Some(2),
                                    }]
                                });
                                workspace::ThumbnailZoom::default().toolbar_end(ui, true);
                            });
                            assert_eq!(row.response.rect.height(), 28.);
                            workspace::grid_toolbar_separator(ui);
                            let top = ui.cursor().top();
                            assert_eq!(*baseline.get_or_insert(top), top);
                        });
                    },
                );
                if mode == Mode::Bookmarks {
                    assert!(settings.plan.as_ref().unwrap().is_ok());
                    assert!(frame.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(r) if r.rect.size()==egui::vec2(98.,28.))));
                }
            }
        }
    }

    #[test]
    fn invalid_size_keeps_layout_and_warning_outside_text() {
        let ctx = egui::Context::default();
        crate::localization::install_fonts(&ctx);
        let mut settings = Settings::new();
        settings.mode = Mode::Fixed;
        let mut baseline = None;
        for (value, valid) in [
            ("1", true),
            ("10001", false),
            ("", false),
            ("0", false),
            ("10000", true),
        ] {
            settings.size = value.into();
            settings.plan = None;
            let mut y = 0.;
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.horizontal_wrapped(|ui| settings.toolbar(ui, 5, Vec::new));
                    y = ui.cursor().top();
                });
            });
            assert_eq!(settings.plan.as_ref().unwrap().is_ok(), valid);
            assert_eq!(y, *baseline.get_or_insert(y));
            let warning = output.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Circle(c) if c.radius == 6. => Some(c),
                _ => None,
            });
            assert_eq!(warning.is_none(), valid);
            if let Some(warning) = warning {
                let border = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Rect(r)
                            if r.stroke.width == 1.5 && r.rect.contains(warning.center) =>
                        {
                            Some(r.rect)
                        }
                        _ => None,
                    })
                    .unwrap();
                assert_eq!(border.size(), egui::vec2(66., 28.));
                assert!(
                    warning.center.x - warning.radius
                        >= border.right() - f32::from(workspace::ERROR_INSET)
                );
            }
        }
    }

    #[test]
    fn bookmark_parts_follow_page_order_and_preserve_intro() {
        let mut s = Settings::new();
        s.mode = Mode::Bookmarks;
        assert!(s.build(8).is_err());
        s.bookmarks = Some(
            [
                (0, Some(5), "C"),
                (0, Some(2), "A"),
                (0, Some(2), "B"),
                (1, Some(3), "D"),
                (0, None, "E"),
            ]
            .into_iter()
            .map(|(depth, page, title)| pdf::Bookmark {
                depth,
                page,
                title: title.into(),
            })
            .collect(),
        );
        let plan = s.build(8).unwrap();
        assert_eq!(plan.ends, [2, 5, 8]);
        assert_eq!(&plan.titles[1..], ["A", "C"]);
        s.merge_intro = true;
        assert_eq!(s.build(8).unwrap().ends, [5, 8]);
        s.depth = 1;
        assert_eq!(s.build(8).unwrap().titles, ["D"]);
    }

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
