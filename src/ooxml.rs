use std::io::{Cursor, Write};
use zip::{write::SimpleFileOptions, ZipWriter};

const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>";
const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";
const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PRESENTATION: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const DRAWING: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const MIME: &str = "application/vnd.openxmlformats-officedocument";

struct Package(ZipWriter<Cursor<Vec<u8>>>);

impl Package {
    fn new() -> Self {
        Self(ZipWriter::new(Cursor::new(Vec::new())))
    }

    fn entry(&mut self, name: &str, data: impl AsRef<[u8]>) -> Result<(), String> {
        self.0
            .start_file(name, SimpleFileOptions::default())
            .map_err(|error| error.to_string())?;
        self.0
            .write_all(data.as_ref())
            .map_err(|error| error.to_string())
    }

    fn finish(self) -> Result<Vec<u8>, String> {
        self.0
            .finish()
            .map(Cursor::into_inner)
            .map_err(|error| error.to_string())
    }
}

fn links(body: &str) -> String {
    format!(r#"{XML}<Relationships xmlns="{PACKAGE}/relationships">{body}</Relationships>"#)
}

fn relationship(id: usize, kind: &str, target: &str) -> String {
    format!(r#"<Relationship Id="rId{id}" Type="{OFFICE}/{kind}" Target="{target}"/>"#)
}

fn content_types(body: &str) -> String {
    format!(
        r#"{XML}<Types xmlns="{PACKAGE}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{body}</Types>"#
    )
}

fn override_type(path: &str, kind: &str) -> String {
    format!(r#"<Override PartName="/{path}" ContentType="{MIME}.{kind}+xml"/>"#)
}

fn xml_text(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '\t'
            | '\n'
            | '\r'
            | '\u{20}'..='\u{d7ff}'
            | '\u{e000}'..='\u{fffd}'
            | '\u{10000}'..='\u{10ffff}' => escaped.push(ch),
            _ => {}
        }
    }
    escaped
}

fn word_page_text(page: &str) -> String {
    let mut text = page.replace("\r\n", "\n").replace('\r', "\n");
    text.retain(|ch| !ch.is_ascii_control() || matches!(ch, '\t' | '\n') || ch == '\u{7f}');
    text.truncate(text.trim_end().len());
    text
}

#[cfg(test)]
#[test]
fn word_page_text_preserves_internal_lines_and_removes_disallowed_controls() {
    assert_eq!(
        word_page_text("第一行\r\n第二行\0 & 文本\r\n \n"),
        "第一行\n第二行 & 文本"
    );
    assert_eq!(word_page_text("\u{b} \r"), "");
}

pub fn docx(pages: &[String]) -> Result<Vec<u8>, String> {
    let pages: Vec<_> = pages.iter().map(|page| word_page_text(page)).collect();
    if pages.iter().all(String::is_empty) {
        return Err("所选页面没有可提取的文字。扫描件需要先做 OCR。".into());
    }
    let mut document = format!(r#"{XML}<w:document xmlns:w="{WORD}"><w:body>"#);
    for (index, page) in pages.iter().enumerate() {
        for (row, line) in page.split('\n').enumerate() {
            document.push_str("<w:p>");
            if index > 0 && row == 0 {
                document.push_str("<w:pPr><w:pageBreakBefore/></w:pPr>");
            }
            document.push_str("<w:r><w:t xml:space=\"preserve\">");
            document.push_str(&xml_text(line.trim_end_matches('\r')));
            document.push_str("</w:t></w:r></w:p>");
        }
    }
    document.push_str("<w:sectPr/></w:body></w:document>");
    let mut output = Package::new();
    output.entry(
        "[Content_Types].xml",
        content_types(&override_type(
            "word/document.xml",
            "wordprocessingml.document.main",
        )),
    )?;
    output.entry(
        "_rels/.rels",
        links(&relationship(1, "officeDocument", "word/document.xml")),
    )?;
    output.entry("word/document.xml", document)?;
    output.finish()
}

fn slide_xml(index: usize, width: u32, height: u32, image_width: f64, image_height: f64) -> String {
    let scale = (width as f64 / image_width).min(height as f64 / image_height);
    let cx = (image_width * scale).round() as u32;
    let cy = (image_height * scale).round() as u32;
    let x = (width - cx) / 2;
    let y = (height - cy) / 2;
    format!(
        r#"{XML}<p:sld xmlns:a="{DRAWING}" xmlns:r="{OFFICE}" xmlns:p="{PRESENTATION}">
<p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
<p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>
<p:pic><p:nvPicPr><p:cNvPr id="2" name="PDF {index}" descr="PDF 第 {index} 张幻灯片"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr>
<p:blipFill><a:blip r:embed="rId2"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>
<p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>
</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#
    )
}

pub fn pptx(
    dimensions: &[(f64, f64)],
    mut image: impl FnMut(usize) -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    let (first_width, first_height) = dimensions.first().copied().ok_or("没有可导出的页面。")?;
    let ratio = first_width / first_height;
    let width_inches = 13.333f64.min(10.0 * ratio);
    let width = (width_inches * 914400.0).round() as u32;
    let height = (width_inches / ratio * 914400.0).round() as u32;
    if width < 9144 || height < 9144 {
        return Err("所选页面尺寸不适合幻灯片。".into());
    }

    let mut output = Package::new();
    let mut types = "<Default Extension=\"png\" ContentType=\"image/png\"/>".to_owned();
    for (path, kind) in [
        ("ppt/presentation.xml", "presentationml.presentation.main"),
        (
            "ppt/slideMasters/slideMaster1.xml",
            "presentationml.slideMaster",
        ),
        (
            "ppt/slideLayouts/slideLayout1.xml",
            "presentationml.slideLayout",
        ),
        ("ppt/theme/theme1.xml", "theme"),
    ] {
        types.push_str(&override_type(path, kind));
    }
    output.entry(
        "_rels/.rels",
        links(&relationship(1, "officeDocument", "ppt/presentation.xml")),
    )?;
    output.entry(
        "ppt/theme/theme1.xml",
        include_str!("../resources/ooxml/theme.xml"),
    )?;
    output.entry(
        "ppt/slideMasters/slideMaster1.xml",
        include_str!("../resources/ooxml/slide-master.xml"),
    )?;
    output.entry(
        "ppt/slideLayouts/slideLayout1.xml",
        include_str!("../resources/ooxml/blank-layout.xml"),
    )?;
    output.entry(
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        links(&format!(
            "{}{}",
            relationship(1, "slideLayout", "../slideLayouts/slideLayout1.xml"),
            relationship(2, "theme", "../theme/theme1.xml"),
        )),
    )?;
    output.entry(
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
        links(&relationship(
            1,
            "slideMaster",
            "../slideMasters/slideMaster1.xml",
        )),
    )?;

    let mut presentation_rels = relationship(1, "slideMaster", "slideMasters/slideMaster1.xml");
    let mut slide_ids = String::new();
    let mut total_bytes = 0usize;
    for (index, &(image_width, image_height)) in dimensions.iter().enumerate() {
        let number = index + 1;
        let rel_id = number + 1;
        let slide_path = format!("slides/slide{number}.xml");
        let media_path = format!("media/image{number}.png");
        let id = index + 256;
        let png = image(index)?;
        total_bytes += png.len();
        if total_bytes > 256 * 1024 * 1024 {
            return Err("所选页面的转换数据过大，请缩小页码范围。".into());
        }
        presentation_rels.push_str(&relationship(rel_id, "slide", &slide_path));
        slide_ids.push_str(&format!(r#"<p:sldId id="{id}" r:id="rId{rel_id}"/>"#));
        types.push_str(&override_type(
            &format!("ppt/{slide_path}"),
            "presentationml.slide",
        ));
        output.entry(
            &format!("ppt/{slide_path}"),
            slide_xml(number, width, height, image_width, image_height),
        )?;
        output.entry(&format!("ppt/{media_path}"), png)?;
        output.entry(
            &format!("ppt/slides/_rels/slide{number}.xml.rels"),
            links(&format!(
                "{}{}",
                relationship(1, "slideLayout", "../slideLayouts/slideLayout1.xml"),
                relationship(2, "image", &format!("../{media_path}")),
            )),
        )?;
    }
    output.entry("[Content_Types].xml", content_types(&types))?;
    output.entry("ppt/_rels/presentation.xml.rels", links(&presentation_rels))?;
    output.entry(
        "ppt/presentation.xml",
        format!(
            r#"{XML}<p:presentation xmlns:a="{DRAWING}" xmlns:r="{OFFICE}" xmlns:p="{PRESENTATION}">
<p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst>
<p:sldIdLst>{slide_ids}</p:sldIdLst><p:sldSz cx="{width}" cy="{height}" type="custom"/>
<p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#
        ),
    )?;
    output.finish()
}
