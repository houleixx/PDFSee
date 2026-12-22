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
        ImageLayout::fit(width, height, page_width, page_height, margin)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum InsertPaper {
    Original,
    Fixed { width: f64, height: f64 },
}

impl InsertPaper {
    pub fn layout(self, width: f64, height: f64) -> ImageLayout {
        match self {
            Self::Original => Paper::Original.layout(width, height),
            Self::Fixed {
                width: w,
                height: h,
            } => ImageLayout::fit(width, height, w, h, 24.0),
        }
    }
}

impl From<Paper> for InsertPaper {
    fn from(paper: Paper) -> Self {
        match paper {
            Paper::Original => Self::Original,
            fixed => {
                let size = fixed.layout(1., 1.);
                Self::Fixed {
                    width: size.page_width,
                    height: size.page_height,
                }
            }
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

impl ImageLayout {
    fn fit(width: f64, height: f64, page_width: f64, page_height: f64, margin: f64) -> Self {
        let margin = margin.min(page_width.min(page_height) * 0.2);
        let scale =
            ((page_width - 2.0 * margin) / width).min((page_height - 2.0 * margin) / height);
        let (width, height) = (width * scale, height * scale);
        Self {
            page_width,
            page_height,
            width,
            height,
            x: (page_width - width) / 2.0,
            y: (page_height - height) / 2.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_sheet_fits_a_large_portrait_or_landscape_without_cropping() {
        let paper = InsertPaper::Fixed {
            width: 595.28,
            height: 841.89,
        };
        for (w, h) in [(4000., 3000.), (3000., 4000.)] {
            let a = paper.layout(w, h);
            assert_eq!((a.page_width, a.page_height), (595.28, 841.89));
            assert!((a.width / a.height - w / h).abs() < 1e-9);
            assert!(a.x >= 24. - 1e-9 && a.y >= 24. - 1e-9);
        }
        let a = InsertPaper::Fixed {
            width: 10.,
            height: 8.,
        }
        .layout(400., 300.);
        assert!(a.width > 0. && a.height > 0.);
    }
}
