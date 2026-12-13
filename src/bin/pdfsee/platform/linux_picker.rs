use super::{tr, Dialog, Selection};
use ashpd::WindowIdentifier;
use futures_lite::StreamExt;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::collections::HashMap;
use zbus::{
    zvariant::{OwnedObjectPath, OwnedValue, Value},
    Connection, MatchRule, MessageStream,
};

pub(super) fn parent(
    frame: &eframe::Frame,
) -> impl std::future::Future<Output = Option<WindowIdentifier>> + 'static {
    let window = frame.window_handle().ok().map(|handle| handle.as_raw());
    let display = frame.display_handle().ok().map(|handle| handle.as_raw());
    async move { WindowIdentifier::from_raw_handle(&window?, display.as_ref()).await }
}

const PORTAL: &str = "org.freedesktop.portal.Desktop";

// A private connection scopes the portal request to this future. Dropping it
// on cancellation also releases the chooser, independently of other dialogs.
pub(super) async fn choose(dialog: &Dialog, parent: Option<WindowIdentifier>) -> Option<Selection> {
    let bus = Connection::session().await.ok()?;
    let mut options = HashMap::<&str, Value>::new();
    // The in-app modal protects the document and keeps Cancel reachable.
    options.insert("modal", Value::from(false));
    if let Some((label, extensions)) = &dialog.filter {
        let patterns: Vec<_> = extensions
            .iter()
            .map(|ext| (0u32, format!("*.{ext}")))
            .collect();
        options.insert("filters", Value::from(vec![(label.as_str(), patterns)]));
    }
    let (method, title) = if let Some(name) = &dialog.filename {
        options.insert("current_name", Value::from(name.as_str()));
        ("SaveFile", tr("Save", "保存"))
    } else {
        options.insert("multiple", Value::from(dialog.multiple));
        options.insert("directory", Value::from(dialog.folder));
        ("OpenFile", tr("Open", "打开"))
    };
    // Subscribe before sending so even an immediate cancellation is observed.
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(PORTAL)
        .ok()?
        .interface("org.freedesktop.portal.Request")
        .ok()?
        .member("Response")
        .ok()?
        .build();
    let mut replies = MessageStream::for_match_rule(rule, &bus, None).await.ok()?;
    let id = parent.as_ref().map(ToString::to_string).unwrap_or_default();
    let reply = bus
        .call_method(
            Some(PORTAL),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.FileChooser"),
            method,
            &(id, title, options),
        )
        .await
        .ok()?;
    let path: OwnedObjectPath = reply.body().deserialize().ok()?;
    let failed = || {
        tr(
            "Could not read the file selection.",
            "无法读取文件选择结果。",
        )
        .to_owned()
    };
    while let Some(Ok(message)) = replies.next().await {
        if message.header().path() != Some(&path) {
            continue;
        }
        let Ok((status, mut fields)) = message
            .body()
            .deserialize::<(u32, HashMap<String, OwnedValue>)>()
        else {
            break;
        };
        if status == 1 {
            return Some(Ok(Vec::new()));
        }
        if status != 0 {
            break;
        }
        let Some(uris) = fields
            .remove("uris")
            .and_then(|value| Vec::<String>::try_from(value).ok())
        else {
            break;
        };
        return Some(
            uris.iter()
                .map(|uri| {
                    url::Url::parse(uri)
                        .ok()
                        .and_then(|url| url.to_file_path().ok())
                        .ok_or_else(failed)
                })
                .collect(),
        );
    }
    Some(Err(failed()))
}
