#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Paper {
    #[default]
    Original,
    A4,
    Letter,
}

impl Paper {
    pub const ALL: [Self; 3] = [Self::Original, Self::A4, Self::Letter];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Original => "Original size",
            Self::A4 => "A4",
            Self::Letter => "US Letter",
        }
    }

    pub fn layout(self, width: f64, height: f64) -> ImageLayout {
        let (page_width, page_height, margin) = match self {
            Self::Original => {
                let scale = 0.75_f64.min(14_400.0 / width.max(height));
                (width * scale, height * scale, 0.0)
            }
            Self::A4 => (595.28, 841.89, 24.0),
            Self::Letter => (612.0, 792.0, 24.0),
        };
        let scale =
            ((page_width - 2.0 * margin) / width).min((page_height - 2.0 * margin) / height);
        let (width, height) = (width * scale, height * scale);
        ImageLayout {
            page_width,
            page_height,
            width,
            height,
            x: (page_width - width) / 2.0,
            y: (page_height - height) / 2.0,
        }
    }
}

pub struct ImageLayout {
    pub page_width: f64,
    pub page_height: f64,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
