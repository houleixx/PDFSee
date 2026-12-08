use super::pdf_snapshot::OpenPdf;
use pdfium_render::prelude::Pdfium;
use std::ffi::c_int;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageMove {
    pub from: u16,
    pub to: u16,
}

impl PageMove {
    pub fn from_gap(from: u16, gap: u16) -> Option<Self> {
        let to = if gap > from { gap - 1 } else { gap };
        (from != to).then_some(Self { from, to })
    }

    pub fn relocated(self, page: u16) -> u16 {
        match page {
            page if page == self.from => self.to,
            page if self.from < page && page <= self.to => page - 1,
            page if self.to <= page && page < self.from => page + 1,
            page => page,
        }
    }
}

pub fn reorder(
    engine: &Pdfium,
    snapshot: &[u8],
    password: Option<&str>,
    movement: PageMove,
    count: u16,
) -> Result<Vec<u8>, String> {
    if movement.from >= count || movement.to >= count || movement.from == movement.to {
        return Err("The page move is outside the document or leaves the order unchanged.".into());
    }
    let staged = OpenPdf::load(engine, snapshot, password)?;
    let bindings = staged.bindings;
    let from = c_int::from(movement.from);
    // Moving the existing page object preserves annotation and outline destinations.
    // SAFETY: The staged document is live. The source slice contains the one page being moved.
    let moved =
        unsafe { bindings.FPDF_MovePages(staged.handle, &from, 1, c_int::from(movement.to)) };
    if !bindings.is_true(moved) {
        return Err("PDFium could not move this page.".into());
    }

    staged.save()
}

#[cfg(test)]
mod tests {
    use super::PageMove;

    #[test]
    fn drop_gaps_and_current_page_follow_the_reordered_document() {
        assert_eq!(PageMove::from_gap(1, 1), None);
        assert_eq!(PageMove::from_gap(1, 2), None);
        let down = PageMove::from_gap(0, 4).unwrap();
        assert_eq!(down.to, 3);
        assert_eq!(
            (0..5).map(|page| down.relocated(page)).collect::<Vec<_>>(),
            [3, 0, 1, 2, 4]
        );
        let up = PageMove::from_gap(3, 0).unwrap();
        assert_eq!(
            (0..5).map(|page| up.relocated(page)).collect::<Vec<_>>(),
            [1, 2, 3, 0, 4]
        );
    }
}
