use crate::share::Message;
use eframe::egui::{self, Color32, RichText};

include!(concat!(env!("OUT_DIR"), "/palette.rs"));

pub fn theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = CANVAS;
    visuals.window_fill = SURFACE;
    visuals.extreme_bg_color = CANVAS;
    visuals.faint_bg_color = RAISED;
    visuals.code_bg_color = RAISED;
    visuals.hyperlink_color = FOCUS;
    visuals.warn_fg_color = WARNING;
    visuals.error_fg_color = DANGER;
    visuals.selection.bg_fill = SELECTED;
    visuals.selection.stroke = egui::Stroke::new(2.0_f32, FOCUS);
    // Keep buttons slightly rounded; text fields override this below.
    for (widget, fill, border, radius) in [
        (&mut visuals.widgets.noninteractive, SURFACE, LINE, 6),
        (&mut visuals.widgets.inactive, RAISED, OUTLINE, 6),
        (&mut visuals.widgets.hovered, HOVER, FOCUS, 6),
        (&mut visuals.widgets.active, SELECTED, FOCUS, 6),
        (&mut visuals.widgets.open, SELECTED, OUTLINE, 6),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.fg_stroke = egui::Stroke::new(1.5_f32, INK);
        widget.bg_stroke = egui::Stroke::new(1.0_f32, border);
        widget.corner_radius = egui::CornerRadius::same(radius);
    }
    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        // Standard, short transitions for widgets and programmatic scrolling.
        // They are time-based, so a slow frame skips ahead instead of dragging.
        style.animation_time = crate::motion::SECONDS as f32;
        style.spacing.interact_size = egui::vec2(48., 38.);
        style.spacing.item_spacing = egui::vec2(8., 8.);
        style.spacing.button_padding = egui::vec2(12., 7.);
        for (role, size) in [
            (egui::TextStyle::Heading, 20.),
            (egui::TextStyle::Body, 15.),
            (egui::TextStyle::Button, 15.),
            (egui::TextStyle::Small, 13.),
        ] {
            style
                .text_styles
                .insert(role, egui::FontId::proportional(size));
        }
        // Scroll bars stay visible so it is clear where a screen can scroll.
        style.spacing.scroll = egui::style::ScrollStyle::solid();
    });
}

pub fn text_field(
    ui: &mut egui::Ui,
    id: &str,
    field: egui::TextEdit<'_>,
    _password: bool,
) -> egui::Response {
    let height = if ui.spacing().interact_size.y >= 44. {
        44.
    } else {
        38.
    };
    let field = field
        .margin(egui::Margin::symmetric(9, 5))
        .min_size(egui::vec2(0., height))
        .vertical_align(egui::Align::Center);
    text_field_with_mode(ui, id, field, _password, false, 0)
}

pub fn multiline_field(ui: &mut egui::Ui, id: &str, field: egui::TextEdit<'_>) -> egui::Response {
    text_field_with_mode(ui, id, field, false, true, 0)
}

#[cfg(any(target_os = "android", test))]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct KeyboardField {
    pub id: egui::Id,
    pub password: bool,
    pub multiline: bool,
}

#[cfg(any(target_os = "android", test))]
const KEYBOARD_FIELD: egui::Id = egui::Id::NULL;

#[cfg(any(target_os = "android", test))]
fn keep_chat_keyboard_id() -> egui::Id {
    egui::Id::new("keep-chat-keyboard")
}

#[cfg(target_os = "android")]
const REVEAL_KEYBOARD_FIELD: egui::Id = egui::Id::NULL;

#[cfg(target_os = "android")]
pub fn set_keyboard_viewport_shrinking(ctx: &egui::Context, shrinking: bool) {
    ctx.data_mut(|data| data.insert_temp(REVEAL_KEYBOARD_FIELD, shrinking));
}

/// Puts a field back so the next handoff still sees it.
#[cfg(target_os = "android")]
pub fn restore_keyboard_field(ctx: &egui::Context, field: Option<(KeyboardField, bool)>) {
    ctx.data_mut(|data| data.insert_temp(KEYBOARD_FIELD, field));
}

#[cfg(any(target_os = "android", test))]
pub fn take_keyboard_field(ctx: &egui::Context) -> Option<(KeyboardField, bool)> {
    ctx.data_mut(|data| data.remove_temp::<Option<(KeyboardField, bool)>>(KEYBOARD_FIELD))
        .flatten()
}

#[cfg(any(target_os = "android", test))]
fn record_keyboard_field(response: &egui::Response, password: bool, multiline: bool) {
    let ctx = &response.ctx;
    let id = response.id;
    if response.enabled() && ctx.memory(|memory| memory.has_focus(id)) {
        // clicked() reads the context. Check it before taking the data lock.
        let field = KeyboardField {
            id,
            password,
            multiline,
        };
        let reopen = response.clicked();
        ctx.data_mut(|data| data.insert_temp(KEYBOARD_FIELD, Some((field, reopen))));
    }
}

#[cfg(any(target_os = "android", test))]
pub fn retain_keyboard_on_pointer_down(ctx: &egui::Context, active: Option<KeyboardField>) {
    // egui drops focus on a press away from the old editor. The new editor
    // may not take focus until release. Keep the current IME connection in
    // that gap; the completed tap will switch fields or dismiss it.
    let Some(field) = active else { return };
    if ctx.input(|input| input.pointer.any_pressed() && input.pointer.any_down())
        && ctx.memory(|memory| memory.focused().is_none())
    {
        if let Some(response) = ctx
            .read_response(field.id)
            .filter(|response| response.enabled())
        {
            response.request_focus();
            record_keyboard_field(&response, field.password, field.multiline);
        }
    }
}

#[cfg(any(target_os = "android", test))]
pub fn release_focus_on_outside_press(ctx: &egui::Context) {
    if ctx.data_mut(|data| data.remove_temp::<bool>(keep_chat_keyboard_id())) == Some(true) {
        return;
    }
    // Call after laying out the frame. egui drops focus itself only when the
    // focused widget is actually laid out that frame; a field scrolled out of
    // view would otherwise keep the Android editor open forever.
    // Only a completed tap counts. Reacting to the press-down would also fire
    // at the start of a scroll drag, closing the keyboard mid-swipe.
    let tap = ctx.input(|input| input.pointer.any_click());
    if !tap {
        return;
    }
    let Some(focused) = ctx.memory(|memory| memory.focused()) else {
        return;
    };
    // A tap that lands on the focused field must never drop it, whatever
    // egui does with the click afterwards. Requesting focus again also covers
    // the Android case where the first tap only lands on the surface.
    let press = ctx.input(|input| input.pointer.interact_pos());
    let on_focused_field = press.is_some_and(|pos| {
        // Both lookups take their own context lock in turn; never nest one
        // inside the other, because read_response takes the write lock.
        let tapped_layer = ctx.layer_id_at(pos);
        ctx.read_response(focused).is_some_and(|response| {
            // The field's long-press menu (cut/copy/paste) floats on its own
            // layer above the form, so tapping an item must not close the
            // field. Only a real floating layer counts; the panel background
            // is not one.
            response.interact_rect.contains(pos)
                || tapped_layer.is_some_and(|layer| layer != response.layer_id)
        })
    });
    if on_focused_field {
        ctx.memory_mut(|memory| memory.request_focus(focused));
    } else if !ctx.input(|input| input.pointer.any_pressed()) {
        // The tap landed outside the editor. Clear the recorded field too,
        // so it cannot be restored by the Android focus handoff.
        ctx.memory_mut(|memory| memory.surrender_focus(focused));
        let _ = take_keyboard_field(ctx);
    }
    ctx.request_repaint();
}

#[cfg(any(target_os = "android", test))]
fn edit_with_events(
    ui: &mut egui::Ui,
    field: egui::TextEdit<'_>,
    edits: Vec<egui::Event>,
) -> egui::Response {
    if edits.is_empty() {
        return ui.add(field);
    }
    // TextEdit can remove IME events itself on a focus change. Restore the
    // original events, rather than truncating a list that may have shifted.
    let original = ui.input_mut(|input| {
        let original = input.events.clone();
        input.events.extend(edits);
        original
    });
    let response = ui.add(field);
    ui.input_mut(|input| input.events = original);
    response
}

fn text_field_with_mode(
    ui: &mut egui::Ui,
    id: &str,
    field: egui::TextEdit<'_>,
    _password: bool,
    _multiline: bool,
    radius: u8,
) -> egui::Response {
    let id = ui.make_persistent_id(id);
    ui.scope(|ui| {
        let field = field.id(id);
        field_corners(ui, radius);
        #[cfg(target_os = "android")]
        let menu_event = ui
            .ctx()
            .data_mut(|data| data.remove_temp::<Option<egui::Event>>(id).flatten())
            .filter(|_| ui.is_enabled());
        #[cfg(target_os = "android")]
        let response = {
            if menu_event.is_some() {
                ui.memory_mut(|memory| memory.request_focus(id));
            }
            let receives_edits = ui.is_enabled() && ui.memory(|memory| memory.has_focus(id));
            let mut edits = if receives_edits {
                crate::android_host::take_keyboard_events(id, ui.ctx())
            } else {
                Vec::new()
            };
            edits.extend(menu_event);
            edit_with_events(ui, field, edits)
        };
        #[cfg(not(target_os = "android"))]
        let response = ui.add(field);
        #[cfg(any(target_os = "android", test))]
        record_keyboard_field(&response, _password, _multiline);
        #[cfg(target_os = "android")]
        if response.enabled() {
            let shrinking = ui.ctx().data(|data| {
                data.get_temp::<bool>(REVEAL_KEYBOARD_FIELD)
                    .unwrap_or(false)
            });
            if (shrinking || response.gained_focus()) && ui.memory(|memory| memory.has_focus(id)) {
                // A multiline certificate can be taller than the entire
                // remaining viewport. Keep its caret visible, not its center.
                let target = if _multiline {
                    ui.output(|output| output.ime.as_ref().map(|ime| ime.cursor_rect))
                        .filter(|caret| response.rect.intersects(*caret))
                        .unwrap_or_else(|| {
                            let mut first_line = response.rect;
                            first_line.max.y = first_line
                                .max
                                .y
                                .min(first_line.min.y + ui.spacing().interact_size.y);
                            first_line
                        })
                } else {
                    response.rect
                };
                reveal_keyboard_field(ui, target);
            }
            clipboard_menu(&response, _password, _multiline);
        }
        response
    })
    .inner
}

pub fn field_corners(ui: &mut egui::Ui, radius: u8) {
    let widgets = &mut ui.visuals_mut().widgets;
    for state in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
        &mut widgets.noninteractive,
    ] {
        state.corner_radius = egui::CornerRadius::same(radius);
    }
}

#[cfg(any(target_os = "android", test))]
fn reveal_keyboard_field(ui: &egui::Ui, rect: egui::Rect) {
    let clip = ui.clip_rect();
    if rect.bottom() > clip.bottom() || rect.top() < clip.top() {
        ui.scroll_to_rect(rect, None);
    }
}

pub fn form_scroll_area() -> egui::ScrollArea {
    // Page content must be where it belongs on the very first frame: a
    // campaign, artwork or status line that changes size must not make the
    // page glide or jump. `animated` only affects programmatic offsets, so
    // touch momentum and wheel scrolling keep their kinetic feel. Reserve the
    // scrollbar gutter even on short pages, so content never slides sideways.
    egui::ScrollArea::vertical()
        .animated(false)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
}

#[cfg(test)]
#[test]
fn focused_field_is_revealed_when_the_keyboard_reduces_the_scroll_area() {
    let ctx = egui::Context::default();
    let frame = |height, reveal| {
        let mut field_visible = false;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320., height),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    form_scroll_area().show(ui, |ui| {
                        ui.add_space(240.);
                        let field = ui.label("Password field");
                        field_visible = ui.clip_rect().contains_rect(field.rect);
                        if reveal {
                            reveal_keyboard_field(ui, field.rect);
                        }
                        ui.add_space(200.);
                    });
                });
            },
        );
        field_visible
    };
    assert!(frame(420., false));
    assert!(!frame(160., true));
    assert!(frame(160., false));
}

#[cfg(test)]
#[test]
fn android_typing_and_paste_reach_only_the_target_field() {
    let ctx = egui::Context::default();
    let mut address = String::new();
    let mut password = String::new();
    let mut frame = |edits: Vec<egui::Event>, focus| {
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let id = ui.make_persistent_id("address");
                if focus {
                    ui.memory_mut(|memory| memory.request_focus(id));
                }
                edit_with_events(
                    ui,
                    egui::TextEdit::singleline(&mut address).id(id),
                    edits.clone(),
                );
                assert!(ui.input(|input| input.events.is_empty()));
                ui.add(egui::TextEdit::singleline(&mut password).password(true));
            });
        });
    };
    frame(Vec::<egui::Event>::new(), true);
    frame(
        vec![
            egui::Event::Text("https://".into()),
            egui::Event::Paste("room.local:8000".into()),
        ],
        false,
    );
    assert_eq!(address, "https://room.local:8000");
    assert!(password.is_empty());
}

#[cfg(test)]
#[test]
fn tapping_away_or_switching_fields_moves_keyboard_focus() {
    use egui::{Event, Modifiers, PointerButton, TouchDeviceId, TouchId, TouchPhase, Vec2};

    let ctx = egui::Context::default();
    let mut touch_input = crate::touch_input::TouchInput::default();
    let mut first = String::new();
    let mut second = String::new();
    let mut active = None;
    let mut frame = |mut events: Vec<Event>| {
        touch_input.prepare(&mut events);
        let cleanup = touch_input.needs_cleanup();
        let mut rects = Vec::new();
        let _ = ctx.run(
            egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320., 480.),
                )),
                ..Default::default()
            },
            |ctx| {
                if cleanup {
                    ctx.request_repaint();
                }
                egui::CentralPanel::default().show(ctx, |ui| {
                    let a =
                        text_field(ui, "focus-a", egui::TextEdit::singleline(&mut first), false);
                    let b = text_field(
                        ui,
                        "focus-b",
                        egui::TextEdit::singleline(&mut second),
                        false,
                    );
                    rects = vec![(a.id, a.rect), (b.id, b.rect)];
                });
                retain_keyboard_on_pointer_down(ctx, active);
                release_focus_on_outside_press(ctx);
            },
        );
        active = take_keyboard_field(&ctx)
            .filter(|(field, _)| ctx.memory(|memory| memory.has_focus(field.id)))
            .map(|(field, _)| field);
        (active.map(|field| field.id), rects)
    };
    let gesture = |pos: egui::Pos2| {
        let touch = |phase| Event::Touch {
            device_id: TouchDeviceId(0),
            id: TouchId(0),
            phase,
            pos,
            force: None,
        };
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        (
            vec![
                touch(TouchPhase::Start),
                Event::PointerMoved(pos),
                button(true),
            ],
            vec![touch(TouchPhase::End), button(false), Event::PointerGone],
        )
    };

    let (_, rects) = frame(vec![]);
    let (first_id, first_rect) = rects[0];
    let (second_id, second_rect) = rects[1];

    let (down, up) = gesture(first_rect.center());
    frame(down);
    assert_eq!(frame(up).0, Some(first_id));

    // Tapping empty space must drop focus, which is what closes the keyboard.
    let mut empty = first_rect.center_bottom() + Vec2::new(0., 200.);
    empty.y = empty.y.min(470.);
    assert!(!first_rect.union(second_rect).contains(empty));
    let (down, up) = gesture(empty);
    assert_eq!(frame(down).0, Some(first_id));
    assert_eq!(frame(up).0, None);
    assert!(!ctx.memory(|memory| memory.has_focus(first_id)));

    // Switching from one field straight to another must retarget the editor.
    let (down, up) = gesture(first_rect.center());
    frame(down);
    assert_eq!(frame(up).0, Some(first_id));
    let (down, up) = gesture(second_rect.center());
    assert_eq!(frame(down).0, Some(first_id));
    assert_eq!(frame(vec![]).0, Some(first_id));
    assert_eq!(frame(up).0, Some(second_id));
    assert!(!ctx.memory(|memory| memory.has_focus(first_id)));

    // A drag starts on the field to scroll the form. It must not be treated as
    // a tap away, or the keyboard would close mid-swipe.
    let touch = |phase, pos| Event::Touch {
        device_id: TouchDeviceId(0),
        id: TouchId(0),
        phase,
        pos,
        force: None,
    };
    let button = |pressed, pos| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let start = second_rect.center();
    frame(vec![
        touch(TouchPhase::Start, start),
        Event::PointerMoved(start),
        button(true, start),
    ]);
    let mut target = start;
    for step in 1..=4 {
        target.y = start.y - 20. * step as f32;
        frame(vec![
            touch(TouchPhase::Move, target),
            Event::PointerMoved(target),
        ]);
    }
    frame(vec![touch(TouchPhase::End, target), button(false, target)]);
    assert!(ctx.memory(|memory| memory.has_focus(second_id)));
}

#[cfg(test)]
#[test]
fn tapping_a_text_field_requests_the_keyboard_without_locking_the_ui() {
    use egui::{Event, Modifiers, PointerButton, TouchDeviceId, TouchId, TouchPhase};

    // A bounded wait makes a return of the context-lock deadlock fail CI
    // instead of hanging the test runner.
    let (done, result) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let ctx = egui::Context::default();
        let mut text = String::new();
        let mut touch_input = crate::touch_input::TouchInput::default();
        let mut frame = |mut events| {
            touch_input.prepare(&mut events);
            // The Android dashboard requests this next frame to clear the
            // emulated pointer after touch-up.
            let cleanup = touch_input.needs_cleanup();
            let mut field = None;
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    if cleanup {
                        ctx.request_repaint();
                    }
                    egui::CentralPanel::default().show(ctx, |ui| {
                        field = Some(text_field(
                            ui,
                            "password",
                            egui::TextEdit::singleline(&mut text).password(true),
                            true,
                        ));
                    });
                },
            );
            field.unwrap()
        };
        let first = frame(vec![]);
        let pos = first.rect.center();
        let touch = |phase| Event::Touch {
            device_id: TouchDeviceId(0),
            id: TouchId(0),
            phase,
            pos,
            force: None,
        };
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(vec![
            touch(TouchPhase::Start),
            Event::PointerMoved(pos),
            button(true),
        ]);
        let clicked = frame(vec![
            touch(TouchPhase::End),
            button(false),
            Event::PointerGone,
        ]);
        let _ = done.send((clicked.id, take_keyboard_field(&ctx)));
    });
    let (id, request) = result
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("text field frame did not finish");
    let (field, reopen) = request.expect("tap did not set the keyboard target");
    assert_eq!(field.id, id);
    assert!(field.password && reopen);
}

#[cfg(target_os = "android")]
fn clipboard_menu(field: &egui::Response, password: bool, multiline: bool) {
    // Long-press opens egui's context menu. Feed edits through TextEdit so it
    // handles selections, undo, character limits and its normal change events.
    field.context_menu(|ui| {
        let mut event = None;
        if !password {
            let selected = egui::TextEdit::load_state(ui.ctx(), field.id)
                .and_then(|state| state.cursor.char_range())
                .is_some_and(|range| range.primary.index != range.secondary.index);
            if ui.add_enabled(selected, egui::Button::new("Cut")).clicked() {
                event = Some(egui::Event::Cut);
            }
            if ui
                .add_enabled(selected, egui::Button::new("Copy"))
                .clicked()
            {
                event = Some(egui::Event::Copy);
            }
        }
        if ui.button("Paste").clicked() {
            match crate::android_host::paste_text() {
                Ok(Some(text)) => {
                    event = Some(egui::Event::Paste(crate::android_text::normalize(
                        &text, multiline,
                    )));
                }
                Ok(None) => (),
                Err(e) => eprintln!("Could not read Android clipboard: {e}"),
            }
            ui.close_menu();
        }
        if ui.button("Select all").clicked() {
            event = Some(egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            });
        }
        if let Some(event) = event {
            field.request_focus();
            ui.ctx()
                .data_mut(|data| data.insert_temp(field.id, Some(event)));
            ui.ctx().request_repaint();
            ui.close_menu();
        }
    });
}

pub fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(SURFACE)
        .inner_margin(16)
        .corner_radius(16)
        .stroke(egui::Stroke::new(1.0_f32, LINE))
}

pub fn panel(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    card().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        body(ui);
    });
}

pub fn page_header(ui: &mut egui::Ui, title: &str, description: &str) {
    ui.label(RichText::new(title).size(28.).strong());
    if !description.is_empty() {
        ui.add(egui::Label::new(RichText::new(description).small().color(MUTED)).wrap());
    }
}

fn paint_logo(ui: &egui::Ui, rect: egui::Rect) {
    let key = egui::Id::new("emwebshare-brand");
    let logo = ui.data(|data| data.get_temp::<egui::TextureHandle>(key));
    let logo = logo.unwrap_or_else(|| {
        let image = eframe::icon_data::from_png_bytes(include_bytes!("../branding/emwebshare.png"))
            .expect("bundled app logo is a PNG");
        let logo = ui.ctx().load_texture(
            "emwebshare-brand",
            egui::ColorImage::from_rgba_unmultiplied(
                [image.width as usize, image.height as usize],
                &image.rgba,
            ),
            egui::TextureOptions::LINEAR,
        );
        ui.data_mut(|data| data.insert_temp(key, logo.clone()));
        logo
    });
    ui.painter().image(
        logo.id(),
        rect,
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
        Color32::WHITE,
    );
}

#[cfg(target_os = "android")]
pub fn brand(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
    paint_logo(ui, rect);
    ui.add(egui::Label::new(RichText::new("EMWebShare").strong()).selectable(false));
}

pub fn status(ui: &mut egui::Ui, label: impl Into<String>, color: Color32) {
    let label: String = label.into();
    egui::Frame::new()
        .fill(CANVAS)
        .stroke(egui::Stroke::new(1.0_f32, LINE))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(9, 4))
        .show(ui, |ui| {
            ui.label(RichText::new(label).small().strong().color(color));
        });
}

pub fn empty_state(ui: &mut egui::Ui, title: &str, hint: &str) {
    egui::Frame::new()
        .fill(CANVAS)
        .stroke(egui::Stroke::new(1.0_f32, LINE))
        .corner_radius(12)
        .inner_margin(12)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(title).strong());
            ui.add(egui::Label::new(RichText::new(hint).small().color(MUTED)).wrap());
        });
}

pub fn pager(ui: &mut egui::Ui, page: &mut usize, pages: usize) {
    if ui
        .add_enabled(*page > 0, egui::Button::new("Previous"))
        .clicked()
    {
        *page -= 1;
    }
    ui.add_space(4.);
    ui.colored_label(MUTED, format!("Page {} of {pages}", *page + 1));
    ui.add_space(4.);
    if ui
        .add_enabled(*page + 1 < pages, egui::Button::new("Next"))
        .clicked()
    {
        *page += 1;
    }
}

pub fn primary(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    ui.scope(|ui| {
        let visuals = &mut ui.visuals_mut().widgets;
        for (widget, fill) in [
            (&mut visuals.inactive, PRIMARY),
            (&mut visuals.hovered, PRIMARY_HOVER),
            (&mut visuals.active, PRIMARY_PRESSED),
        ] {
            widget.weak_bg_fill = fill;
            widget.bg_fill = fill;
            widget.corner_radius = egui::CornerRadius::same(10);
        }
        ui.add_enabled(
            enabled,
            egui::Button::new(RichText::new(label).strong().color(ON_PRIMARY)),
        )
    })
    .inner
}

/// A fixed-size tile naming a file's type. It is allocated before the name, so
/// a row has its final geometry from the first frame and nothing shifts when
/// the list arrives.
pub fn file_badge(ui: &mut egui::Ui, name: &str) {
    let size = egui::vec2(40., 40.);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter();
    painter.rect(
        rect,
        9.,
        // A file row is filled with `RAISED`, so the badge uses the darker
        // canvas colour to read as a distinct tile.
        CANVAS,
        (1.0_f32, LINE),
        egui::StrokeKind::Inside,
    );
    let label = extension_label(name);
    if !label.is_empty() {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(10.5),
            FOCUS,
        );
    }
}

/// The short uppercase type shown on a badge, empty when a name has none.
pub fn extension_label(name: &str) -> String {
    let Some((_, ext)) = name.rsplit_once('.') else {
        return String::new();
    };
    if ext.is_empty() || ext.len() > 4 || !ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return String::new();
    }
    ext.to_ascii_uppercase()
}

pub const BOTTOM_NAV_HEIGHT: f32 = 56.;

#[derive(Clone, Copy)]
pub enum NavIcon {
    Files,
    Chat,
    Connect,
    About,
}

impl NavIcon {
    fn label(self) -> &'static str {
        match self {
            Self::Files => "Files",
            Self::Chat => "Chat",
            Self::Connect => "Connect",
            Self::About => "About",
        }
    }

    fn paint(self, painter: &egui::Painter, center: egui::Pos2, color: Color32) {
        let stroke = egui::Stroke::new(1.8_f32, color);
        let point = |x, y| center + egui::vec2(x, y);
        let line = |points: &[(f32, f32)]| {
            painter.add(egui::Shape::line(
                points.iter().map(|&(x, y)| point(x, y)).collect(),
                stroke,
            ));
        };
        match self {
            Self::Files => line(&[
                (-10., -6.),
                (-9., -8.),
                (-3., -8.),
                (0., -5.),
                (9., -5.),
                (10., -4.),
                (10., 7.),
                (9., 8.),
                (-9., 8.),
                (-10., 7.),
                (-10., -6.),
            ]),
            Self::Chat => {
                line(&[
                    (9., -1.),
                    (10., 1.),
                    (10., 6.),
                    (7., 8.),
                    (7., 11.),
                    (3., 8.),
                    (-1., 8.),
                ]);
                line(&[
                    (-5., 5.),
                    (-9., 8.),
                    (-9., 4.),
                    (-11., 2.),
                    (-11., -4.),
                    (-9., -7.),
                    (4., -7.),
                    (7., -4.),
                    (7., 2.),
                    (4., 5.),
                    (-5., 5.),
                ]);
                for x in [-6., -2., 2.] {
                    painter.circle_filled(point(x, -1.), 1., color);
                }
            }
            Self::Connect => {
                painter.line_segment([point(0., -3.), point(-5., 4.)], stroke);
                painter.line_segment([point(0., -3.), point(5., 4.)], stroke);
                painter.line_segment([point(-4., 7.), point(4., 7.)], stroke);
                for (x, y) in [(0., -6.), (-7., 7.), (7., 7.)] {
                    painter.circle(point(x, y), 3.1, Color32::TRANSPARENT, stroke);
                }
            }
            Self::About => {
                painter.circle(center, 9.5, Color32::TRANSPARENT, stroke);
                painter.circle_filled(point(0., -4.), 1.15, color);
                painter.line_segment([point(0., -0.5), point(0., 4.5)], stroke);
            }
        }
    }
}

pub fn bottom_nav(ui: &mut egui::Ui, items: &[(NavIcon, bool, bool); 4]) -> Option<usize> {
    let height = BOTTOM_NAV_HEIGHT;
    let (slot, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );

    let tabs = items.len() as f32;
    let minimum = 48. * tabs;
    let available = (slot.width() - 16.).max(minimum).min(slot.width());
    let inset = ((available - minimum) / 2.).clamp(0., 4.);
    let tab_width = ((available - 2. * inset) / tabs).min(70.);
    let bar_width = tab_width * tabs + 2. * inset;
    let bar = egui::Rect::from_center_size(slot.center(), egui::vec2(bar_width, height));
    let painter = ui.painter();
    let radius = egui::CornerRadius::same(28);
    let shadow = egui::epaint::Shadow {
        offset: [0, 2],
        blur: 8,
        spread: 0,
        color: Color32::from_black_alpha(96),
    };
    painter.add(shadow.as_shape(bar, radius));
    painter.rect(bar, radius, RAISED, (1., LINE), egui::StrokeKind::Inside);

    let pill = painter.add(egui::Shape::Noop);
    let tab_rect = |index: f32| {
        egui::Rect::from_min_size(
            egui::pos2(bar.left() + inset + index * tab_width, bar.top()),
            egui::vec2(tab_width, height),
        )
    };
    let pill_rect = |cell: egui::Rect| cell.shrink2(egui::vec2(1., 4.));
    let pill_radius = 24.;
    let widest_label = items.iter().fold(0_f32, |width, &(icon, _, _)| {
        let galley = painter.layout_no_wrap(
            icon.label().to_owned(),
            egui::FontId::proportional(13.),
            INK,
        );
        width.max(galley.size().x)
    });
    // Use the same type size for every label, with visible space between tabs.
    let font_size = 13. * ((tab_width - 10.) / widest_label.max(1.)).clamp(0.7, 1.);
    let mut clicked = None;
    for (index, &(icon, active, badge)) in items.iter().enumerate() {
        let label = icon.label();
        let cell = tab_rect(index as f32);
        let inner = pill_rect(cell);
        let response = ui.interact(cell, ui.id().with(("tabs", index)), egui::Sense::click());
        nav_widget_info(&response, icon, active, badge);
        if !active && response.hovered() && !response.clicked() {
            painter.rect_filled(inner, pill_radius, HOVER);
        }
        if response.has_focus() {
            painter.rect_stroke(
                inner,
                pill_radius,
                egui::Stroke::new(2.0_f32, FOCUS),
                egui::StrokeKind::Inside,
            );
        }
        let icon_center = cell.center() - egui::vec2(0., 8.);
        let color = if active { PRIMARY } else { INK };
        let tab_painter = painter.with_clip_rect(cell);
        icon.paint(&tab_painter, icon_center, color);
        tab_painter.text(
            cell.center() + egui::vec2(0., 15.),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(font_size),
            color,
        );
        if badge {
            tab_painter.circle_filled(icon_center + egui::vec2(12., -7.), 3., PRIMARY);
        }
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() {
            clicked = Some(index);
        }
    }
    if let Some(selected) = clicked.or_else(|| items.iter().position(|&(_, active, _)| active)) {
        // Interpolate the tab index, so resizing never moves the pill out of its dock.
        let duration = if crate::motion::enabled() {
            crate::motion::SECONDS as f32
        } else {
            0.
        };
        let goal = selected as f32;
        let current = ui
            .ctx()
            .animate_value_with_time(ui.id().with("dock-pill"), goal, duration);
        let position = if duration > 0. { current } else { goal };
        painter.set(
            pill,
            egui::Shape::rect_filled(pill_rect(tab_rect(position)), pill_radius, SELECTED),
        );
    }
    clicked
}

fn nav_widget_info(response: &egui::Response, icon: NavIcon, selected: bool, badge: bool) {
    response.widget_info(|| {
        let label = if badge && matches!(icon, NavIcon::About) {
            "About — update available"
        } else {
            icon.label()
        };
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label)
    });
}

pub fn nav_item(ui: &mut egui::Ui, icon: NavIcon, selected: bool, badge: bool, width: f32) -> bool {
    let height = if cfg!(target_os = "android") {
        48.
    } else {
        34.
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    nav_widget_info(&response, icon, selected, badge);
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, 9., SELECTED);
        painter.rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(rect.left() + 1., rect.top() + 9.),
                egui::vec2(3., height - 18.),
            ),
            1.5,
            PRIMARY,
        );
    } else if response.hovered() {
        painter.rect_filled(rect, 9., HOVER);
    }
    let color = if selected { PRIMARY } else { MUTED };
    icon.paint(
        painter,
        egui::pos2(rect.left() + 22., rect.center().y),
        color,
    );
    painter.text(
        egui::pos2(rect.left() + 42., rect.center().y),
        egui::Align2::LEFT_CENTER,
        icon.label(),
        egui::FontId::proportional(14.),
        color,
    );
    if badge {
        painter.circle_filled(egui::pos2(rect.right() - 12., rect.center().y), 3., PRIMARY);
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            9.,
            egui::Stroke::new(1.0_f32, FOCUS),
            egui::StrokeKind::Inside,
        );
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// `fill` overrides the tile colour, so a primary action can stand out.
fn icon_button_on(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    enabled: bool,
    fill: Option<Color32>,
) -> egui::Response {
    let enabled = enabled && ui.is_enabled();
    let target = ui.spacing().interact_size.max(egui::vec2(40., 40.));
    let (rect, response) = ui.allocate_exact_size(
        target,
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    let (tile, color) = match (enabled, fill) {
        (true, Some(_)) if response.is_pointer_button_down_on() => (PRIMARY_PRESSED, ON_PRIMARY),
        (true, Some(_)) if response.hovered() => (PRIMARY_HOVER, ON_PRIMARY),
        (true, Some(fill)) => (fill, ON_PRIMARY),
        (true, None) => {
            let visuals = ui.style().interact(&response);
            (visuals.weak_bg_fill, visuals.text_color())
        }
        (false, _) => (
            ui.visuals().widgets.noninteractive.bg_fill,
            ui.visuals().widgets.noninteractive.text_color(),
        ),
    };
    ui.painter().rect_filled(rect, 8., tile);
    if enabled && (response.hovered() || response.has_focus()) {
        ui.painter().rect_stroke(
            rect.shrink(1.),
            8.,
            egui::Stroke::new(2.0_f32, if fill.is_some() { ON_PRIMARY } else { FOCUS }),
            egui::StrokeKind::Inside,
        );
    }
    paint_icon(ui.painter(), rect, icon, color);
    if enabled {
        response.on_hover_text(label)
    } else {
        response.on_disabled_hover_text(label)
    }
}

/// Registers an icon button inside an exact rectangle owned by the caller.
/// Painting happens separately with `paint_icon_button`, so a custom row can
/// draw its own background first and keep a stable paint order.
pub fn icon_button_at(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    key: &'static str,
    label: &str,
    enabled: bool,
) -> egui::Response {
    let enabled = enabled && ui.is_enabled();
    let response = ui.interact(
        rect,
        ui.id().with(key),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    if enabled {
        response.on_hover_text(label)
    } else {
        response.on_disabled_hover_text(label)
    }
}

/// Paints a tile registered by `icon_button_at`.
pub fn paint_icon_button(
    ui: &egui::Ui,
    rect: egui::Rect,
    response: &egui::Response,
    icon: Icon,
    enabled: bool,
) {
    let enabled = enabled && ui.is_enabled();
    let fill = if enabled && response.hovered() {
        HOVER
    } else {
        RAISED
    };
    ui.painter().rect_filled(rect, 8., fill);
    if enabled && (response.hovered() || response.has_focus()) {
        ui.painter().rect_stroke(
            rect,
            8.,
            egui::Stroke::new(1.0_f32, FOCUS),
            egui::StrokeKind::Inside,
        );
    }
    let color = if enabled { INK } else { MUTED };
    paint_icon(ui.painter(), rect, icon, color);
}

/// Shortens `text` with a trailing ellipsis so it fits `width` on one row.
///
/// Measuring with the real font keeps the result exact on every platform,
/// scale and font fallback, unlike clipping a laid-out paragraph. Custom rows
/// use this to keep fixed geometry without hiding words under a neighbour.
pub fn elide_text(painter: &egui::Painter, text: &str, size: f32, width: f32) -> String {
    let font = egui::FontId::proportional(size);
    let fits = |s: &str| {
        painter
            .layout_no_wrap(s.to_owned(), font.clone(), Color32::WHITE)
            .size()
            .x
            <= width
    };
    if fits(text) {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut low = 0;
    let mut high = chars.len();
    while low < high {
        let mid = (low + high).div_ceil(2);
        let candidate: String = chars[..mid].iter().collect::<String>() + "…";
        if fits(&candidate) {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    chars[..low].iter().collect::<String>() + "…"
}

/// Draws one of the symbols in `Icon` inside `rect` using plain line segments.
fn paint_icon(painter: &egui::Painter, rect: egui::Rect, icon: Icon, color: Color32) {
    let c = rect.center();
    // Icon shapes are drawn on a 40-point grid and scale to the button.
    let k = rect.width() / 40.;
    let v = |x: f32, y: f32| c + egui::vec2(x * k, y * k);
    match icon {
        Icon::Speaker(on) => {
            // A rounded cabinet with a trapezoid cone, then either two sound
            // arcs or a compact cross where they would be. Every piece is a
            // convex shape, so the glyph stays crisp at any button size.
            painter.rect_filled(
                egui::Rect::from_min_max(v(-15., -5.), v(-7., 5.)),
                2. * k,
                color,
            );
            painter.add(egui::Shape::convex_polygon(
                vec![v(-7., -5.), v(3., -12.), v(3., 12.), v(-7., 5.)],
                color,
                egui::Stroke::NONE,
            ));
            let wave = egui::Stroke::new(2.4 * k, color);
            if on {
                for (radius, span) in [(6., 0.85f32), (10.5, 0.75f32)] {
                    let steps = 16;
                    let points = (0..=steps)
                        .map(|i| {
                            let a = -span + 2. * span * i as f32 / steps as f32;
                            v(3., 0.) + k * egui::vec2(radius * a.cos(), radius * a.sin())
                        })
                        .collect::<Vec<egui::Pos2>>();
                    painter.add(egui::Shape::line(points, wave));
                }
            } else {
                painter.add(egui::Shape::line(vec![v(7., -6.), v(14., 5.)], wave));
                painter.add(egui::Shape::line(vec![v(14., -6.), v(7., 5.)], wave));
            }
        }
        Icon::Refresh => {
            // Circular arrow: an almost complete ring whose ends carry a
            // solid triangular head, the standard reload glyph.
            let r = 9.5 * k;
            let (from, to) = (-0.9f32, 4.2f32);
            let ring = (0..=40)
                .map(|i| {
                    let a = from + (to - from) * i as f32 / 40.;
                    c + r * egui::vec2(a.cos(), a.sin())
                })
                .collect::<Vec<egui::Pos2>>();
            painter.add(egui::Shape::line(ring, egui::Stroke::new(2.6 * k, color)));
            let dir = egui::vec2(-(to).sin(), to.cos());
            let out = egui::vec2(to.cos(), to.sin());
            let tip = c + r * out;
            let head = vec![
                tip + dir * 5.5 * k,
                tip + out * 5.5 * k,
                tip - out * 5.5 * k,
            ];
            painter.add(egui::Shape::convex_polygon(head, color, egui::Stroke::NONE));
        }
        Icon::Send => {
            // An upward arrow in a circle, the familiar messenger send mark.
            painter.circle_stroke(c, 11. * k, egui::Stroke::new(2.0_f32 * k, color));
            let stroke = egui::Stroke::new(2.2_f32 * k, color);
            painter.add(egui::Shape::line(vec![v(0., 6.), v(0., -6.)], stroke));
            painter.add(egui::Shape::line(
                vec![v(-5., -1.), v(0., -6.), v(5., -1.)],
                stroke,
            ));
        }
    }
}

pub fn spinner(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let time = if crate::motion::enabled() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(32));
        ui.input(|input| input.time)
    } else {
        0.
    };
    let start = time * std::f64::consts::TAU;
    let end = start + 220f64.to_radians();
    let points = (0..20)
        .map(|i| {
            let angle = start + (end - start) * i as f64 / 19.0;
            rect.center()
                + (rect.height() / 2.0 - 2.0) * egui::vec2(angle.cos() as f32, angle.sin() as f32)
        })
        .collect();
    ui.painter().add(egui::Shape::line(
        points,
        egui::Stroke::new(3.0_f32, ui.visuals().strong_text_color()),
    ));
}

#[derive(Clone, Copy)]
pub enum Icon {
    Speaker(bool),
    Refresh,
    Send,
}

pub fn switch(ui: &mut egui::Ui, on: &mut bool, label: &str) -> egui::Response {
    toggle(ui, on, label, false)
}

pub fn setting_row(ui: &mut egui::Ui, on: &mut bool, label: &str) -> egui::Response {
    toggle(ui, on, label, true)
}

fn toggle(ui: &mut egui::Ui, on: &mut bool, label: &str, full_row: bool) -> egui::Response {
    let text_inset = if full_row { 76. } else { 56. };
    let text = egui::WidgetText::from(label).into_galley(
        ui,
        Some(egui::TextWrapMode::Wrap),
        (ui.available_width() - text_inset).max(1.),
        egui::TextStyle::Button,
    );
    // Inline toggles leave space for neighbouring controls such as the pager.
    let height = ui.spacing().interact_size.y.max(48.);
    let width = if full_row {
        ui.available_width()
    } else {
        text.size().x + text_inset
    };
    let size = egui::vec2(width, (text.size().y + 12.).max(height));
    let (rect, mut response) = ui.allocate_exact_size(size, egui::Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, label)
    });
    let mid = rect.center().y;
    let track_x = if full_row {
        ui.painter().rect(
            rect,
            10.,
            if response.hovered() { HOVER } else { CANVAS },
            (1., LINE),
            egui::StrokeKind::Inside,
        );
        rect.right() - 34.
    } else {
        rect.left() + 23.
    };
    let track = egui::Rect::from_center_size(egui::pos2(track_x, mid), egui::vec2(44., 26.));
    let visuals = ui.style().interact(&response);
    ui.painter()
        .rect_filled(track, 11., if *on { PRIMARY } else { OUTLINE });
    if response.has_focus() || response.hovered() {
        ui.painter().rect_stroke(
            track.expand(2.),
            13.,
            egui::Stroke::new(2.0_f32, FOCUS),
            egui::StrokeKind::Outside,
        );
    }
    let now = ui.input(|i| i.time);
    let animate = ui.is_rect_visible(rect) && crate::motion::enabled();
    let (t, moving) = ui.data_mut(|data| {
        data.get_temp_mut_or_insert_with(response.id, || crate::motion::Toggle::new(*on))
            .sample(now, *on, animate)
    });
    if moving {
        ui.ctx().request_repaint_after(crate::motion::FRAME);
    }
    ui.painter().circle_filled(
        egui::pos2(track.left() + 13. + 18. * t, mid),
        10.,
        if *on { ON_PRIMARY } else { CANVAS },
    );
    let text_x = if full_row {
        rect.left() + 10.
    } else {
        track.right() + 12.
    };
    let pos = egui::pos2(text_x, mid - text.size().y / 2.);
    ui.painter().galley(pos, text, visuals.text_color());
    response
}

/// One chat message, drawn as a rounded bubble with the sender above the text.
/// Tapping the bubble copies its text.
fn bubble(ui: &mut egui::Ui, msg: &Message) -> bool {
    let response = egui::Frame::new()
        .fill(RAISED)
        .stroke(egui::Stroke::new(1.0_f32, LINE))
        .inner_margin(9)
        .corner_radius(12)
        .show(ui, |ui| {
            // Fit the message to the available column, but never force a
            // short bubble to grow into the row below it.
            ui.set_max_width(ui.available_width().min(560.));
            ui.horizontal_wrapped(|ui| {
                let name = if msg.username.trim().is_empty() {
                    "User"
                } else {
                    &msg.username
                };
                ui.add(
                    egui::Label::new(RichText::new(name).strong().color(PRIMARY))
                        .wrap()
                        .selectable(false),
                );
                ui.add(
                    egui::Label::new(RichText::new(&msg.time).small().color(MUTED))
                        .selectable(false),
                );
            });
            ui.add(egui::Label::new(&msg.message).wrap().selectable(false));
        })
        .response
        .interact(egui::Sense::click());
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Copy message"));
    focus_ring(ui, &response, 12.);
    if response.hovered() {
        ui.output_mut(|o| o.cursor_icon = egui::CursorIcon::Copy);
    }
    response.clone().on_hover_text("Copy message");
    if response.clicked() {
        copy_text(ui, &msg.message);
        return true;
    }
    false
}

pub fn conversation(ui: &mut egui::Ui, messages: &[Message], max_height: f32) -> bool {
    egui::ScrollArea::vertical()
        .id_salt("conversation")
        .max_height(max_height)
        .min_scrolled_height(max_height.min(48.))
        .auto_shrink([false, true])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            if messages.is_empty() {
                ui.weak("No messages yet.");
            }
            let mut copied = false;
            for message in messages {
                copied |= bubble(ui, message);
            }
            copied
        })
        .inner
}

/// A paint-only focus cue for controls drawn without egui's button widget.
pub fn focus_ring(ui: &egui::Ui, response: &egui::Response, radius: f32) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect.shrink(1.),
            radius,
            (2., FOCUS),
            egui::StrokeKind::Inside,
        );
    }
}

/// Put `text` on the clipboard on every platform.
pub fn copy_text(_ui: &egui::Ui, text: &str) {
    #[cfg(target_os = "android")]
    {
        let _ = crate::android_host::copy_text(text, false);
    }
    #[cfg(not(target_os = "android"))]
    {
        _ui.ctx().copy_text(text.to_owned());
    }
}

fn message_editor(ui: &mut egui::Ui, draft: &mut String, height: f32) -> (egui::Response, bool) {
    let edit = egui::TextEdit::multiline(draft)
        .min_size(egui::vec2(0., height))
        .margin(egui::Margin::ZERO)
        .desired_width(ui.available_width())
        .hint_text("Message…")
        .frame(false);
    #[cfg(target_os = "android")]
    {
        // The soft keyboard edits multiple lines; the Send button submits.
        (multiline_field(ui, "chat-message", edit), false)
    }
    #[cfg(not(target_os = "android"))]
    {
        let newline = egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter);
        let field = multiline_field(ui, "chat-message", edit.return_key(newline));
        if !field.has_focus() || !field.enabled() {
            return (field, false);
        }
        // Enter can accept an IME candidate. Track preedit across frames and
        // let a commit and its accompanying keypress finish without sending.
        let ime_id = field.id.with("preedit");
        let (mut preedit, mut enter) = (None, false);
        ui.input(|input| {
            for event in &input.events {
                match event {
                    egui::Event::Ime(egui::ImeEvent::Preedit(text)) => {
                        preedit = Some(!text.is_empty());
                    }
                    egui::Event::Ime(egui::ImeEvent::Commit(_) | egui::ImeEvent::Disabled) => {
                        preedit = Some(false);
                    }
                    egui::Event::Key {
                        key: egui::Key::Enter,
                        pressed: true,
                        repeat: false,
                        modifiers,
                        ..
                    } if modifiers.is_none() => enter = true,
                    _ => (),
                }
            }
        });
        if let Some(active) = preedit {
            ui.data_mut(|data| data.insert_temp(ime_id, active));
            return (field, false);
        }
        if field.gained_focus() {
            ui.data_mut(|data| data.remove::<bool>(ime_id));
            return (field, false);
        }
        let send = enter && !ui.data(|data| data.get_temp::<bool>(ime_id).unwrap_or(false));
        (field, send)
    }
}

#[cfg(all(test, not(target_os = "android")))]
#[test]
fn desktop_chat_enter_edits_or_sends_only_when_the_message_has_focus() {
    use egui::{Event, ImeEvent, Key, Modifiers};

    let ctx = egui::Context::default();
    let mut draft = String::new();
    let mut frame = |focus: bool, events: Vec<Event>| {
        let mut send = false;
        let _ = ctx.run(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let id = ui.make_persistent_id("chat-message");
                    if focus {
                        ui.memory_mut(|mem| mem.request_focus(id));
                    } else {
                        ui.memory_mut(|mem| mem.surrender_focus(id));
                    }
                    send |= message_editor(ui, &mut draft, 52.).1;
                });
            },
        );
        (send, draft.clone())
    };
    let key = |pressed, modifiers| Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    };
    let press = || key(true, Modifiers::NONE);
    let release = || key(false, Modifiers::NONE);
    frame(true, vec![]);
    frame(true, vec![Event::Text("Hello".into())]);
    assert_eq!(frame(true, vec![press()]), (true, "Hello".into()));
    assert!(!frame(true, vec![press(), release()]).0); // held key
    assert_eq!(
        frame(true, vec![key(true, Modifiers::SHIFT), release()]),
        (false, "Hello\n".into())
    );
    frame(
        true,
        vec![
            Event::Ime(ImeEvent::Enabled),
            Event::Ime(ImeEvent::Preedit("a".into())),
        ],
    );
    assert!(!frame(true, vec![press(), release()]).0);
    assert_eq!(
        frame(
            true,
            vec![
                Event::Ime(ImeEvent::Commit("あ".into())),
                press(),
                release()
            ]
        ),
        (false, "Hello\nあ".into())
    );
    assert!(frame(true, vec![press(), release()]).0);
    assert!(!frame(false, vec![press(), release()]).0);
}

pub fn display_name(ui: &mut egui::Ui, username: &mut String) -> bool {
    ui.horizontal(|ui| {
        let label = ui.label(RichText::new("Display name").small().color(MUTED));
        let width = ui.available_width().min(290.);
        let name = text_field_with_mode(
            ui,
            "chat-name",
            egui::TextEdit::singleline(username)
                .hint_text("User")
                .margin(egui::Margin::symmetric(8, 5))
                .min_size(egui::vec2(0., 34.))
                .desired_width(width - 16.),
            false,
            false,
            8,
        );
        name.labelled_by(label.id).changed()
    })
    .inner
}

pub fn composer(ui: &mut egui::Ui, draft: &mut String, ready: bool, message_height: f32) -> bool {
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), message_height),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().interact_size = egui::vec2(48., 44.);
            let width = (ui.available_width() - 48. - ui.spacing().item_spacing.x).max(44.);
            // Fixed viewport: a long draft scrolls inside the editor instead
            // of pushing the conversation, Send, or the dock offscreen.
            let (_field, enter) = ui
                .allocate_ui_with_layout(
                    egui::vec2(width, message_height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        let mut frame = egui::Frame::new()
                            .corner_radius(14)
                            .fill(CANVAS)
                            .inner_margin(egui::Margin::symmetric(9, 4))
                            .stroke(egui::Stroke::new(1.0_f32, OUTLINE))
                            .begin(ui);
                        let inner_height = message_height - 10.;
                        frame.content_ui.spacing_mut().scroll =
                            egui::style::ScrollStyle::floating();
                        let (field, enter) = egui::ScrollArea::vertical()
                            .id_salt("draft-scroll")
                            .max_height(inner_height)
                            .min_scrolled_height(inner_height)
                            .auto_shrink([false, false])
                            .drag_to_scroll(false)
                            .show(&mut frame.content_ui, |ui| {
                                message_editor(ui, draft, inner_height)
                            })
                            .inner;
                        if field.has_focus() {
                            frame.frame.stroke.color = FOCUS;
                        }
                        frame.end(ui);
                        (field, enter)
                    },
                )
                .inner;
            let can_send = ready && !draft.trim().is_empty();
            let send = icon_button_on(ui, Icon::Send, "Send message", can_send, Some(PRIMARY));
            #[cfg(any(target_os = "android", test))]
            if ui.memory(|memory| memory.had_focus_last_frame(_field.id))
                && (send.clicked()
                    || (send.is_pointer_button_down_on()
                        && ui.input(|input| input.pointer.any_pressed())))
            {
                // egui drops the field on pointer-down, before Send fires on
                // release. Keep the same Android editor active on both frames.
                _field.request_focus();
                record_keyboard_field(&_field, false, true);
                ui.data_mut(|data| data.insert_temp(keep_chat_keyboard_id(), true));
                ui.ctx().request_repaint();
            }
            can_send && (enter || send.clicked())
        },
    )
    .inner
}

/// The window title bar for desktop platforms. It is painted in the app's own
/// colors, so Linux, macOS and Windows share one look instead of the system
/// bar. Dragging it moves the window; the buttons on the right control it.
#[cfg(not(target_os = "android"))]
pub fn title_bar(ui: &mut egui::Ui) {
    let height = 38.;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.;
        let button_width = 46.;
        let width = (ui.available_width() - button_width * 3.).max(0.);
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click_and_drag());
        ui.painter().rect_filled(rect, 0., SURFACE);
        if width >= 160. {
            // Paint the identity without registering a hit target over the drag area.
            paint_logo(
                ui,
                egui::Rect::from_center_size(
                    egui::pos2(rect.left() + 24., rect.center().y),
                    egui::Vec2::splat(24.),
                ),
            );
            ui.painter().text(
                egui::pos2(rect.left() + 46., rect.center().y),
                egui::Align2::LEFT_CENTER,
                "EMWebShare",
                egui::FontId::proportional(15.),
                INK,
            );
        }
        if response.dragged() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
        let button = |ui: &mut egui::Ui, label: &str, name: &str, cmd, hot| {
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(button_width, height), egui::Sense::click());
            ui.painter().rect_filled(rect, 0., SURFACE);
            if response.hovered() {
                ui.painter()
                    .rect_filled(rect, 0., if hot { DANGER } else { HOVER });
            }
            let color = if response.hovered() && hot {
                ON_PRIMARY
            } else {
                MUTED
            };
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(13.),
                color,
            );
            response
                .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
            focus_ring(ui, &response, 0.);
            if response.clicked() {
                ui.ctx().send_viewport_cmd(cmd);
            }
            response.on_hover_text(name);
        };
        button(
            ui,
            "\u{2500}",
            "Minimize",
            egui::ViewportCommand::Minimized(true),
            false,
        );
        button(
            ui,
            if maximized { "\u{2750}" } else { "\u{2610}" },
            if maximized { "Restore" } else { "Maximize" },
            egui::ViewportCommand::Maximized(!maximized),
            false,
        );
        button(ui, "\u{2715}", "Close", egui::ViewportCommand::Close, true);
    });
}
