#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Custom,
    Fit,
    Fill,
}

#[derive(Clone, Copy)]
pub struct Options {
    pub rotate: bool,
    pub mode: Mode,
    pub percent: f64,
    pub copies: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            rotate: true,
            mode: Mode::Fit,
            percent: 100.0,
            copies: 1,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub size: Size,
}

pub struct Layout {
    pub cells: Vec<Rect>,
    pub rotate: bool,
    pub scale: f64,
}

pub fn layout(page: Size, sheet: Size, options: Options) -> Layout {
    let copies = options.copies.clamp(1, 16);
    let gap = if copies > 1 {
        8.0_f64.min(sheet.width.min(sheet.height) / 40.0)
    } else {
        0.0
    };
    let mut best = (f64::NEG_INFINITY, 1, copies, sheet, false);
    for columns in 1..=copies {
        let rows = copies.div_ceil(columns);
        let cell = Size {
            width: (sheet.width - gap * (columns - 1) as f64) / columns as f64,
            height: (sheet.height - gap * (rows - 1) as f64) / rows as f64,
        };
        let fit = (cell.width / page.width).min(cell.height / page.height);
        let rotated = (cell.width / page.height).min(cell.height / page.width);
        let rotate = options.rotate && rotated > fit + 0.00001;
        let score = if rotate { rotated } else { fit };
        if score > best.0 {
            best = (score, columns, rows, cell, rotate);
        }
    }
    let (fit, columns, rows, cell, rotate) = best;
    let scale = match options.mode {
        Mode::Custom => options.percent / 100.0,
        Mode::Fit => fit,
        Mode::Fill if rotate => (cell.width / page.height).max(cell.height / page.width),
        Mode::Fill => (cell.width / page.width).max(cell.height / page.height),
    };
    let cells = (0..copies)
        .map(|index| {
            let row = index / columns;
            let row_copies = columns.min(copies - row * columns);
            let row_width = row_copies as f64 * cell.width + (row_copies - 1) as f64 * gap;
            Rect {
                x: (sheet.width - row_width) / 2.0 + (index % columns) as f64 * (cell.width + gap),
                y: (rows - row - 1) as f64 * (cell.height + gap),
                size: cell,
            }
        })
        .collect();
    Layout {
        cells,
        rotate,
        scale,
    }
}
