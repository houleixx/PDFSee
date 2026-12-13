use super::*;

impl Reader<'_> {
    pub(super) fn begin_text(
        &mut self,
        ctx: &egui::Context,
        view: PageView,
        at: egui::Pos2,
        create: bool,
    ) -> Result<(), String> {
        let open = &mut self.documents[self.active.unwrap()];
        let points = open
            .orientation
            .displayed_size(open.page_sizes[usize::from(open.page)]);
        let point = (at - view.rect.min) / view.rect.size() * points;
        let basis = open.document.text_matrix(open.page, view, points)?;
        let bytes = open.document.reader_snapshot().map_err(|e| e.to_string())?;
        let password = open.password.as_deref();
        let original =
            text_box::find(&bytes, password, open.page, point, basis).map_err(|e| e.to_string())?;
        let preview = if let Some((key, _)) = &original {
            // Redraw the background without the old text, keeping the live document and undo stack untouched.
            let preview = text_box::write(
                &bytes,
                password,
                open.page,
                text_box::Change {
                    ctx,
                    original: Some(key),
                    replacement: None,
                },
            )
            .map_err(|e| e.to_string())?;
            let doc = pdf::Document::from_snapshot(
                self.engine.map_err(str::to_owned)?,
                preview,
                password,
            )
            .map_err(|e| e.to_string())?;
            Some(load_texture(ctx, &doc, open.page).map_err(|e| e.to_string())?)
        } else if create {
            None
        } else {
            return Ok(());
        };
        open.page_tool = None;
        open.selection.clear();
        open.update_selection_texture(ctx);
        self.text_editor = Some(text_box::Editor::new(
            ctx,
            self.text_style,
            point,
            points,
            basis,
            original,
            preview,
        ));
        ctx.request_repaint();
        Ok(())
    }
    pub(super) fn finish_text(&mut self, ctx: &egui::Context, delete: bool) -> bool {
        let Some(editor) = self.text_editor.take() else {
            return true;
        };
        if !delete && !editor.fits_page() {
            self.error = Some(
                tr(
                    "Text exceeds the page. Widen the box or reduce the font size.",
                    "文字超出页面，请加宽文本框或减小字号。",
                )
                .into(),
            );
            self.text_editor = Some(editor);
            return false;
        }
        if let Some(change) = editor.change(ctx, delete) {
            if let Err(error) = self.apply_edit(ctx, pdf::Edit::TextBox(change)) {
                self.error = Some(error);
                self.text_editor = Some(editor);
                return false;
            }
        }
        self.text_style = editor.item.style;
        ctx.request_repaint();
        true
    }
}
