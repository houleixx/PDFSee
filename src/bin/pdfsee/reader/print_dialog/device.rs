use super::*;
use crate::printing::windows::{self, Device};
use std::sync::mpsc::{self, Receiver, TryRecvError};

enum Reply {
    Names(Vec<String>),
    Loaded(Device),
    Area(pdfsee::print_layout::Rect),
}
#[derive(Default)]
pub(super) struct Picker {
    names: Vec<String>,
    selected: String,
    pub device: Option<Device>,
    pub area: Option<pdfsee::print_layout::Rect>,
    key: Option<(Paper, bool, Sides, bool)>,
    pending: Option<Receiver<Result<Reply, String>>>,
    error: Option<String>,
    started: bool,
}
impl Picker {
    fn query(
        &mut self,
        ctx: &egui::Context,
        op: impl FnOnce() -> Result<Reply, String> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.error = None;
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(op());
            ctx.request_repaint();
        });
    }
    fn load(&mut self, ctx: &egui::Context) {
        self.device = None;
        self.area = None;
        self.key = None;
        let name = self.selected.clone();
        self.query(ctx, move || Device::load(name).map(Reply::Loaded));
    }
    pub fn ready(&self) -> bool {
        self.device.is_some()
            && self.area.is_some()
            && self.error.is_none()
            && self.pending.is_none()
    }
    pub fn show(&mut self, ui: &mut Ui, paper: &mut Paper, landscape: &mut bool, out: &mut Output) {
        if !self.started {
            self.started = true;
            self.query(ui.ctx(), || windows::printers().map(Reply::Names));
        }
        if let Some(rx) = &self.pending {
            let result = match rx.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Disconnected) => {
                    Some(Err(tr("Printer query failed", "打印机查询失败").into()))
                }
                Err(TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                self.pending = None;
                match result {
                    Ok(Reply::Names(names)) => {
                        self.names = names;
                        if let Some(first) = self.names.first() {
                            self.selected = first.clone();
                            self.load(ui.ctx());
                        } else {
                            self.error = Some(tr("No printers found", "未找到打印机").into());
                        }
                    }
                    Ok(Reply::Loaded(d)) => {
                        if !d.papers.contains(paper) {
                            if let Some(p) = d.papers.first() {
                                *paper = *p;
                            }
                        }
                        if !d.duplex && matches!(out.sides, Sides::Long | Sides::Short) {
                            out.sides = Sides::Single
                        }
                        out.gray = !d.color;
                        self.device = Some(d);
                    }
                    Ok(Reply::Area(area)) => self.area = Some(area),
                    Err(e) => self.error = Some(e),
                }
            }
        }
        ui.spacing_mut().interact_size.y = 33.;
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr("Print", "打印")).strong().size(23.));
            if self.pending.is_some() {
                ui.spinner();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(d) = &mut self.device {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(tr("Printer properties", "打印机属性"))
                                    .color(Palette::new(ui.ctx()).accent),
                            )
                            .frame(false),
                        )
                        .clicked()
                    {
                        self.key = None;
                        self.error = d.properties(paper, landscape, out).err();
                    }
                }
            });
        });
        ui.spacing_mut().interact_size.y = 36.;
        ui.add_space(2.);
        let previous = self.selected.clone();
        let mut refresh = false;
        let origin = ui.next_widget_position();
        let label = if previous.is_empty() {
            tr("Select printer", "选择打印机")
        } else {
            &previous
        };
        workspace::print_dropdown(
            ui,
            "print-printer",
            label.to_owned(),
            |ui| {
                for name in &self.names {
                    workspace::field_option(ui, &mut self.selected, name.clone(), name);
                }
                ui.separator();
                refresh = ui
                    .button(tr("Refresh printers", "刷新打印机列表"))
                    .clicked();
            },
            43.,
            41.,
        );
        let icon = workspace::texture(ui.ctx(), workspace::toolbar_icon!("printer"));
        ui.painter().image(
            icon.id(),
            egui::Rect::from_min_size(origin + egui::vec2(13., 13.), egui::Vec2::splat(17.)),
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
            Palette::new(ui.ctx()).label,
        );
        if refresh {
            *self = Self::default();
            ui.ctx().request_repaint();
            return;
        }
        if previous != self.selected {
            self.load(ui.ctx())
        }
        self.sync(ui.ctx(), *paper, *landscape, *out);
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
    }
    pub fn sync(&mut self, ctx: &egui::Context, paper: Paper, landscape: bool, out: Output) {
        let key = (paper, landscape, out.sides, out.gray);
        if self.key != Some(key) {
            if let Some(d) = self.device.clone() {
                self.key = Some(key);
                self.area = None;
                self.query(ctx, move || {
                    d.printable(paper, landscape, out).map(Reply::Area)
                });
            }
        }
    }
}
