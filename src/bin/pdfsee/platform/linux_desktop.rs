use eframe::egui::{self, Theme};

pub fn setting(schema: &str, key: &str) -> Option<String> {
    let output = std::process::Command::new("/usr/bin/gsettings")
        .args(["get", schema, key])
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let value = std::str::from_utf8(&output.stdout)
        .ok()?
        .trim()
        .trim_matches('\'');
    (!value.is_empty()).then(|| value.to_owned())
}

pub fn is_deepin(desktop: &str) -> bool {
    desktop
        .split(':')
        .any(|name| name.eq_ignore_ascii_case("Deepin") || name.eq_ignore_ascii_case("DDE"))
}

pub fn is_dde() -> bool {
    static DDE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|value| is_deepin(&value))
    });
    *DDE
}

fn theme_name(name: &str) -> Option<Theme> {
    match name.to_ascii_lowercase().as_str() {
        "deepin" | "deepin-light" => Some(Theme::Light),
        "deepin-dark" => Some(Theme::Dark),
        _ => None,
    }
}

fn read_theme() -> Option<Theme> {
    theme_name(&setting("com.deepin.dde.appearance", "gtk-theme")?)
}

#[derive(Default)]
pub struct DesktopTheme {
    focused: Option<bool>,
    cached: Option<Theme>,
    pending: Option<std::sync::mpsc::Receiver<Option<Theme>>>,
}

impl DesktopTheme {
    // X11 may not report a system theme. Supply only that input, so egui
    // still respects explicit light/dark preferences and native decorations.
    pub fn fill_missing(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if !is_dde() {
            return;
        }
        self.fill_dde_theme(ctx, input);
    }

    fn fill_dde_theme(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if input.system_theme.is_some() {
            return;
        }
        let previous = self.focused.replace(input.focused);
        if previous.is_none() {
            self.cached = read_theme();
        } else if previous == Some(false) && input.focused && self.pending.is_none() {
            // Recheck after returning from Control Center without blocking the UI.
            let (tx, rx) = std::sync::mpsc::channel();
            let ctx = ctx.clone();
            if std::thread::Builder::new()
                .name("desktop-theme".into())
                .spawn(move || {
                    let _ = tx.send(read_theme());
                    ctx.request_repaint();
                })
                .is_ok()
            {
                self.pending = Some(rx);
            }
        }
        if let Some(rx) = self.pending.take() {
            match rx.try_recv() {
                Ok(Some(theme)) => self.cached = Some(theme),
                Err(std::sync::mpsc::TryRecvError::Empty) => self.pending = Some(rx),
                _ => {}
            }
        }
        input.system_theme = self.cached;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dde_theme_is_only_a_fallback() {
        assert!(is_deepin("Deepin"));
        assert!(is_deepin("DDE:Other"));
        assert!(!is_deepin("ubuntu:GNOME"));
        assert_eq!(theme_name("deepin"), Some(Theme::Light));
        assert_eq!(theme_name("deepin-dark"), Some(Theme::Dark));
        assert_eq!(theme_name("unknown"), None);
        let mut theme = DesktopTheme {
            focused: Some(true),
            cached: Some(Theme::Light),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        theme.fill_dde_theme(&ctx, &mut input);
        assert_eq!(input.system_theme, Some(Theme::Light));
        input.system_theme = Some(Theme::Dark);
        theme.fill_dde_theme(&ctx, &mut input);
        assert_eq!(input.system_theme, Some(Theme::Dark));
    }
}
