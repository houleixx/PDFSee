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

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Parity {
    #[default]
    All,
    Odd,
    Even,
}

pub fn filter_pages(pages: &mut Vec<usize>, parity: Parity, reverse: bool) {
    // PDF indices are zero based. Filter on original page numbers, not range positions.
    pages.retain(|i| match parity {
        Parity::All => true,
        Parity::Odd => i % 2 == 0,
        Parity::Even => i % 2 == 1,
    });
    if reverse {
        pages.reverse();
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Sides {
    #[default]
    Single,
    Long,
    Short,
    Manual,
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Pass {
    #[default]
    Both,
    Front,
    Back {
        reverse: bool,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct Output {
    pub per_side: usize,
    pub copies: usize,
    pub collate: bool,
    pub gray: bool,
    pub sides: Sides,
    pub pass: Pass,
}
impl Default for Output {
    fn default() -> Self {
        Self {
            per_side: 1,
            copies: 1,
            collate: true,
            gray: false,
            sides: Sides::Single,
            pass: Pass::Both,
        }
    }
}
impl Output {
    pub fn faces(self, len: usize) -> usize {
        len.div_ceil(self.per_side)
    }
    pub fn sheets(self, len: usize) -> usize {
        self.faces(len)
            .div_ceil(if self.sides == Sides::Single { 1 } else { 2 })
            * self.copies
    }
    pub fn face(self, pages: &[usize], i: usize) -> &[usize] {
        let start = (i * self.per_side).min(pages.len());
        &pages[start..(start + self.per_side).min(pages.len())]
    }
    // Order physical sheets first so uncollated duplex never pairs two fronts.
    // Pad missing backs between copies to keep subsequent fronts aligned.
    pub fn order(self, len: usize) -> impl DoubleEndedIterator<Item = usize> {
        let duplex = self.sides != Sides::Single;
        let count = self.sheets(len);
        let faces = self.faces(len);
        (0..count).flat_map(move |i| {
            let index = if self.collate {
                i % (count / self.copies)
            } else {
                i / self.copies
            };
            let front = if duplex { index * 2 } else { index };
            let pair = match self.pass {
                Pass::Both => [
                    Some(front),
                    (duplex && (front + 1 < faces || i + 1 < count)).then_some(front + 1),
                ],
                Pass::Front => [Some(front), None],
                Pass::Back { .. } => [(front + 1 < faces).then_some(front + 1), None],
            };
            pair.into_iter().flatten()
        })
    }
    pub fn sequence(self, len: usize) -> impl Iterator<Item = usize> {
        let mut order = self.order(len);
        std::iter::from_fn(move || {
            if self.pass == (Pass::Back { reverse: true }) {
                order.next_back()
            } else {
                order.next()
            }
        })
    }
}

/// Use a stable grid even for a partially populated last side or mixed page sizes.
pub fn slots(area: Rect, n: usize) -> Vec<Rect> {
    if n == 1 {
        return vec![area];
    }
    let (mut cols, mut rows) = match n {
        2 => (1, 2),
        4 => (2, 2),
        6 => (2, 3),
        9 => (3, 3),
        _ => unreachable!(),
    };
    if area.size.width > area.size.height {
        std::mem::swap(&mut cols, &mut rows)
    }
    let gap = 6.;
    let w = (area.size.width + gap) / cols as f64;
    let h = (area.size.height + gap) / rows as f64;
    (0..n)
        .map(|i| Rect {
            x: area.x + (i % cols) as f64 * w,
            y: area.y + (rows - 1 - i / cols) as f64 * h,
            size: Size {
                width: w - gap,
                height: h - gap,
            },
        })
        .collect()
}

#[cfg(test)]
mod output_tests {
    use super::*;
    #[test]
    fn original_numbers() {
        let mut p = crate::pages::parse("6-2, 3, 1", 6).unwrap();
        filter_pages(&mut p, Parity::Odd, true);
        assert_eq!(p, [0, 2, 2, 4]);
        filter_pages(&mut p, Parity::Even, false);
        assert!(p.is_empty());
    }
    #[test]
    fn duplex_copies_and_manual() {
        let mut o = Output {
            sides: Sides::Long,
            per_side: 2,
            copies: 2,
            ..Default::default()
        };
        assert_eq!(o.sheets(5), 4);
        assert_eq!(o.sequence(5).collect::<Vec<_>>(), [0, 1, 2, 3, 0, 1, 2]);
        o.collate = false;
        assert_eq!(o.sequence(5).collect::<Vec<_>>(), [0, 1, 0, 1, 2, 3, 2]);
        o.sides = Sides::Manual;
        o.pass = Pass::Front;
        assert_eq!(o.sequence(5).collect::<Vec<_>>(), [0, 0, 2, 2]);
        o.pass = Pass::Back { reverse: true };
        assert_eq!(o.sequence(10).collect::<Vec<_>>(), [3, 3, 1, 1]);
        assert_eq!(o.sequence(1).count(), 0);
    }
}
