use eframe::egui::{Event, ImeEvent};

pub fn normalize(text: &str, multiline: bool) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if multiline {
        text
    } else {
        text.replace('\n', " ")
    }
}

pub fn commit(events: &mut Vec<Event>, text: String) {
    let newline = text == "\n";
    if text.is_empty() || newline {
        // egui's empty Commit only collapses the selection. Clear the
        // provisional text first so an empty replacement actually deletes it.
        events.push(Event::Ime(ImeEvent::Preedit(String::new())));
        events.push(Event::Ime(ImeEvent::Commit(String::new())));
        if newline {
            // egui ignores a newline inside an IME commit.
            events.push(Event::Paste(text));
        }
    } else {
        events.push(Event::Ime(ImeEvent::Commit(text)));
    }
}

pub fn take_batch(events: &mut Vec<Event>) -> Vec<Event> {
    // egui sorts IME events ahead of other edits while composing. Keep
    // separate compositions and ordinary edits in their original order.
    let end = events
        .iter()
        .enumerate()
        .find_map(|(index, event)| match event {
            Event::Ime(ImeEvent::Enabled) if index > 0 => Some(index),
            Event::Ime(ImeEvent::Commit(_)) => Some(index + 1),
            _ => None,
        });
    if let Some(end) = end {
        events.drain(..end).collect()
    } else {
        std::mem::take(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{self, Context, RawInput};

    #[test]
    fn clipboard_preserves_line_breaks_only_in_multiline_fields() {
        assert_eq!(normalize("one\r\ntwo\rthree\n", false), "one two three ");
        assert_eq!(normalize("one\r\ntwo\rthree\n", true), "one\ntwo\nthree\n");
    }

    #[test]
    fn batches_keep_typing_and_paste_in_order_around_composition() {
        let mut events = vec![
            Event::Paste("a".into()),
            Event::Ime(ImeEvent::Enabled),
            Event::Ime(ImeEvent::Preedit("b".into())),
        ];
        commit(&mut events, "B".into());
        events.push(Event::Paste("c".into()));
        assert_eq!(take_batch(&mut events), vec![Event::Paste("a".into())]);
        assert_eq!(take_batch(&mut events).len(), 3);
        assert_eq!(take_batch(&mut events), vec![Event::Paste("c".into())]);
        assert!(events.is_empty());
    }

    #[test]
    fn empty_composition_commit_removes_provisional_text() {
        let ctx = Context::default();
        let mut text = String::from("prefix ");
        let mut frame = |events, focus| {
            let _ = ctx.run(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let field = ui.text_edit_singleline(&mut text);
                        if focus {
                            field.request_focus();
                        }
                    });
                },
            );
            text.clone()
        };
        frame(vec![], true);
        assert_eq!(
            frame(
                vec![
                    Event::Ime(ImeEvent::Enabled),
                    Event::Ime(ImeEvent::Preedit("draft".into()))
                ],
                false
            ),
            "prefix draft"
        );
        let mut events = Vec::new();
        commit(&mut events, String::new());
        assert_eq!(frame(events, false), "prefix ");
    }
}
