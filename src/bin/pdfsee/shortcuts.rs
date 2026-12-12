use eframe::egui::{self, Event, Key, Modifiers};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Present { current: bool },
    Open,
    Print,
    Save,
    SaveCopy,
    SetPassword,
    RemovePassword,
    Find,
    NextMatch,
    PreviousMatch,
    Undo,
    CloseTab,
    CloseWindow,
    JumpPage,
    PreviousTab,
    NextTab,
    PreviousPage,
    NextPage,
    FirstPage,
    LastPage,
    CancelPageTool,
}

fn action(event: &Event, editing_text: bool, macos: bool) -> Option<Action> {
    let Event::Key {
        key,
        modifiers,
        pressed: true,
        repeat,
        ..
    } = *event
    else {
        return None;
    };
    if key == Key::F5 && !repeat {
        if modifiers.matches_exact(Modifiers::NONE) || modifiers.matches_exact(Modifiers::SHIFT) {
            return Some(Action::Present {
                current: modifiers.shift,
            });
        }
    }
    if key == Key::F3 && !macos {
        if modifiers.matches_exact(Modifiers::NONE) {
            return Some(Action::NextMatch);
        }
        if modifiers.matches_exact(Modifiers::SHIFT) {
            return Some(Action::PreviousMatch);
        }
    }
    if modifiers.matches_exact(Modifiers::NONE) && !editing_text {
        return match key {
            Key::PageUp => Some(Action::PreviousPage),
            Key::PageDown => Some(Action::NextPage),
            Key::Home => Some(Action::FirstPage),
            Key::End => Some(Action::LastPage),
            Key::Escape => Some(Action::CancelPageTool),
            _ => None,
        };
    }
    if repeat {
        return None;
    }
    if key == Key::Tab {
        return if modifiers.matches_exact(Modifiers::CTRL | Modifiers::SHIFT) {
            Some(Action::PreviousTab)
        } else if modifiers.matches_exact(Modifiers::CTRL) {
            Some(Action::NextTab)
        } else {
            None
        };
    }
    if modifiers.matches_exact(Modifiers::COMMAND | Modifiers::SHIFT) {
        return match key {
            Key::S => Some(Action::SaveCopy),
            Key::G => Some(Action::PreviousMatch),
            Key::W => Some(Action::CloseTab),
            _ => None,
        };
    }
    if !modifiers.matches_exact(Modifiers::COMMAND) {
        return None;
    }
    match key {
        Key::O => Some(Action::Open),
        Key::P => Some(Action::Print),
        Key::S => Some(Action::Save),
        Key::F => Some(Action::Find),
        Key::G => Some(Action::NextMatch),
        Key::Z if !editing_text => Some(Action::Undo),
        Key::W if macos => Some(Action::CloseWindow),
        Key::W => Some(Action::CloseTab),
        Key::L => Some(Action::JumpPage),
        _ => None,
    }
}

pub fn take(context: &egui::Context, enabled: impl Fn(Action) -> bool) -> Option<Action> {
    let editing_text = context
        .memory(|memory| memory.focused())
        .is_some_and(|id| egui::TextEdit::load_state(context, id).is_some());
    context.input_mut(|input| {
        let (index, command) = input.events.iter().enumerate().find_map(|(index, event)| {
            action(event, editing_text, cfg!(target_os = "macos"))
                .filter(|&command| enabled(command))
                .map(|command| (index, command))
        })?;
        input.events.remove(index);
        Some(command)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn distinguishes_save_copy_window_close_and_text_editing() {
        let cmd = Modifiers::COMMAND;
        let shift = Modifiers::SHIFT;
        assert_eq!(
            action(&key(Key::S, cmd | shift), false, false),
            Some(Action::SaveCopy)
        );
        assert_eq!(
            action(&key(Key::S, cmd | Modifiers::ALT), false, false),
            None
        );
        assert_eq!(
            action(&key(Key::W, cmd), false, true),
            Some(Action::CloseWindow)
        );
        assert_eq!(
            action(&key(Key::W, cmd | shift), false, true),
            Some(Action::CloseTab)
        );
        assert_eq!(
            action(&key(Key::W, cmd), false, false),
            Some(Action::CloseTab)
        );
        assert_eq!(
            action(&key(Key::G, cmd), true, true),
            Some(Action::NextMatch)
        );
        assert_eq!(
            action(&key(Key::F3, shift), true, false),
            Some(Action::PreviousMatch)
        );
        assert_eq!(action(&key(Key::Z, cmd), true, false), None);
        assert_eq!(action(&key(Key::Home, Modifiers::NONE), true, false), None);
        assert_eq!(
            action(&key(Key::Home, Modifiers::NONE), false, false),
            Some(Action::FirstPage)
        );
        assert_eq!(
            action(&key(Key::Tab, Modifiers::CTRL | shift), true, true),
            Some(Action::PreviousTab)
        );
    }
}
