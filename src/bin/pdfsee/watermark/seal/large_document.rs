//! Opt-in end-to-end PDFium timings. Run in release mode with --nocapture.
use super::*;
use std::time::Instant;

#[test]
#[ignore = "large PDFium fixtures; run serially in release mode"]
fn large_document_seal_workflow() {
    let engine = pdf::test_engine();
    let dir = tempfile::tempdir().unwrap();
    let ctx = Context::default();
    crate::localization::install_fonts(&ctx);
    workspace::install_styles(&ctx);
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.;
    for count in [100u16, 500, 1000, 2001] {
        let path = dir.path().join(format!("input-{count}.pdf"));
        let output = dir.path().join(format!("output-{count}.pdf"));
        let mut fixture = engine.create_new_pdf().unwrap();
        let font = fixture.fonts_mut().helvetica();
        for i in 0..count {
            let mut page = fixture
                .pages_mut()
                .create_page_at_end(PdfPagePaperSize::a4())
                .unwrap();
            page.objects_mut()
                .create_text_object(
                    PdfPoints::new(32.),
                    PdfPoints::new(760.),
                    format!("Section {}", i + 1),
                    font,
                    PdfPoints::new(18.),
                )
                .unwrap();
        }
        fixture.save_to_file(&path).unwrap();
        drop(fixture);
        let source = std::fs::read(&path).unwrap();
        let t = Instant::now();
        let input = pdf::Document::open(engine, &path, None).unwrap();
        let sizes = input.reader_page_sizes();
        let open = ms(t);
        let mut form = Form::seal();
        form.opening = false;
        let pages: Vec<_> = (0..count).collect();
        let layout = form.seal.as_mut().unwrap();
        for i in 0..3 {
            let raster = RgbaImage::from_fn(256, 256, |x, y| {
                Rgba([195, (x / 5) as u8, (y / 5) as u8, 240])
            });
            layout.import(
                Picture {
                    filename: format!("stamp-{i}.png"),
                    thumbnail: None,
                    stamp: Stamp::from_image(DynamicImage::ImageRgba8(raster), 40, 100),
                },
                i > 0,
            );
            layout.update(Seal {
                position: [15, 50, 80][i],
                width: 40,
                grouped: true,
                group: 10,
                rotation: [0, 0, 12][i],
                inset: 6,
                ..Default::default()
            });
        }
        let frame = |form: &mut Form, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1080., 900.),
                    )),
                    max_texture_side: Some(4096),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        form.show(ui, &input, 0, &sizes);
                    });
                },
            )
        };
        let t = Instant::now();
        let first = frame(&mut form, vec![]);
        let preview = ms(t);
        assert!(form.preview.is_some());
        drop(first);
        for _ in 0..10 {
            frame(&mut form, vec![]);
        }
        let ready = ms(t);
        let layout = form.seal.as_ref().unwrap();
        assert_eq!(layout.sheets.len(), 9);
        let view = frame(&mut form, vec![]);
        let grab = view
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Mesh(m)
                    if m.vertices.len() == 4
                        && m.vertices[0].pos.x > 330.
                        && (m.vertices[0].pos.y - m.vertices[1].pos.y).abs() > 0.1 =>
                {
                    Some(s.clip_rect.center())
                }
                _ => None,
            })
            .unwrap();
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Default::default(),
        };
        frame(
            &mut form,
            vec![egui::Event::PointerMoved(grab), button(grab, true)],
        );
        let mut times = Vec::new();
        let mut end = grab;
        for i in 1..=120 {
            end = grab - egui::vec2(0., (i % 48) as f32);
            let t = Instant::now();
            let f = frame(&mut form, vec![egui::Event::PointerMoved(end)]);
            let _ = ctx.tessellate(f.shapes, f.pixels_per_point);
            times.push(ms(t));
        }
        frame(&mut form, vec![button(end, false)]);
        times.sort_by(f64::total_cmp);
        assert!(form.seal.as_ref().unwrap().current().seal.position < 80);
        form.page = count - 1;
        let t = Instant::now();
        frame(&mut form, vec![]);
        let last = ms(t);
        let seal = form.seal.as_ref().unwrap().current().seal;
        let (part, n) = seal.part(count as usize - 1, count as usize);
        assert_eq!(n, if count == 2001 { 2 } else { 10 });
        assert_eq!(form.preview.as_ref().unwrap().page, count - 1 - part as u16);
        form.seal.as_mut().unwrap().stacked = false;
        frame(&mut form, vec![]);
        assert_eq!(form.preview.as_ref().unwrap().page, count - 1);
        eprintln!("pages={count} open_ms={open:.1} first_ms={preview:.1} warm_ms={ready:.1} drag_p50_ms={:.3} drag_p95_ms={:.3} max_ms={:.3} last_ms={last:.1}",times[59],times[113],times[119]);
        let t = Instant::now();
        let snapshot = input.watermark_snapshot().unwrap();
        let plan = form.copy_plan().unwrap();
        let source_path = path.clone();
        let destination = output.clone();
        let mut job = crate::background::Job::start(
            "Seal",
            Some(output.clone()),
            Some(pages.len()),
            ctx.clone(),
            move |progress| {
                let staged = pdf::Document::from_snapshot(engine, snapshot, None)
                    .map_err(|e| e.to_string())?;
                staged.apply_copy_plan(&plan, &pages, progress)?;
                progress.start_commit()?;
                eprintln!("pages={count} edit_ms={:.1}", ms(t));
                staged.save_edited_copy(&source_path, &destination)?;
                Ok(())
            },
        )
        .unwrap();
        job.wait().unwrap();
        assert_eq!(job.completed(), count as usize);
        let export = ms(t);
        eprintln!(
            "pages={count} total_export_ms={export:.1} output_MiB={:.2}",
            output.metadata().unwrap().len() as f64 / 1048576.
        );
        let saved = pdf::Document::open(engine, &output, None).unwrap();
        assert_eq!(saved.page_count(), count);
        let verify = Instant::now();
        let layers = &form.seal.as_ref().unwrap().layers;
        assert_eq!(layers.len(), 3);
        let mut checked = 0;
        for i in 0..count {
            let page = i + 1;
            let text = saved.page_text(i).unwrap();
            assert_eq!(text, input.page_text(i).unwrap(), "{count} page {page}");
            assert_eq!(text.trim(), format!("Section {page}"));
            assert_eq!(saved.page_size(i).unwrap(), input.page_size(i).unwrap());
            let base = input.render_watermark_preview(i).unwrap();
            let mut actual = saved.render_watermark_preview(i).unwrap();
            assert_eq!(actual.dimensions(), base.dimensions());
            // The last eleven pages of the 2001-page fixture form groups
            // of nine and two. Derive the expected split independently.
            let group = match (count, page) {
                (2001, 1991..=1999) => (i - 1990, 9),
                (2001, 2000..=2001) => (i - 1999, 2),
                _ => (i % 10, 10),
            };
            for (j, layer) in layers.iter().enumerate() {
                assert_eq!(
                    layer.seal.part(i as usize, count as usize),
                    (group.0 as usize, group.1),
                    "{count} page {page} seal {j}"
                );
                let slice = layer
                    .seal
                    .slice(
                        &layer.picture.as_ref().unwrap().stamp,
                        i as usize,
                        count as usize,
                    )
                    .unwrap();
                let ([x, y], patch) = slice.composite(&base, sizes[i as usize], 0, false);
                let mut expected_ink = 0;
                let mut actual_ink = 0;
                let mut matched = 0;
                // The three stamps are disjoint on a white background. Allow
                // two pixels of edge rasterization around each preview patch.
                let left = x.saturating_sub(2);
                let top = y.saturating_sub(2);
                let right = (x + patch.width() + 2).min(base.width());
                let bottom = (y + patch.height() + 2).min(base.height());
                for py in top..bottom {
                    for px in left..right {
                        let pixel = actual.get_pixel_mut(px, py);
                        let expected = patch
                            .get_pixel_checked(px.wrapping_sub(x), py.wrapping_sub(y))
                            .unwrap_or_else(|| base.get_pixel(px, py));
                        let ink = expected[1] < 100;
                        expected_ink += usize::from(ink);
                        actual_ink += usize::from(pixel[1] < 100);
                        if ink
                            && expected
                                .0
                                .iter()
                                .zip(pixel.0)
                                .all(|(a, b)| a.abs_diff(b) < 12)
                        {
                            matched += 1;
                        }
                        *pixel = *base.get_pixel(px, py);
                    }
                }
                assert!(expected_ink>0 && matched*100 >= expected_ink.max(actual_ink)*85,
                    "{count} page {page} seal {j}: matched={matched}, expected={expected_ink}, actual={actual_ink}");
                checked += 1;
            }
            // Compare every remaining pixel, including the printed page number.
            assert!(
                actual.as_raw() == base.as_raw(),
                "{count} page {page}: changes outside seals"
            );
            if page % 500 == 0 {
                eprintln!("verified {page}/{count} pages, {checked} slices");
            }
        }
        assert_eq!(checked, usize::from(count) * 3);
        eprintln!(
            "verified all {count} pages, {checked} slices in {:.0} ms",
            ms(verify)
        );
        assert_eq!(std::fs::read(&path).unwrap(), source);
    }
}
