//! Chat-only shaped editor. Layout coordinates are visual; all edits are to
//! logical UTF-8, at grapheme boundaries. Other fields keep egui's TextEdit.

use crate::{native_text, signal::palette::*};
use eframe::egui::{self, Event, ImeEvent, Key, Rect, Vec2};
use std::{ops::Range, sync::Arc};
use unicode_segmentation::UnicodeSegmentation as _;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Caret {
    byte: usize,
    /// Prefer the edge after the preceding grapheme at a bidi/wrap boundary.
    trailing: bool,
}

#[derive(Clone)]
struct EditState {
    anchor: Caret,
    head: Caret,
    drag_start: Option<Caret>,
    preedit: Option<String>,
    previous_len: usize,
    undo: egui::util::undoer::Undoer<(String, Caret, Caret)>,
}

impl Default for EditState {
    fn default() -> Self {
        Self {
            anchor: Caret::default(),
            head: Caret::default(),
            drag_start: None,
            preedit: None,
            previous_len: 0,
            undo: egui::util::undoer::Undoer::with_settings(egui::util::undoer::Settings {
                max_undos: 24,
                ..Default::default()
            }),
        }
    }
}

fn caret(byte: usize) -> Caret {
    Caret {
        byte,
        trailing: byte != 0,
    }
}

fn boundary(text: &str, offset: usize) -> usize {
    if offset >= text.len() {
        return text.len();
    }
    text.grapheme_indices(true)
        .map(|(index, _)| index)
        .take_while(|&index| index <= offset)
        .last()
        .unwrap_or(0)
}

impl EditState {
    fn selection(&self) -> Range<usize> {
        self.anchor.byte.min(self.head.byte)..self.anchor.byte.max(self.head.byte)
    }

    fn move_to(&mut self, head: Caret, extend: bool) {
        self.head = head;
        if !extend {
            self.anchor = head;
        }
    }

    fn replace(&mut self, text: &mut String, range: Range<usize>, replacement: &str) {
        let end = range.start + replacement.len();
        text.replace_range(range, replacement);
        // Inserting before a combining character can join the next grapheme.
        let next = if boundary(text, end) == end {
            end
        } else {
            text.grapheme_indices(true)
                .map(|(index, _)| index)
                .find(|&index| index > end)
                .unwrap_or(text.len())
        };
        self.move_to(caret(next), false);
    }

    fn insert(&mut self, text: &mut String, replacement: &str) {
        self.replace(text, self.selection(), replacement);
    }

    fn delete(&mut self, text: &mut String, backwards: bool) {
        let mut range = self.selection();
        if range.is_empty() {
            if backwards {
                range.start = text[..range.start]
                    .grapheme_indices(true)
                    .next_back()
                    .map_or(0, |(i, _)| i);
            } else if let Some(cluster) = text[range.end..].graphemes(true).next() {
                range.end += cluster.len();
            }
        }
        self.replace(text, range, "");
    }

    fn select_word(&mut self, text: &str, offset: usize) {
        let part = text
            .split_word_bound_indices()
            .find(|(start, word)| *start <= offset && offset < *start + word.len());
        if let Some((start, word)) = part.filter(|(_, word)| !word.chars().all(char::is_whitespace))
        {
            self.anchor = Caret {
                byte: start,
                trailing: false,
            };
            self.head = caret(start + word.len());
        }
    }
}

fn layout(ui: &egui::Ui, text: &str, width: f32) -> Arc<native_text::Shaped> {
    native_text::shaped(
        ui.ctx(),
        text,
        &egui::FontId::proportional(14.),
        width,
        None,
        true,
    )
}

fn stops(row: &native_text::EditorRow) -> impl Iterator<Item = (f32, Caret)> + '_ {
    row.cells
        .iter()
        .flat_map(|cell| {
            let rtl = cell.before > cell.after;
            [
                (
                    cell.left,
                    Caret {
                        byte: cell.before,
                        trailing: rtl,
                    },
                ),
                (
                    cell.right,
                    Caret {
                        byte: cell.after,
                        trailing: !rtl,
                    },
                ),
            ]
        })
        .chain(
            row.cells
                .is_empty()
                .then_some((0., caret(row.empty_offset))),
        )
}

fn hit(rows: &[native_text::EditorRow], position: Vec2) -> (Caret, usize) {
    let index = rows.partition_point(|row| row.top + row.height <= position.y);
    let Some(row) = rows.get(index.min(rows.len().saturating_sub(1))) else {
        return (Caret::default(), 0);
    };
    let cursor = closest(row, position.x);
    let byte = row
        .cells
        .iter()
        .find(|cell| cell.left <= position.x && position.x <= cell.right)
        .map_or(cursor.byte, |cell| cell.before.min(cell.after));
    (cursor, byte)
}

fn closest(row: &native_text::EditorRow, x: f32) -> Caret {
    stops(row)
        .min_by(|(a, _), (b, _)| (a - x).abs().total_cmp(&(b - x).abs()))
        .map_or_else(|| caret(row.empty_offset), |(_, cursor)| cursor)
}

fn locate(rows: &[native_text::EditorRow], cursor: Caret) -> Option<(usize, f32)> {
    let mut alternate = None;
    for (index, row) in rows.iter().enumerate() {
        for (x, edge) in stops(row) {
            if edge == cursor {
                return Some((index, x));
            }
            if edge.byte == cursor.byte {
                alternate = Some((index, x));
            }
        }
    }
    alternate
}

fn visual_move(rows: &[native_text::EditorRow], cursor: Caret, key: Key) -> Caret {
    let Some((index, x)) = locate(rows, cursor) else {
        return cursor;
    };
    let row = &rows[index];
    let first = |row: &native_text::EditorRow| stops(row).next().map(|(_, edge)| edge);
    let last = |row: &native_text::EditorRow| stops(row).last().map(|(_, edge)| edge);
    match key {
        Key::Home => first(row),
        Key::End => last(row),
        Key::ArrowLeft => stops(row)
            .filter(|(edge, _)| *edge < x - 0.01)
            .last()
            .map(|(_, edge)| edge)
            .or_else(|| index.checked_sub(1).and_then(|i| last(&rows[i]))),
        Key::ArrowRight => stops(row)
            .find(|(edge, _)| *edge > x + 0.01)
            .map(|(_, edge)| edge)
            .or_else(|| rows.get(index + 1).and_then(first)),
        Key::ArrowUp => index.checked_sub(1).map(|i| closest(&rows[i], x)),
        Key::ArrowDown => rows.get(index + 1).map(|row| closest(row, x)),
        _ => None,
    }
    .unwrap_or(cursor)
}

pub(crate) fn show(
    ui: &mut egui::Ui,
    id: egui::Id,
    text: &mut String,
    height: f32,
    platform_edits: Vec<Event>,
) -> (egui::Response, bool, bool) {
    let id_state = id.with("shaped-editor");
    let mut state: EditState = ui
        .data_mut(|data| data.remove_temp(id_state))
        .unwrap_or_else(|| {
            let end = caret(text.len());
            EditState {
                anchor: end,
                head: end,
                previous_len: text.len(),
                ..Default::default()
            }
        });
    if text.is_empty() && state.previous_len != 0 {
        // Sending clears the draft externally. Don't allow Undo to re-send it.
        state = EditState::default();
    } else {
        state.anchor.byte = boundary(text, state.anchor.byte);
        state.head.byte = boundary(text, state.head.byte);
    }

    let width = ui.available_width().max(1.);
    let was_focused = ui.is_enabled() && ui.memory(|m| m.has_focus(id));
    let mut send = false;
    let mut changed = false;
    let before_head = state.head;
    let mut composing_this_frame = state.preedit.as_ref().is_some_and(|text| !text.is_empty());
    if was_focused {
        let filter = egui::EventFilter {
            horizontal_arrows: true,
            vertical_arrows: true,
            ..Default::default()
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
        let mut events = ui.input(|input| input.filtered_events(&filter));
        events.extend(platform_edits);
        let time = ui.input(|input| input.time);
        state
            .undo
            .feed_state(time, &(text.clone(), state.anchor, state.head));
        let has_commit = events
            .iter()
            .any(|event| matches!(event, Event::Ime(ImeEvent::Commit(_))));
        for event in events {
            match event {
                Event::Ime(ImeEvent::Enabled) => (),
                Event::Ime(ImeEvent::Disabled) => {
                    state.preedit = None;
                }
                Event::Ime(ImeEvent::Preedit(next)) => {
                    composing_this_frame = true;
                    state.preedit = (!next.is_empty()).then_some(next);
                }
                Event::Ime(ImeEvent::Commit(value)) => {
                    composing_this_frame = true;
                    state.preedit = None;
                    if !value.is_empty() {
                        state.insert(text, &value);
                        changed = true;
                    }
                }
                Event::Paste(value) | Event::Text(value) if !value.is_empty() => {
                    state.preedit = None;
                    state.insert(text, &value);
                    changed = true;
                }
                Event::Copy | Event::Cut => {
                    let range = state.selection();
                    if !range.is_empty() {
                        ui.ctx().copy_text(text[range.clone()].to_owned());
                        if matches!(event, Event::Cut) {
                            state.preedit = None;
                            state.replace(text, range, "");
                            changed = true;
                        }
                    }
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    repeat,
                    ..
                } => match key {
                    Key::A if modifiers.command => {
                        state.anchor = Caret::default();
                        state.head = caret(text.len());
                    }
                    Key::Z | Key::Y if modifiers.command && state.preedit.is_none() => {
                        let current = (text.clone(), state.anchor, state.head);
                        let previous = if key == Key::Y || modifiers.shift {
                            state.undo.redo(&current)
                        } else {
                            state.undo.undo(&current)
                        };
                        if let Some((value, anchor, head)) = previous {
                            text.clone_from(value);
                            state.anchor = *anchor;
                            state.head = *head;
                            changed = true;
                        }
                    }
                    Key::Backspace | Key::Delete if state.preedit.is_none() => {
                        state.delete(text, key == Key::Backspace);
                        changed = true;
                    }
                    Key::Enter if !has_commit && !composing_this_frame => {
                        if cfg!(target_os = "android") || modifiers.shift {
                            state.insert(text, "\n");
                            changed = true;
                        } else if modifiers.is_none() && !repeat {
                            send = true;
                        }
                    }
                    Key::ArrowLeft
                    | Key::ArrowRight
                    | Key::ArrowUp
                    | Key::ArrowDown
                    | Key::Home
                    | Key::End
                        if state.preedit.is_none() =>
                    {
                        let shaped = layout(ui, text, width);
                        let next = visual_move(&shaped.editor_rows, state.head, key);
                        state.move_to(next, modifiers.shift);
                    }
                    _ => (),
                },
                _ => (),
            }
        }
        if changed {
            state
                .undo
                .feed_state(time, &(text.clone(), state.anchor, state.head));
        }
    } else {
        state.preedit = None;
    }

    let replaced = state.selection();
    let preview = state
        .preedit
        .as_ref()
        .filter(|value| !value.is_empty())
        .map(|value| {
            let mut draft = text.clone();
            draft.replace_range(replaced.clone(), value);
            (draft, replaced.start..replaced.start + value.len())
        });
    let shown = preview.as_ref().map_or(text.as_str(), |(draft, _)| draft);
    let shaped = (!shown.is_empty()).then(|| layout(ui, shown, width));
    let rows = shaped
        .as_ref()
        .map_or(&[][..], |layout| &layout.editor_rows);
    let content_height = rows.last().map_or(20., |row| row.top + row.height);
    let (_, rect) = ui.allocate_space(egui::vec2(width, height.max(content_height)));
    let sense = if !ui.input(|input| input.has_touch_screen()) || was_focused {
        egui::Sense::click_and_drag()
    } else {
        egui::Sense::click()
    };
    let mut response = ui.interact(rect, id, sense);
    if response.enabled() && preview.is_none() {
        if let Some(position) = ui.input(|input| input.pointer.interact_pos()) {
            let (cursor, byte) = hit(rows, position - rect.min);
            if response.secondary_clicked() || response.double_clicked() {
                response.request_focus();
                state.move_to(cursor, false);
                state.select_word(text, byte);
            } else if response.clicked() {
                response.request_focus();
                let extend = ui.input(|input| input.modifiers.shift);
                state.move_to(cursor, extend);
            } else if response.dragged() {
                response.request_focus();
                let origin = ui.input(|input| input.pointer.press_origin());
                let start = *state.drag_start.get_or_insert_with(|| {
                    origin.map_or(cursor, |position| hit(rows, position - rect.min).0)
                });
                state.anchor = start;
                state.head = cursor;
            }
        }
        if !response.dragged() {
            state.drag_start = None;
        }
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    }
    let focused = response.has_focus() && response.enabled();
    let painter = ui.painter_at(rect);
    if let Some(shaped) = &shaped {
        if focused {
            let selection = preview
                .as_ref()
                .map_or_else(|| state.selection(), |(_, range)| range.clone());
            if !selection.is_empty() {
                for row in rows {
                    for cell in &row.cells {
                        if cell.before.min(cell.after) < selection.end
                            && cell.before.max(cell.after) > selection.start
                        {
                            let from = rect.min + egui::vec2(cell.left, row.top);
                            let size = egui::vec2(cell.right - cell.left, row.height);
                            if preview.is_some() {
                                let bottom = from + egui::vec2(0., size.y - 1.);
                                painter.line_segment(
                                    [bottom, bottom + egui::vec2(size.x, 0.)],
                                    (1., FOCUS()),
                                );
                            } else {
                                painter.rect_filled(
                                    Rect::from_min_size(from, size),
                                    0.,
                                    SELECTED(),
                                );
                            }
                        }
                    }
                }
            }
        }
        native_text::Text::Shaped(shaped.clone(), INK()).paint(&painter, rect.min);
    } else {
        painter.text(
            rect.min,
            egui::Align2::LEFT_TOP,
            "Write a message…",
            egui::FontId::proportional(14.),
            MUTED(),
        );
    }
    if focused {
        let cursor = preview
            .as_ref()
            .map_or(state.head, |(_, range)| caret(range.end));
        let (x, y, line_height) = locate(rows, cursor).map_or((0., 0., 18.), |(index, x)| {
            let row = &rows[index];
            (x.min((width - 1.).max(0.)), row.top, row.height)
        });
        let caret_rect = Rect::from_min_size(
            rect.min + egui::vec2(x, y + 1.),
            egui::vec2(1., line_height - 2.),
        );
        painter.vline(caret_rect.left(), caret_rect.y_range(), (1., FOCUS()));
        ui.output_mut(|out| {
            out.mutable_text_under_cursor = response.hovered();
            out.ime = Some(egui::output::IMEOutput {
                rect,
                cursor_rect: caret_rect,
            });
        });
        if changed || response.gained_focus() || state.head != before_head || preview.is_some() {
            if !ui.clip_rect().contains_rect(caret_rect) {
                ui.scroll_to_rect(caret_rect, None);
            }
        }
    }
    if changed {
        response.mark_changed();
    }
    response.widget_info(|| egui::WidgetInfo::text_edit(ui.is_enabled(), &*text, &*text));
    let selected = !state.selection().is_empty();
    state.previous_len = text.len();
    ui.data_mut(|data| data.insert_temp(id_state, state));
    let send = send && focused && !response.gained_focus();
    (response, send, selected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shaped_carets_stay_at_grapheme_boundaries_and_keep_final_empty_line() {
        let ctx = egui::Context::default();
        let text = "سلام 123 👩🏽‍💻 👨‍👦 e\u{301} नमस्ते 中文\r\n";
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let shaped = native_text::shaped(
                ctx,
                text,
                &egui::FontId::proportional(14.),
                110.,
                None,
                true,
            );
            let rows = &shaped.editor_rows;
            assert!(rows.len() >= 3);
            assert!(rows[0].cells.iter().any(|cell| cell.before > cell.after));
            for visual in rows {
                for (x, cursor) in stops(visual) {
                    assert!(x.is_finite());
                    assert_eq!(boundary(text, cursor.byte), cursor.byte);
                    let (target, _) = hit(rows, egui::vec2(x, visual.top + visual.height / 2.));
                    assert_eq!(boundary(text, target.byte), target.byte);
                    assert!(locate(rows, cursor).is_some());
                }
            }
            assert_eq!(rows.last().unwrap().empty_offset, text.len());
        });
    }

    #[test]
    fn editing_preserves_logical_text_and_deletes_an_entire_emoji() {
        let mut state = EditState::default();
        let mut text = String::from("سلام 123 ");
        state.move_to(caret(text.len()), false);
        state.insert(&mut text, "👩🏽‍💻");
        state.delete(&mut text, true);
        assert_eq!(text, "سلام 123 ");
        state.insert(&mut text, "日本語 e\u{301}\r\n한국어");
        assert_eq!(text, "سلام 123 日本語 e\u{301}\r\n한국어");
        state.select_word(&text, 2);
        assert_eq!(&text[state.selection()], "سلام");
    }
}
