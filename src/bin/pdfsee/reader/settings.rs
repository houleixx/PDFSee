use super::*;
use crate::localization::Language;
use egui::{vec2, Align2, Color32, Rect, Sense, Stroke, ThemePreference as Theme, Ui};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Section {
    General,
    Reading,
    About,
}

impl Section {
    fn label(self) -> &'static str {
        match self {
            Self::General => tr("General", "通用"),
            Self::Reading => tr("Reading", "阅读"),
            Self::About => tr("About", "关于"),
        }
    }
}

impl Reader<'_> {
    pub(super) fn open_settings(&mut self) {
        if self.about_allowed() && !self.about.visible && self.text_editor.is_none() {
            self.settings = Some(Section::General);
        }
    }

    pub(super) fn show_settings(&mut self, ctx: &egui::Context) {
        let Some(mut section) = self.settings else {
            return;
        };
        let palette = Palette::new(ctx);
        let size = (ctx.screen_rect().size() - vec2(32., 32.)).min(vec2(736., 412.));
        let mut close = false;
        let modal = egui::Modal::new("preferences".into())
            .frame(workspace::dialog_frame(ctx).inner_margin(0))
            .backdrop_color(workspace::DIALOG_BACKDROP)
            .show(ctx, |ui| {
                let (bounds, _) = ui.allocate_exact_size(size, Sense::hover());
                let mut rail = bounds;
                rail.max.x += 160. - size.x;
                ui.painter().rect_filled(
                    rail,
                    egui::CornerRadius {
                        nw: 12,
                        sw: 12,
                        ..Default::default()
                    },
                    palette.rail,
                );
                ui.painter()
                    .vline(rail.right(), rail.y_range(), Stroke::new(1., palette.rule));
                let mut nav =
                    ui.new_child(egui::UiBuilder::new().max_rect(rail.shrink2(vec2(12., 20.))));
                workspace::dialog_heading(&mut nav, tr("Settings", "设置"));
                nav.add_space(8.);
                nav.spacing_mut().item_spacing.y = 3.;
                for tab in [Section::General, Section::Reading, Section::About] {
                    let icon: Option<&'static [u8]> = match tab {
                        Section::General => None,
                        Section::Reading => Some(Tool::Reader.icon()),
                        Section::About => Some(toolbar_icon!("info")),
                    };
                    if workspace::rail_item(&mut nav, &palette, tab.label(), icon, tab == section)
                        .clicked()
                    {
                        section = tab;
                    }
                }
                if section != Section::About {
                    let logo = rail.left_bottom() + vec2(18., -29.);
                    workspace::image(ctx, workspace::LOGO, 20.).paint_at(
                        ui,
                        Rect::from_center_size(logo + vec2(10., 0.), vec2(20., 20.)),
                    );
                    ui.painter().text(
                        logo + vec2(26., 0.),
                        Align2::LEFT_CENTER,
                        concat!("PDFSee ", env!("CARGO_PKG_VERSION")),
                        egui::FontId::proportional(12.),
                        palette.secondary_label,
                    );
                }
                let area = Rect::from_min_max(
                    rail.right_top() + vec2(24., 20.),
                    bounds.max - vec2(24., 16.),
                );
                let mut body = ui.new_child(egui::UiBuilder::new().max_rect(area));
                workspace::dialog_heading(&mut body, section.label());
                body.add_space(5.);
                egui::ScrollArea::vertical()
                    .id_salt("preferences-body")
                    .auto_shrink(false)
                    .show(&mut body, |ui| {
                        ui.spacing_mut().item_spacing.y = 9.;
                        match section {
                            Section::General => {
                                ui.label(tr("Appearance", "外观"));
                                themes(ui, &mut self.appearance);
                                ui.separator();
                                let (mut language, locked) = self.language.current();
                                let old = language;
                                row(ui, tr("Language", "语言"), |ui| {
                                    ui.add_enabled_ui(!locked, |ui| {
                                        workspace::field_combo(
                                            ui,
                                            "settings-lang",
                                            164.,
                                            language.label(),
                                            |ui| {
                                                for option in Language::OPTIONS {
                                                    workspace::field_option(
                                                        ui,
                                                        &mut language,
                                                        option,
                                                        option.label(),
                                                    )
                                                }
                                            },
                                            true,
                                        )
                                    });
                                });
                                if old != language {
                                    self.select_language(ctx, language);
                                }
                                ui.separator();
                                row(
                                    ui,
                                    tr("Open PDFs in the same window", "在同一窗口中打开 PDF"),
                                    |ui| {
                                        let on = crate::instance::enabled();
                                        if toggle(ui, on) {
                                            if let Err(error) = crate::instance::set_enabled(!on) {
                                                self.error = Some(error.to_string());
                                                close = true
                                            }
                                        }
                                    },
                                );
                                ui.add_space(-6.);
                                ui.colored_label(
                                    palette.secondary_label,
                                    if crate::instance::enabled() {
                                        tr(
                                            "Open files from the file manager in new tabs.",
                                            "从文件管理器打开的 PDF 将显示在新标签页中。",
                                        )
                                    } else {
                                        tr(
                                            "Open files from the file manager in separate windows.",
                                            "从文件管理器打开的 PDF 将显示在独立窗口中。",
                                        )
                                    },
                                );
                                ui.separator();
                                row(ui, tr("Default PDF reader", "默认 PDF 阅读器"), |ui| {
                                    if workspace::dialog_button(
                                        ui,
                                        tr("Set as default", "设为默认"),
                                        false,
                                        self.association.is_none(),
                                    )
                                    .clicked()
                                    {
                                        close = true;
                                        self.start_association(ctx);
                                    }
                                });
                            }
                            Section::Reading => {
                                ui.label(tr("Page layout", "阅读布局"));
                                ui.scope(|ui| page_layout_options(ui, &mut self.page_layout));
                                ui.separator();
                                row(
                                    ui,
                                    tr("Show tools sidebar when reading", "阅读时显示工具侧栏"),
                                    |ui| {
                                        if toggle(ui, self.preferred_rail_visible) {
                                            self.preferred_rail_visible = !self.preferred_rail_visible;
                                            self.rail_visible = self.documents.is_empty()
                                                || self.preferred_rail_visible;
                                        }
                                    },
                                );
                            }
                            Section::About => {
                                close |= self.about.settings_panel(ui);
                            }
                        }
                    });
                close |= workspace::dialog_close(ui, bounds);
            });
        self.settings = (!close && !workspace::dialog_escape(&modal)).then_some(section);
    }
}

fn row(ui: &mut Ui, title: &str, control: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(30.);
        ui.label(title);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
}

fn toggle(ui: &mut Ui, on: bool) -> bool {
    let (r, res) = ui.allocate_exact_size(vec2(40., 22.), Sense::click());
    let p = Palette::new(ui.ctx());
    let t = ui.ctx().animate_bool(res.id, on);
    ui.painter()
        .rect_filled(r, 11, if on { p.primary } else { p.secondary_label });
    ui.painter().circle_filled(
        r.left_center() + vec2(11. + 18. * t, 0.),
        9.,
        Color32::WHITE,
    );
    workspace::button_focus(ui, &res, 11);
    res.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn themes(ui: &mut Ui, appearance: &mut Theme) {
    let p = Palette::new(ui.ctx());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.;
        let w = (ui.available_width() - 28.) / 3.;
        for (theme, label) in [
            (Theme::Light, tr("Light", "浅色")),
            (Theme::Dark, tr("Dark", "深色")),
            (Theme::System, tr("System", "跟随系统")),
        ] {
            let (rect, res) = ui.allocate_exact_size(vec2(w, 111.), Sense::click());
            if res.clicked() {
                *appearance = theme;
                appearance::apply(ui.ctx(), theme);
            }
            let active = *appearance == theme;
            let r = Rect::from_min_size(rect.min, vec2(w, 84.)).shrink(2.);
            for dark in [false, true] {
                let mut clip = r;
                if theme == Theme::System {
                    if dark {
                        clip.min.x = r.center().x
                    } else {
                        clip.max.x = r.center().x
                    }
                } else if (theme == Theme::Dark) != dark {
                    continue;
                }
                let painter = ui.painter().with_clip_rect(clip);
                let palette = Palette::for_dark_mode(dark);
                painter.rect_filled(r, 6, palette.reader);
                painter.rect_filled(
                    Rect::from_min_size(r.min, vec2(r.width(), 16.)),
                    egui::CornerRadius {
                        nw: 6,
                        ne: 6,
                        ..Default::default()
                    },
                    palette.panel,
                );
                for x in [7., 13., 19.] {
                    painter.circle_filled(r.min + vec2(x, 8.), 1.6, palette.secondary_label);
                }
                let paper = Rect::from_center_size(r.center() + vec2(0., 8.), vec2(68., 54.));
                painter.rect_filled(paper, 1, palette.paper);
                painter.rect_filled(
                    Rect::from_min_size(paper.min + vec2(5., 5.), vec2(36., 3.)),
                    1,
                    palette.label,
                );
                let cover = paper.min + vec2(5., 12.);
                painter.rect_filled(
                    Rect::from_min_size(cover, vec2(58., 30.)),
                    0,
                    Color32::from_rgb(232, 166, 118),
                );
                painter.circle_filled(cover + vec2(43., 11.), 6., Color32::from_rgb(255, 240, 200));
                painter.rect_filled(
                    Rect::from_min_size(cover + vec2(0., 19.), vec2(58., 11.)),
                    0,
                    Color32::from_rgb(36, 105, 105),
                );
                for (h, col) in [
                    (0., Color32::from_rgb(167, 62, 36)),
                    (7., Color32::from_rgb(21, 64, 68)),
                ] {
                    painter.add(egui::Shape::convex_polygon(
                        vec![
                            cover + vec2(0., 6. + h),
                            cover + vec2(19., 11. + h),
                            cover + vec2(43. - h * 2., 30.),
                            cover + vec2(0., 30.),
                        ],
                        col,
                        Stroke::NONE,
                    ));
                }
                painter.hline(
                    paper.left() + 5. ..=paper.right() - 16.,
                    paper.bottom() - 6.,
                    Stroke::new(1., palette.rule),
                );
            }
            let ink = if active || res.hovered() {
                p.accent
            } else {
                p.rule
            };
            ui.painter().rect_stroke(
                r,
                6,
                Stroke::new(if active { 2. } else { 1. }, ink),
                egui::StrokeKind::Outside,
            );
            if active {
                let c = r.right_top() + vec2(-11., 11.);
                ui.painter().circle_filled(c, 8., p.accent);
                let stroke = Stroke::new(1.5, p.paper);
                ui.painter()
                    .line_segment([c + vec2(-4., 0.), c + vec2(-1., 3.)], stroke);
                ui.painter()
                    .line_segment([c + vec2(-1., 3.), c + vec2(4., -3.)], stroke);
            }
            ui.painter().text(
                rect.center_bottom(),
                Align2::CENTER_BOTTOM,
                label,
                egui::FontId::proportional(13.),
                if active { p.accent } else { p.label },
            );
            workspace::button_focus(ui, &res, 6);
        }
    });
}

#[test]
fn preferences_fit_minimum_window_and_keep_theme_choices_visible() {
    let ctx = egui::Context::default();
    crate::localization::install_fonts(&ctx);
    workspace::install_styles(&ctx);
    ctx.all_styles_mut(|style| style.animation_time = 0.);
    let mut reader = Reader::new(Err("layout only"), VecDeque::new(), None, &ctx);
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(680., 470.));
    for theme in [Theme::Dark, Theme::Light] {
        appearance::apply(&ctx, theme);
        reader.appearance = theme;
        for (section, expected) in [
            (
                Section::General,
                vec![
                    tr("Light", "浅色"),
                    tr("Dark", "深色"),
                    tr("System", "跟随系统"),
                    tr("Set as default", "设为默认"),
                ],
            ),
            (
                Section::Reading,
                vec![
                    tr("Page layout", "阅读布局"),
                    tr("Show tools sidebar when reading", "阅读时显示工具侧栏"),
                ],
            ),
            (
                Section::About,
                vec![
                    tr("Check for updates", "检查更新"),
                    tr("Website", "官网首页"),
                    tr("Feedback", "问题反馈"),
                ],
            ),
        ] {
            reader.settings = Some(section);
            let mut draw = || {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        max_texture_side: Some(4096),
                        ..Default::default()
                    },
                    |ctx| reader.show_settings(ctx),
                )
            };
            draw();
            let frame = draw();
            let border = Palette::new(&ctx).selected_border;
            assert!(frame.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(r) if r.stroke.color==border && r.rect.height()==32. && r.stroke.width==1.)));
            if section == Section::Reading {
                let palette = Palette::new(&ctx);
                let circles = frame
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Circle(c) if c.radius == 5.5 => Some(c.stroke.color),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                assert_eq!(circles.iter().filter(|&&c| c == palette.accent).count(), 1);
                assert_eq!(
                    circles
                        .iter()
                        .filter(|&&c| c == palette.secondary_label)
                        .count(),
                    2
                );
            }
            for name in expected {
                assert!(
                    frame.shapes.iter().any(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == name => s
                            .clip_rect
                            .intersect(screen)
                            .expand(1.)
                            .contains_rect(t.visual_bounding_rect()),
                        _ => false,
                    }),
                    "missing or clipped {name}"
                );
            }
        }
    }
}
