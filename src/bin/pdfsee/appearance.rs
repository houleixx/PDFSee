use super::{localization::tr, menu_style, workspace::toolbar_icon};
use eframe::egui::{self, ThemePreference};

const STORAGE_KEY: &str = "pdfsee.appearance";
const OPTIONS: [ThemePreference; 3] = [
    ThemePreference::System,
    ThemePreference::Light,
    ThemePreference::Dark,
];

fn storage_value(appearance: ThemePreference) -> &'static str {
    match appearance {
        ThemePreference::System => "system",
        ThemePreference::Light => "light",
        ThemePreference::Dark => "dark",
    }
}

pub fn load(storage: Option<&dyn eframe::Storage>) -> ThemePreference {
    storage
        .and_then(|storage| storage.get_string(STORAGE_KEY))
        .and_then(|value| {
            OPTIONS
                .into_iter()
                .find(|&appearance| storage_value(appearance) == value)
        })
        .unwrap_or(ThemePreference::System)
}

pub fn save(appearance: ThemePreference, storage: &mut dyn eframe::Storage) {
    storage.set_string(STORAGE_KEY, storage_value(appearance).into());
}

pub fn apply(context: &egui::Context, appearance: ThemePreference) {
    context.set_theme(appearance);
    apply_window(context, appearance);
}

pub fn apply_window(context: &egui::Context, appearance: ThemePreference) {
    context.send_viewport_cmd(egui::ViewportCommand::SetTheme(match appearance {
        ThemePreference::System => egui::SystemTheme::SystemDefault,
        ThemePreference::Light => egui::SystemTheme::Light,
        ThemePreference::Dark => egui::SystemTheme::Dark,
    }));
}

pub fn menu(ui: &mut egui::Ui, appearance: &mut ThemePreference) {
    menu_style::submenu(
        ui,
        tr("Appearance", "外观"),
        toolbar_icon!("sun-moon"),
        |ui| {
            ui.set_min_width(150.0);
            for option in OPTIONS {
                let label = match option {
                    ThemePreference::System => tr("Follow system", "跟随系统"),
                    ThemePreference::Light => tr("Light", "浅色"),
                    ThemePreference::Dark => tr("Dark", "深色"),
                };
                if menu_style::choice(ui, label, None, *appearance == option).clicked() {
                    *appearance = option;
                    apply(ui.ctx(), option);
                    ui.close_menu();
                }
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Theme;

    #[derive(Default)]
    struct Memory(Option<String>);

    impl eframe::Storage for Memory {
        fn get_string(&self, key: &str) -> Option<String> {
            assert_eq!(key, STORAGE_KEY);
            self.0.clone()
        }

        fn set_string(&mut self, key: &str, value: String) {
            assert_eq!(key, STORAGE_KEY);
            self.0 = Some(value);
        }

        fn flush(&mut self) {}
    }

    #[test]
    fn stores_theme_and_reacts_to_system_changes_only_in_system_mode() {
        let mut storage = Memory::default();
        assert_eq!(load(Some(&storage)), ThemePreference::System);
        let context = egui::Context::default();
        for preference in OPTIONS {
            save(preference, &mut storage);
            assert_eq!(load(Some(&storage)), preference);
            context.set_theme(load(Some(&storage)));
            for system in [Theme::Light, Theme::Dark] {
                let input = egui::RawInput {
                    system_theme: Some(system),
                    ..Default::default()
                };
                let _ = context.run(input, |context| {
                    let expected = match preference {
                        ThemePreference::System => system,
                        ThemePreference::Light => Theme::Light,
                        ThemePreference::Dark => Theme::Dark,
                    };
                    assert_eq!(context.theme(), expected);
                    assert_eq!(context.style().visuals.dark_mode, expected == Theme::Dark);
                });
            }
        }
        assert_eq!(
            load(Some(&Memory(Some("unknown".into())))),
            ThemePreference::System
        );
    }
}
