use super::{message, Request};
use crate::{localization::tr, workspace};
use eframe::egui;
use pdfsee::child_process::Process;
use std::{
    fs::File,
    io::{Read, Seek},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct QueuePicker {
    state: QueueState,
    manual: bool,
}

#[derive(Default)]
enum QueueState {
    #[default]
    Idle,
    Loading(Receiver<Result<Vec<String>, String>>),
    Ready(Result<Vec<String>, String>),
}

impl QueuePicker {
    fn refresh(&mut self, context: &egui::Context) {
        let (send, receive) = mpsc::sync_channel(1);
        let context = context.clone();
        self.state = match std::thread::Builder::new()
            .name("pdfsee-printer-discovery".into())
            .spawn(move || {
                let _ = send.send(list_with(&cups_command("lpstat")));
                context.request_repaint();
            }) {
            Ok(_) => QueueState::Loading(receive),
            Err(error) => QueueState::Ready(Err(error.to_string())),
        };
    }

    pub fn show(&mut self, ui: &mut egui::Ui, queue: &mut String) {
        if matches!(self.state, QueueState::Idle) {
            self.refresh(ui.ctx());
        }
        if let QueueState::Loading(receiver) = &self.state {
            match receiver.try_recv() {
                Ok(result) => self.state = QueueState::Ready(result),
                Err(TryRecvError::Disconnected) => {
                    self.state = QueueState::Ready(Err(tr(
                        "Printer discovery ended unexpectedly.",
                        "打印机查询意外结束。",
                    )
                    .into()))
                }
                Err(TryRecvError::Empty) => {}
            }
        }

        let default = tr("System default", "系统默认");
        let mut refresh = false;
        let palette = workspace::Palette::new(ui.ctx());
        ui.spacing_mut().interact_size.y = 33.;
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(tr("Print", "打印")).strong().size(23.));
            if matches!(self.state, QueueState::Loading(_)) {
                ui.spinner();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                refresh = ui
                    .add_enabled(
                        !matches!(self.state, QueueState::Loading(_)),
                        egui::Button::new(
                            egui::RichText::new(tr("Refresh printers", "刷新打印机"))
                                .color(palette.accent),
                        )
                        .frame(false),
                    )
                    .clicked();
            });
        });
        ui.spacing_mut().interact_size.y = 36.;
        ui.add_space(2.);
        let origin = ui.next_widget_position();
        let manual = tr("Enter queue name…", "输入队列名称…");
        let label = if self.manual {
            manual
        } else if queue.is_empty() {
            default
        } else {
            queue.as_str()
        };
        workspace::print_dropdown(
            ui,
            "print-queue",
            label.to_owned(),
            |ui| {
                if ui
                    .selectable_label(queue.is_empty() && !self.manual, default)
                    .clicked()
                {
                    queue.clear();
                    self.manual = false;
                }
                if let QueueState::Ready(Ok(queues)) = &self.state {
                    for name in queues {
                        if ui
                            .selectable_label(queue == name && !self.manual, name)
                            .clicked()
                        {
                            queue.clone_from(name);
                            self.manual = false;
                        }
                    }
                }
                if ui.selectable_label(self.manual, manual).clicked() {
                    self.manual = true;
                }
            },
            43.,
            41.,
        );
        let icon = workspace::texture(ui.ctx(), workspace::toolbar_icon!("printer"));
        ui.painter().image(
            icon.id(),
            egui::Rect::from_min_size(origin + egui::vec2(13., 13.), egui::Vec2::splat(17.)),
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
            palette.label,
        );
        if self.manual {
            ui.add(
                egui::TextEdit::singleline(queue).hint_text(crate::workspace::field_hint(
                    ui,
                    tr("CUPS queue name", "CUPS 队列名称"),
                )),
            );
        }
        match &self.state {
            QueueState::Ready(Ok(queues)) if queues.is_empty() => {
                ui.label(tr("No printers were found.", "未发现打印机。"));
            }
            QueueState::Ready(Err(error)) => {
                ui.label(error);
            }
            _ => {}
        }
        if refresh {
            self.refresh(ui.ctx());
        }
    }
}

fn cups_command(name: &str) -> PathBuf {
    let system = Path::new("/usr/bin").join(name);
    if system.is_file() {
        system
    } else {
        Path::new("/bin").join(name)
    }
}

fn valid_queue(name: &str) -> bool {
    !name.is_empty() && !name.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn list_with(program: &Path) -> Result<Vec<String>, String> {
    const LIMIT: u64 = 128 * 1024;
    let mut output = tempfile::tempfile().map_err(message)?;
    let stdout: File = output.try_clone().map_err(message)?;
    let mut command = Command::new(program);
    command
        .arg("-e")
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(Stdio::null());
    let mut child = Process::start(&mut command).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            tr(
                "Printer list unavailable. Install the CUPS client.",
                "无法列出打印机，请安装 CUPS 客户端。",
            )
            .to_owned()
        } else {
            error.to_string()
        }
    })?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = child.try_wait().map_err(message)? {
            if !status.success() {
                return Err(tr("CUPS could not list printers.", "CUPS 无法列出打印机。").into());
            }
            break;
        }
        if Instant::now() >= deadline || output.metadata().map_err(message)?.len() > LIMIT {
            return Err(tr(
                "CUPS did not provide a printer list in time.",
                "CUPS 未能及时返回打印机列表。",
            )
            .into());
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    output.rewind().map_err(message)?;
    let mut bytes = Vec::new();
    output
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(message)?;
    if bytes.len() as u64 > LIMIT {
        return Err(tr(
            "The CUPS printer list is too large.",
            "CUPS 打印机列表过大。",
        )
        .into());
    }
    let mut queues = String::from_utf8_lossy(&bytes)
        .lines()
        .map(str::trim)
        .filter(|name| valid_queue(name))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    queues.sort_unstable();
    queues.dedup();
    Ok(queues)
}

pub(super) fn submit(
    title: &str,
    queue: &str,
    request: &Request,
    path: &Path,
) -> Result<(), String> {
    submit_with(&cups_command("lp"), title, queue, request, path)
}

fn submit_with(
    program: &Path,
    title: &str,
    queue: &str,
    request: &Request,
    path: &Path,
) -> Result<(), String> {
    let mut command = Command::new(program);
    let queue = queue.trim();
    if !queue.is_empty() {
        if !valid_queue(queue) {
            return Err("Enter a CUPS printer queue name without spaces.".into());
        }
        command.arg("-d").arg(queue);
    }
    let mut diagnostic = tempfile::tempfile().map_err(message)?;
    let stderr: File = diagnostic.try_clone().map_err(message)?;
    command
        .arg("-t")
        .arg(title)
        .arg("-o")
        .arg(format!("media={}", request.paper.cups_media()));
    if request.landscape {
        command.args(["-o", "orientation-requested=4"]);
    }
    use pdfsee::print_layout::Sides;
    command.args([
        "-o",
        match request.output.sides {
            Sides::Long => "sides=two-sided-long-edge",
            Sides::Short => "sides=two-sided-short-edge",
            _ => "sides=one-sided",
        },
    ]);
    command
        .args(["-o", "print-scaling=none", "--"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr);
    let mut child = Process::start(&mut command).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "CUPS printing is unavailable. Install the lp client and configure a printer."
                .to_owned()
        } else {
            error.to_string()
        }
    })?;
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(status) = child.try_wait().map_err(message)? {
            break status;
        }
        if Instant::now() >= deadline {
            return Err(
                "CUPS did not confirm submission in time. Check the print queue before retrying."
                    .into(),
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if status.success() {
        return Ok(());
    }
    diagnostic.rewind().map_err(message)?;
    let mut bytes = Vec::new();
    diagnostic
        .take(2048)
        .read_to_end(&mut bytes)
        .map_err(message)?;
    let diagnostic = String::from_utf8_lossy(&bytes);
    let detail = diagnostic.trim();
    if detail.is_empty() {
        Err(format!("CUPS rejected the print job ({status})."))
    } else {
        Err(format!("CUPS rejected the print job. {detail}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::printing::Paper;
    use pdfsee::print_layout::Options;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn discovers_cups_printers_and_keeps_queue_instances() {
        let folder = tempfile::tempdir().unwrap();
        let binary = folder.path().join("lpstat");
        std::fs::write(
            &binary,
            br#"#!/bin/sh
[ "$1" = -e ] || exit 1
printf '%s\n' upstairs 'office/duplex' upstairs 'invalid name'
"#,
        )
        .unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(list_with(&binary).unwrap(), ["office/duplex", "upstairs"]);
        assert!(list_with(&folder.path().join("missing")).is_err());
    }

    #[test]
    fn sends_pdf_and_selected_cups_options_without_using_a_real_printer() {
        let temp = tempfile::tempdir().unwrap();
        let executable = temp.path().join("assert-lp");
        std::fs::write(
            &executable,
            br#"#!/bin/sh
set -eu
test "$1" = -d
test "$2" = 'example/instance'
test "$3" = -t
test "$4" = '- Document name'
test "$5" = -o
test "$6" = 'media=letter'
test "$7" = -o
test "$8" = 'orientation-requested=4'
test "$9" = -o
shift 9
test "$1" = 'sides=one-sided'
test "$2" = -o
shift 2
test "$1" = 'print-scaling=none'
test "$2" = --
shift 2
grep -q '^%PDF-' "$1"
"#,
        )
        .unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = temp.path().join("prepared.pdf");
        std::fs::write(&output, b"%PDF-test").unwrap();
        let request = Request {
            pages: vec![0],
            output: Default::default(),
            paper: Paper::Letter,
            landscape: true,
            options: Options::default(),
        };
        submit_with(
            &executable,
            "- Document name",
            "example/instance",
            &request,
            &output,
        )
        .unwrap();
        assert!(submit_with(
            &executable,
            "- Document name",
            "invalid queue",
            &request,
            &output
        )
        .is_err());
    }
}
