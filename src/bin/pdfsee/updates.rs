use super::{
    localization::tr,
    update_download::{curl, Package},
    workspace,
};
use eframe::egui;
use semver::Version;
use std::sync::mpsc::{self, Receiver, TryRecvError};

const DEFAULT_REPOSITORY: &str = "houleixx/PDFSee";
const WEBSITE: &str = "https://pdfsee.pages.dev/";
pub(super) const FEEDBACK_URL: &str = "https://pdfsee.pages.dev/feedback";
const RELEASE_MANIFEST: &str = "https://pdfsee.pages.dev/updates/latest.json";
const IGNORE_KEY: &str = "pdfsee.ignored_update_version";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_RESPONSE: usize = 2 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
enum Release {
    Current,
    Available {
        version: Version,
        url: String,
        package: Option<Package>,
    },
}

enum Check {
    Idle,
    Pending(Receiver<Result<Release, String>>),
    Done(Result<Release, String>),
}

pub struct About {
    pub visible: bool,
    ignored: Option<Version>,
    check: Check,
    download_error: Option<String>,
}

impl About {
    pub fn new(context: &egui::Context, storage: Option<&dyn eframe::Storage>) -> Self {
        let mut about = Self::idle(storage);
        about.start(context);
        about
    }

    pub fn idle(storage: Option<&dyn eframe::Storage>) -> Self {
        Self {
            visible: false,
            ignored: storage
                .and_then(|storage| storage.get_string(IGNORE_KEY))
                .and_then(|saved| Version::parse(&saved).ok()),
            check: Check::Idle,
            download_error: None,
        }
    }

    pub fn save(&self, storage: &mut dyn eframe::Storage) {
        if let Some(version) = &self.ignored {
            storage.set_string(IGNORE_KEY, version.to_string());
        }
    }

    pub fn show_download_error(&mut self, error: String) {
        self.visible = true;
        self.download_error = Some(error);
    }

    pub(super) fn check_now(&mut self, context: &egui::Context) {
        self.visible = true;
        if !matches!(self.check, Check::Pending(_)) {
            self.download_error = None;
            self.start(context);
        }
    }

    fn start(&mut self, context: &egui::Context) {
        let repository = update_repository(option_env!("PDFSEE_UPDATE_REPOSITORY"));
        let (send, receive) = mpsc::sync_channel(1);
        let context = context.clone();
        match std::thread::Builder::new()
            .name("pdfsee-update-check".into())
            .spawn(move || {
                let _ = send.send(fetch(repository));
                context.request_repaint();
            }) {
            Ok(_) => self.check = Check::Pending(receive),
            Err(_) => self.check = Check::Done(Err(update_check_error(None).into())),
        }
    }

    fn poll(&mut self, notify: bool) {
        if let Check::Pending(result) = &self.check {
            match result.try_recv() {
                Ok(result) => {
                    if let Ok(Release::Available { version, .. }) = &result {
                        self.visible |= notify && self.ignored.as_ref() != Some(version);
                    }
                    self.check = Check::Done(result);
                }
                Err(TryRecvError::Disconnected) => {
                    self.check = Check::Done(Err(update_check_error(None).into()));
                }
                Err(TryRecvError::Empty) => {}
            }
        }
    }

    pub(super) fn settings_panel(&mut self, ui: &mut egui::Ui) -> bool {
        self.poll(false);
        let palette = workspace::Palette::new(ui.ctx());
        ui.add_space(6.);
        ui.horizontal(|ui| {
            ui.add(workspace::image(ui.ctx(), workspace::LOGO, 54.));
            ui.add_space(6.);
            ui.vertical(|ui| {
                ui.label(egui::RichText::new("PDFSee").size(23.).strong());
                ui.colored_label(
                    palette.secondary_label,
                    format!("{} {VERSION}", tr("Version", "版本")),
                );
            });
        });
        ui.add_space(8.);
        ui.separator();
        let mut open = false;
        ui.horizontal(|ui| {
            ui.set_height(workspace::DIALOG_BUTTON_HEIGHT);
            ui.label(tr("Software updates", "软件更新"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if matches!(self.check, Check::Done(Ok(Release::Available { .. }))) {
                    open = workspace::dialog_button(ui, tr("View update", "查看更新"), true, true)
                        .clicked();
                } else if workspace::dialog_button(
                    ui,
                    tr("Check for updates", "检查更新"),
                    false,
                    !matches!(self.check, Check::Pending(_)),
                )
                .clicked()
                {
                    self.download_error = None;
                    self.start(ui.ctx());
                }
            });
        });
        match &self.check {
            Check::Idle => {
                ui.colored_label(
                    palette.secondary_label,
                    tr(
                        "Check for a newer version of PDFSee.",
                        "检查是否有新版 PDFSee 可用。",
                    ),
                );
            }
            Check::Done(Ok(Release::Available { version, .. })) => {
                ui.colored_label(
                    palette.accent,
                    format!("{} {version}", tr("New version available", "发现新版本")),
                );
            }
            _ => show_check_status(ui, &self.check),
        }
        ui.add_space(6.);
        ui.separator();
        ui.horizontal(|ui| {
            ui.visuals_mut().hyperlink_color = palette.accent;
            ui.hyperlink_to(tr("Website", "官网首页"), WEBSITE);
            ui.add_space(10.);
            ui.hyperlink_to(tr("Feedback", "问题反馈"), FEEDBACK_URL);
        });
        self.visible |= open;
        open
    }

    pub fn show(&mut self, context: &egui::Context) -> Option<Package> {
        self.poll(true);
        if !self.visible {
            return None;
        }
        if let Check::Done(Ok(Release::Available {
            version,
            url,
            package,
        })) = &self.check
        {
            let ignored = self.ignored.as_ref() == Some(version);
            return match update_prompt(
                context,
                version,
                url,
                package.as_ref(),
                ignored,
                self.download_error.as_deref(),
            ) {
                UpdateAction::Dismiss => {
                    self.visible = false;
                    None
                }
                UpdateAction::Ignore => {
                    self.ignored = Some(version.clone());
                    self.visible = false;
                    None
                }
                UpdateAction::Download => {
                    self.download_error = None;
                    package.clone()
                }
                UpdateAction::None => None,
            };
        }
        let mut check_again = false;
        let palette = workspace::Palette::new(context);
        let card = workspace::show_dialog(context, "about-pdfsee", |ui| {
            ui.set_width(388.0);
            ui.horizontal(|ui| {
                ui.add(workspace::image(ui.ctx(), workspace::LOGO, 44.0));
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    workspace::dialog_heading(ui, tr("About PDFSee", "关于 PDFSee"));
                    ui.label(
                        egui::RichText::new(format!("{} {VERSION}", tr("Version", "版本")))
                            .color(palette.secondary_label),
                    );
                });
            });
            ui.add_space(14.0);
            ui.separator();
            ui.add_space(10.0);
            show_check_status(ui, &self.check);
            ui.add_space(14.0);
            ui.separator();
            ui.add_space(8.0);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), workspace::DIALOG_BUTTON_HEIGHT),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.hyperlink_to(tr("Website", "官网首页"), WEBSITE);
                    ui.add_space(4.);
                    ui.hyperlink_to(tr("Feedback", "反馈"), FEEDBACK_URL);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let close = workspace::dialog_button(ui, tr("Close", "关闭"), false, true)
                            .clicked();
                        check_again = workspace::dialog_button(
                            ui,
                            tr("Check for updates", "检查更新"),
                            false,
                            !matches!(self.check, Check::Pending(_)),
                        )
                        .clicked();
                        close
                    })
                    .inner
                },
            )
            .inner
        });
        if card.inner || card.dismissed {
            self.visible = false;
        } else if check_again {
            self.check_now(context);
        }
        None
    }
}

fn show_check_status(ui: &mut egui::Ui, check: &Check) {
    let accent = workspace::Palette::new(ui.ctx()).accent;
    ui.horizontal(|ui| {
        let height = ui
            .spacing()
            .interact_size
            .y
            .max(ui.text_style_height(&egui::TextStyle::Body));
        ui.set_min_height(height);
        match check {
            Check::Idle => {}
            Check::Pending(_) => {
                ui.add(egui::Spinner::new().color(accent));
                ui.colored_label(accent, tr("Checking for updates…", "正在检查更新…"));
            }
            Check::Done(Ok(Release::Current)) => {
                ui.label(tr("You have the latest version.", "当前已是最新版本。"));
            }
            Check::Done(Ok(Release::Available { .. })) => unreachable!(),
            Check::Done(Err(error)) => {
                let text = egui::RichText::new(error).color(accent);
                ui.add(egui::Label::new(text).truncate());
            }
        }
    });
}

pub(super) fn website_download_link(ui: &mut egui::Ui, palette: &workspace::Palette) {
    ui.scope(|ui| {
        ui.visuals_mut().hyperlink_color = palette.accent;
        ui.hyperlink_to(tr("Download from website", "官网下载"), WEBSITE);
    });
}

enum UpdateAction {
    None,
    Dismiss,
    Ignore,
    Download,
}

fn update_prompt(
    context: &egui::Context,
    version: &Version,
    url: &str,
    package: Option<&Package>,
    ignored: bool,
    error: Option<&str>,
) -> UpdateAction {
    let palette = workspace::Palette::new(context);
    let mut action = UpdateAction::None;
    let card = workspace::show_dialog(context, "update-available", |ui| {
        ui.set_width((context.screen_rect().width() - 80.0).clamp(280.0, 388.0));
        ui.horizontal(|ui| {
            ui.add(workspace::image(ui.ctx(), workspace::LOGO, 44.0));
            ui.add_space(6.0);
            ui.vertical(|ui| {
                workspace::dialog_heading(ui, tr("PDFSee update available", "PDFSee 有新版本"));
                ui.colored_label(
                    palette.secondary_label,
                    format!("{} {VERSION} → {version}", tr("Version", "版本")),
                );
            });
        });
        ui.add_space(14.0);
        ui.separator();
        ui.add_space(10.0);
        let description = if package.is_some() {
            tr(
                "Installation starts after the background download finishes.",
                "安装包将在后台下载，完成后启动安装。",
            )
        } else {
            tr(
                "Visit the release page for available installers.",
                "请在发布页查看可用的安装包。",
            )
        };
        ui.horizontal(|ui| {
            ui.label(description);
        });
        if let Some(error) = error {
            ui.add_space(6.0);
            ui.colored_label(ui.visuals().error_fg_color, error);
            website_download_link(ui, &palette);
        }
        ui.add_space(14.0);
        ui.separator();
        ui.add_space(8.0);
        let label = if package.is_none() {
            tr("Open release page", "打开发布页")
        } else if error.is_some() {
            tr("Retry download", "重试下载")
        } else {
            tr("Download and install", "下载并安装")
        };
        let later = tr("Later", "稍后");
        let button_width = workspace::dialog_button_width(ui, label, true)
            + 8.0
            + workspace::dialog_button_width(ui, later, false);
        let width = ui.available_width();
        ui.allocate_ui_with_layout(
            egui::vec2(width, workspace::DIALOG_BUTTON_HEIGHT),
            egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
            |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(12.0, 8.0);
                if package.is_some() {
                    ui.hyperlink_to(tr("Release notes", "发布说明"), url);
                }
                if !ignored && ui.link(tr("Ignore this version", "忽略此版本")).clicked() {
                    action = UpdateAction::Ignore;
                }
                // Wrap both buttons together when the translated links need more room.
                let remaining = ui.available_size_before_wrap().x;
                let row_width = if remaining >= button_width {
                    remaining
                } else {
                    width
                };
                ui.allocate_ui_with_layout(
                    egui::vec2(row_width, workspace::DIALOG_BUTTON_HEIGHT),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if workspace::dialog_button(ui, label, true, true).clicked() {
                            if package.is_some() {
                                action = UpdateAction::Download;
                            } else {
                                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                            }
                        }
                        if workspace::dialog_button(ui, later, false, true).clicked() {
                            action = UpdateAction::Dismiss;
                        }
                    },
                );
            },
        );
    });
    if card.dismissed {
        UpdateAction::Dismiss
    } else {
        action
    }
}

fn update_repository(configured: Option<&str>) -> &str {
    configured
        .filter(|repository| repository_slug(repository))
        .unwrap_or(DEFAULT_REPOSITORY)
}

fn repository_slug(value: &str) -> bool {
    let Some((owner, repo)) = value.split_once('/') else {
        return false;
    };
    [owner, repo].into_iter().all(|part| {
        !part.is_empty()
            && !matches!(part, "." | "..")
            && part
                .bytes()
                .all(|value| value.is_ascii_alphanumeric() || b"-_.".contains(&value))
    })
}

fn fetch(repository: &str) -> Result<Release, String> {
    check_release(
        repository,
        &Version::parse(VERSION).expect("Cargo package version"),
        request,
    )
}

fn check_release(
    repository: &str,
    current: &Version,
    mut get: impl FnMut(&str, &str) -> Result<Vec<u8>, String>,
) -> Result<Release, String> {
    let manifest = (repository == DEFAULT_REPOSITORY)
        .then(|| get(RELEASE_MANIFEST, "5"))
        .and_then(Result::ok)
        .and_then(|body| parse_release(repository, &body, current));
    // Only fall back when the site cannot supply a usable release. Keep a
    // validated release page if GitHub is also unavailable.
    let fallback = match manifest {
        Some(Release::Available { package: None, .. }) | None => manifest,
        Some(release) => return Ok(release),
    };
    let api = format!("https://api.github.com/repos/{repository}/releases/latest");
    get(&api, "15")
        .and_then(|body| {
            parse_release(repository, &body, current)
                .ok_or_else(|| update_check_error(None).to_owned())
        })
        .or_else(|error| fallback.ok_or(error))
}

fn request(url: &str, timeout: &str) -> Result<Vec<u8>, String> {
    let mut command = curl()?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command
        .args([
            "--max-time",
            timeout,
            "--write-out",
            "%{http_code}",
            "--max-filesize",
            "2097152",
            "--header",
            "Accept: application/vnd.github+json",
        ])
        .arg(url)
        .output()
        .map_err(|_| update_check_error(None).to_owned())?;
    // curl versions differ on the exit code for a rejected HTTP request.
    let mut body = output.stdout;
    let status = body.split_off(body.len().saturating_sub(3));
    match status.as_slice() {
        b"403" | b"429" => Err(tr(
            "Update requests are restricted. Please try again later.",
            "更新请求受限，请稍后重试。",
        )
        .into()),
        b"200" if output.status.success() => Ok(body),
        _ => Err(update_check_error(output.status.code()).into()),
    }
}

fn update_check_error(exit_code: Option<i32>) -> &'static str {
    match exit_code {
        Some(5 | 6 | 7) => tr(
            "Can't connect. Check your network and retry.",
            "无法连接更新服务，请检查网络后重试。",
        ),
        Some(28) => tr(
            "The update check timed out. Please try again.",
            "检查更新超时，请重试。",
        ),
        Some(22) => tr(
            "Update service unavailable. Please try again later.",
            "暂时无法访问更新服务，请稍后重试。",
        ),
        _ => tr(
            "Couldn't check for updates. Please try again later.",
            "暂时无法检查更新，请稍后重试。",
        ),
    }
}

fn stable_version(tag: &str) -> Option<Version> {
    let version = Version::parse(tag.strip_prefix('v')?).ok()?;
    (version.pre.is_empty() && version.build.is_empty()).then_some(version)
}

fn parse_release(repository: &str, response: &[u8], current: &Version) -> Option<Release> {
    if response.len() > MAX_RESPONSE {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(response).ok()?;
    if json.get("draft")?.as_bool()? || json.get("prerelease")?.as_bool()? {
        return None;
    }
    let tag = json.get("tag_name")?.as_str()?;
    let version = stable_version(tag)?;
    Some(if version > *current {
        Release::Available {
            version,
            url: format!("https://github.com/{repository}/releases/tag/{tag}"),
            package: Package::for_current_platform(&json, repository, tag),
        }
    } else {
        Release::Current
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn website_manifest_offers_installation_without_github_api() {
        #[cfg(target_os = "linux")]
        if crate::linux_update::formats().is_empty() {
            return;
        }
        let body = include_bytes!("../../../website/updates/latest.json");
        let result = check_release(DEFAULT_REPOSITORY, &Version::new(1, 1, 16), |url, _| {
            assert_eq!(url, RELEASE_MANIFEST);
            Ok(body.to_vec())
        });
        assert!(matches!(
            result,
            Ok(Release::Available {
                package: Some(_),
                ..
            })
        ));
    }

    #[test]
    fn invalid_manifest_digest_retries_github_for_package() {
        let body = include_bytes!("../../../website/updates/latest.json");
        let damaged = String::from_utf8_lossy(body).replace("sha256:", "invalid:");
        let mut requests = Vec::new();
        let result = check_release(DEFAULT_REPOSITORY, &Version::new(1, 1, 16), |url, _| {
            requests.push(url.to_owned());
            Ok(if url == RELEASE_MANIFEST {
                damaged.as_bytes()
            } else {
                body
            }
            .to_vec())
        });
        assert_eq!(
            requests,
            [
                RELEASE_MANIFEST,
                "https://api.github.com/repos/houleixx/PDFSee/releases/latest"
            ]
        );
        assert_eq!(
            result.ok(),
            parse_release(DEFAULT_REPOSITORY, body, &Version::new(1, 1, 16))
        );
    }

    #[test]
    fn current_manifest_skips_github_and_missing_package_preserves_release_page() {
        let current = Version::new(1, 1, 16);
        let result = check_release(DEFAULT_REPOSITORY, &current, |url, _| {
            assert_eq!(url, RELEASE_MANIFEST);
            Ok(br#"{"tag_name":"v1.1.16","draft":false,"prerelease":false}"#.to_vec())
        });
        assert_eq!(result, Ok(Release::Current));
        let result = check_release(DEFAULT_REPOSITORY, &current, |url, _| {
            if url == RELEASE_MANIFEST {
                Ok(
                    br#"{"tag_name":"v1.1.17","draft":false,"prerelease":false,"assets":[]}"#
                        .to_vec(),
                )
            } else {
                Err("rate limited".into())
            }
        });
        assert_eq!(
            result,
            Ok(Release::Available {
                version: Version::new(1, 1, 17),
                url: "https://github.com/houleixx/PDFSee/releases/tag/v1.1.17".into(),
                package: None,
            })
        );
    }

    #[test]
    fn github_handles_invalid_manifests_and_custom_repositories() {
        for repo in [DEFAULT_REPOSITORY, "other/example"] {
            for manifest in [
                Err("offline".to_owned()),
                Ok(b"html".to_vec()),
                Ok(br#"{"tag_name":"v1.2.0-beta"}"#.to_vec()),
                Ok(
                    br#"{"tag_name":"v1.2.0","draft":false,"prerelease":false,"assets":[]}"#
                        .to_vec(),
                ),
            ] {
                let result = check_release(repo, &Version::new(1, 1, 16), |url, _| {
                    if url == RELEASE_MANIFEST {
                        assert_eq!(repo, DEFAULT_REPOSITORY);
                        return manifest.clone();
                    }
                    assert_eq!(
                        url,
                        format!("https://api.github.com/repos/{repo}/releases/latest")
                    );
                    Ok(br#"{"tag_name":"v1.1.16","draft":false,"prerelease":false}"#.to_vec())
                });
                assert_eq!(result, Ok(Release::Current));
            }
        }
    }

    #[test]
    fn update_dialogs_ignore_backdrop_clicks_but_accept_escape() {
        let (_sender, receiver) = mpsc::channel();
        for check in [
            Check::Pending(receiver),
            Check::Done(Ok(Release::Available {
                version: Version::new(2, 0, 0),
                url: String::new(),
                package: None,
            })),
        ] {
            let mut about = About {
                visible: true,
                ignored: None,
                check,
                download_error: None,
            };
            workspace::assert_modal_dismissal(|ctx| {
                assert!(about.show(ctx).is_none());
                about.visible
            });
        }
    }

    #[test]
    fn failed_update_offers_website_without_starting_a_retry() {
        let ctx = egui::Context::default();
        crate::localization::install_fonts(&ctx);
        let frame = |error, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(680., 470.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    let action = update_prompt(
                        ctx,
                        &Version::new(2, 0, 0),
                        "https://github.com/houleixx/PDFSee/releases",
                        None,
                        false,
                        error,
                    );
                    assert!(matches!(action, UpdateAction::None));
                },
            )
        };
        let link = |output: &egui::FullOutput| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text)
                    if text.galley.text() == tr("Download from website", "官网下载") =>
                {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
        };
        frame(None, vec![]);
        assert!(link(&frame(None, vec![])).is_none());
        let error = Some("Update download failed");
        frame(error, vec![]);
        let pos = link(&frame(error, vec![])).unwrap();
        let click = |pressed| {
            frame(
                error,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            )
        };
        click(true);
        let output = click(false);
        assert!(output.platform_output.commands.iter().any(|command|
            matches!(command,egui::OutputCommand::OpenUrl(target) if target.url=="https://pdfsee.pages.dev/")));
    }

    #[test]
    fn about_homepage_and_feedback_links_open_separate_destinations() {
        let ctx = egui::Context::default();
        crate::localization::install_fonts(&ctx);
        workspace::install_styles(&ctx);
        let mut about = About {
            visible: true,
            ignored: None,
            check: Check::Done(Ok(Release::Current)),
            download_error: None,
        };
        let mut frame = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(540., 380.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    about.show(ctx);
                },
            )
        };
        frame(vec![]);
        frame(vec![]);
        let output = frame(vec![]);
        let bounds = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        Some(t.visual_bounding_rect())
                    }
                    _ => None,
                })
                .unwrap()
        };
        let home = bounds(tr("Website", "官网首页"));
        let feedback = bounds(tr("Feedback", "反馈"));
        assert!(home.right() < feedback.left());
        assert!(feedback.right() < bounds(tr("Check for updates", "检查更新")).left());
        for (pos, url) in [(home.center(), WEBSITE), (feedback.center(), FEEDBACK_URL)] {
            let mut click = |pressed| {
                frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ])
            };
            click(true);
            assert!(click(false).platform_output.commands.iter().any(|command|
                matches!(command, egui::OutputCommand::OpenUrl(target) if target.url == url)));
        }
    }

    #[test]
    fn update_status_keeps_the_about_dialog_height_stable() {
        let context = egui::Context::default();
        let _ = context.run(egui::RawInput::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| {
                let heights = [
                    Check::Idle,
                    Check::Pending(mpsc::channel().1),
                    Check::Done(Ok(Release::Current)),
                    Check::Done(Err("Network error ".repeat(100))),
                ]
                .map(|check| {
                    let top = ui.next_widget_position().y;
                    show_check_status(ui, &check);
                    ui.next_widget_position().y - top
                });
                assert!(heights[0] > 0.0);
                assert!(
                    heights.iter().all(|height| *height == heights[0]),
                    "{heights:?}"
                );
            });
        });
    }

    #[test]
    fn update_repository_defaults_to_official_releases_and_accepts_valid_overrides() {
        assert_eq!(update_repository(None), "houleixx/PDFSee");
        assert_eq!(update_repository(Some("")), "houleixx/PDFSee");
        assert_eq!(
            update_repository(Some("https://example.com")),
            "houleixx/PDFSee"
        );
        assert_eq!(update_repository(Some("example/pdfsee")), "example/pdfsee");
    }

    #[test]
    fn update_check_uses_only_new_stable_releases_from_the_configured_repository() {
        let repo = "example/pdfsee";
        assert!(repository_slug(repo));
        for invalid in ["a/..", "../a", "https://github.com/a/b", "a/b?z=1"] {
            assert!(!repository_slug(invalid));
        }
        let current = Version::parse("0.2.9").unwrap();
        for (tag, draft, prerelease, result) in [
            (
                "v0.2.10",
                false,
                false,
                Some(Release::Available {
                    version: Version::parse("0.2.10").unwrap(),
                    url: "https://github.com/example/pdfsee/releases/tag/v0.2.10".into(),
                    package: None,
                }),
            ),
            ("v0.2.8", false, false, Some(Release::Current)),
            ("v0.2.9", false, false, Some(Release::Current)),
            ("v9.0.0", true, false, None),
            ("v9.0.0", false, true, None),
            ("v9.0.0-rc.1", false, false, None),
            ("https://other.example/", false, false, None),
        ] {
            let response = serde_json::json!({
                "tag_name": tag,
                "draft": draft,
                "prerelease": prerelease,
                "html_url": "https://other.example/"
            });
            assert_eq!(
                parse_release(repo, response.to_string().as_bytes(), &current),
                result
            );
        }
    }
}
