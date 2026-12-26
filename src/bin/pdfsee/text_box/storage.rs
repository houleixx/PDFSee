use super::*;
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use std::error::Error;
type Result<T> = std::result::Result<T, Box<dyn Error>>;
const KEY: &[u8] = b"PDFSeeTextV1";

#[derive(Clone, Copy)]
pub struct Change<'a> {
    pub ctx: &'a egui::Context,
    pub original: Option<&'a str>,
    pub replacement: Option<&'a TextBox>,
}

// Resolve the nearest inherited resources, copying both dictionaries so editing
// a single page can never replace a sibling page's XObjects.
pub(crate) fn resources(doc: &Document, mut page: ObjectId) -> Result<(Dictionary, Dictionary)> {
    for _ in 0..128 {
        let node = doc.get_dictionary(page)?;
        if node.has(b"Resources") {
            let resources = node.get_deref(b"Resources", doc)?.as_dict()?.clone();
            let objects = if resources.has(b"XObject") {
                resources.get_deref(b"XObject", doc)?.as_dict()?.clone()
            } else {
                Dictionary::new()
            };
            return Ok((resources, objects));
        }
        if !node.has(b"Parent") {
            return Ok(Default::default());
        }
        page = node.get(b"Parent")?.as_reference()?;
    }
    Err("Invalid PDF page tree".into())
}

fn invocation(name: &str) -> Vec<u8> {
    format!("\nq /{name} Do Q\n").into_bytes()
}

fn metadata(doc: &Document, id: ObjectId) -> Option<(String, TextBox)> {
    let stream = doc.get_object(id).ok()?.as_stream().ok()?;
    let raw = stream.dict.get(KEY).ok()?.as_str().ok()?;
    if raw.len() > 65536 || stream.content.len() > 1024 {
        return None;
    }
    let (name, item): (String, TextBox) = serde_json::from_slice(raw).ok()?;
    if !name.starts_with("PSText")
        || !name.bytes().all(|b| b.is_ascii_alphanumeric())
        || !item.valid()
        || stream.get_plain_content().ok()? != invocation(&name)
    {
        return None;
    }
    Some((name, item))
}

pub(crate) fn page_id(doc: &Document, index: u16) -> Result<ObjectId> {
    doc.page_iter()
        .nth(index as usize)
        .ok_or_else(|| "Missing PDF page".into())
}

pub fn find(
    snapshot: &[u8],
    password: Option<&str>,
    index: u16,
    point: Vec2,
    basis: [f32; 6],
) -> Result<Option<(String, TextBox)>> {
    if !snapshot.windows(KEY.len()).any(|w| w == KEY) {
        return Ok(None);
    }
    let doc = Document::load_mem_with_password(snapshot, password.unwrap_or_default())?;
    let page = page_id(&doc, index)?;
    let hit = doc
        .get_page_contents(page)
        .into_iter()
        .rev()
        .filter_map(|id| metadata(&doc, id))
        .find(|(_, item)| {
            let [a, b, c, d, x, y] = basis;
            let [u, v, w, z, tx, ty] = item.matrix;
            let dx = x + a * point.x - c * point.y - tx;
            let dy = y + b * point.x - d * point.y - ty;
            let delta = egui::vec2(z * dx - w * dy, v * dx - u * dy) / (u * z - v * w);
            delta.x >= -3.
                && delta.x <= item.width + 3.
                && delta.y >= -3.
                && delta.y <= item.height + 3.
        });
    if let Some((_, item)) = &hit {
        if basis[..4]
            .iter()
            .zip(item.matrix)
            .any(|(a, b)| (a - b).abs() > 0.01)
        {
            return Err(tr(
                "Rotate the page back to edit this text.",
                "请先把页面转回添加文字时的方向再编辑。",
            )
            .into());
        }
    }
    Ok(hit)
}

pub fn write(
    snapshot: &[u8],
    password: Option<&str>,
    index: u16,
    change: Change<'_>,
) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem_with_password(snapshot, password.unwrap_or_default())?;
    let page = page_id(&doc, index)?;
    let (res, mut objects) = resources(&doc, page)?;
    if doc.is_encrypted() {
        return Err("Could not decrypt the document.".into());
    }
    let mut contents = checked_contents(&doc, page)?;
    if let Some(name) = change.original {
        let pos = contents
            .iter()
            .position(|&id| metadata(&doc, id).is_some_and(|(key, _)| key == name))
            .ok_or("The text box is no longer on this page.")?;
        contents.remove(pos);
        objects.remove(name.as_bytes());
    }
    if let Some(item) = change.replacement {
        if !item.valid() {
            return Err(tr(
                "Invalid text box or more than 4096 characters.",
                "文本框无效或文字超过 4096 个字符。",
            )
            .into());
        }
        let (fonts, ops) = font::render(change.ctx, &mut doc, item)?;
        let [a, b, c, d, x, y] = item.matrix;
        let form=doc.add_object(Stream::new(dictionary!{
            "Type"=>"XObject","Subtype"=>"Form",
            "BBox"=>vec![(-3).into(),(-item.height-3.).into(),(item.width+item.style.size as f32).into(),3.into()],
            "Matrix"=>vec![a.into(),b.into(),c.into(),d.into(),x.into(),y.into()],
            "Resources"=>dictionary!{"Font"=>fonts}
        },ops));
        let mut name = format!("PSText{}", form.0);
        while objects.has(name.as_bytes()) {
            name.push('a');
        }
        objects.set(name.clone(), form);
        // Isolate the original page's clipping path and coordinate transforms.
        if !contents.is_empty()
            && !contents.iter().any(|&id| metadata(&doc, id).is_some())
            && change.original.is_none()
        {
            contents.insert(
                0,
                doc.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec())),
            );
            contents.push(doc.add_object(Stream::new(Dictionary::new(), b"\nQ\n".to_vec())));
        }
        let meta = serde_json::to_vec(&(&name, item))?;
        contents.push(doc.add_object(Stream::new(
            dictionary! {KEY=>Object::string_literal(meta)},
            invocation(&name),
        )));
    }
    save_page(doc, page, res, objects, contents, change.original.is_some())
}

pub(crate) fn checked_contents(doc: &Document, page: ObjectId) -> Result<Vec<ObjectId>> {
    let contents = doc.get_page_contents(page);
    let node = doc.get_dictionary(page)?;
    if node.has(b"Contents") {
        let expected = match node.get_deref(b"Contents", doc)? {
            Object::Stream(_) => 1,
            Object::Array(a) => a.len(),
            Object::Null => 0,
            _ => return Err("Invalid page contents".into()),
        };
        if contents.len() != expected {
            return Err("Incomplete page contents".into());
        }
    }
    Ok(contents)
}

pub(crate) fn save_page(
    mut doc: Document,
    page: ObjectId,
    mut res: Dictionary,
    objects: Dictionary,
    contents: Vec<ObjectId>,
    prune: bool,
) -> Result<Vec<u8>> {
    res.set("XObject", objects);
    let page = doc.get_dictionary_mut(page)?;
    page.set("Resources", res);
    page.set(
        "Contents",
        contents
            .into_iter()
            .map(Object::Reference)
            .collect::<Vec<_>>(),
    );
    if prune {
        doc.prune_objects();
    }
    if let Some(state) = doc.encryption_state.take() {
        doc.encrypt(&state)?;
    }
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)?;
    Ok(bytes)
}
