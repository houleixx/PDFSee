use super::localization::tr;
use eframe::egui::{self, Vec2};

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Zoom {
    #[default]
    Automatic,
    FitPage,
    FitWidth,
    Fixed(f32),
}

impl Zoom {
    pub const PRESET_WIDTH: f32 = 104.;
    const LOGICAL_PIXELS_PER_POINT: f32 = 96.0 / 72.0;
    const PRESETS: [Self; 11] = [
        Self::Automatic,
        Self::FitPage,
        Self::FitWidth,
        Self::Fixed(0.5),
        Self::Fixed(0.75),
        Self::Fixed(1.0),
        Self::Fixed(1.25),
        Self::Fixed(1.5),
        Self::Fixed(2.0),
        Self::Fixed(3.0),
        Self::Fixed(4.0),
    ];

    fn label(self) -> String {
        match self {
            Self::Automatic => tr("Automatic", "自动缩放").into(),
            Self::FitPage => tr("Fit page", "适合整页").into(),
            Self::FitWidth => tr("Fit width", "适合宽度").into(),
            Self::Fixed(factor) => format!("{:.0}%", factor * 100.0),
        }
    }

    pub fn show_presets(&mut self, ui: &mut egui::Ui) {
        let selected = self.label();
        super::workspace::field_combo(
            ui,
            "pdf-zoom",
            Self::PRESET_WIDTH,
            selected,
            |ui| {
                for preset in Self::PRESETS {
                    super::workspace::field_option(ui, self, preset, preset.label());
                }
            },
            false,
        );
    }

    fn base_size(points: Vec2) -> Vec2 {
        points * Self::LOGICAL_PIXELS_PER_POINT
    }

    fn factor(self, viewport: Vec2, points: Vec2) -> f32 {
        let size = Self::base_size(points);
        let width = (viewport.x - 40.0).max(1.0) / size.x;
        let height = (viewport.y - 5.0).max(1.0) / size.y;
        match self {
            Self::Automatic if size.y >= size.x => width.min(1.25),
            Self::Automatic => width.min(height).min(1.25),
            Self::FitPage => width.min(height),
            Self::FitWidth => width,
            Self::Fixed(factor) => factor,
        }
    }

    pub fn size(self, viewport: Vec2, points: Vec2) -> Vec2 {
        Self::base_size(points) * self.factor(viewport, points)
    }

    pub fn adjust(&mut self, viewport: Vec2, points: Vec2, multiplier: f32) {
        if multiplier.is_finite() && multiplier > 0.0 && multiplier != 1.0 {
            *self = Self::Fixed((self.factor(viewport, points) * multiplier).clamp(0.1, 25.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Zoom;
    use eframe::egui::vec2;

    #[test]
    fn fits_portrait_and_landscape_and_freezes_scale_on_manual_zoom() {
        let viewport = vec2(840.0, 505.0);
        let portrait = vec2(600.0, 750.0);
        assert_eq!(
            Zoom::Automatic.size(viewport, portrait),
            vec2(800.0, 1000.0)
        );
        assert_eq!(Zoom::FitPage.size(viewport, portrait), vec2(400.0, 500.0));
        let landscape = vec2(750.0, 600.0);
        assert_eq!(
            Zoom::Automatic.size(viewport, landscape),
            vec2(625.0, 500.0)
        );
        assert_eq!(Zoom::FitWidth.size(viewport, landscape), vec2(800.0, 640.0));

        let mut zoom = Zoom::FitPage;
        zoom.adjust(viewport, portrait, 2.0);
        assert!(zoom == Zoom::Fixed(1.0));
        assert_eq!(zoom.size(viewport * 2.0, portrait), vec2(800.0, 1000.0));
    }
}
