use crate::share::Message;
use eframe::egui::{self, Color32, RichText};

pub use crate::signal::palette::*;

/// Switch the palette and rebuild the egui visuals when the appearance changes.
pub fn apply_appearance(ctx: &egui::Context, light: bool) -> bool {
    if is_light() == light
        && ctx.data(|data| data.get_temp::<bool>(egui::Id::new("themed"))) == Some(true)
    {
        return false;
    }
    set_light(light);
    theme(ctx);
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("themed"), true));
    ctx.request_repaint();
    true
}

/// Desktop windows have room for a roomier scale than a phone screen. Give
/// large viewports a proportional scale, keeping phone windows compact.
#[cfg(not(target_os = "android"))]
fn desktop_zoom(width: f32, height: f32) -> f32 {
    (width.min(height * 1.8) / 1024.).clamp(1., 1.4)
}

#[cfg(all(test, not(target_os = "android")))]
#[test]
fn desktop_windows_scale_up_without_shrinking_phone_layouts() {
    assert_eq!(desktop_zoom(320., 420.), 1.);
    assert_eq!(desktop_zoom(1024., 768.), 1.);
    assert_eq!(desktop_zoom(1280., 720.), 1.25);
    assert_eq!(desktop_zoom(1920., 1080.), 1.4);
}

/// Apply desktop density when the native viewport changes. Keyboard zoom is
/// left alone until the next real resize.
#[cfg(not(target_os = "android"))]
pub fn adapt_density(ctx: &egui::Context) {
    let zoom = ctx.zoom_factor().max(0.01);
    let size = ctx.screen_rect().size() * zoom;
    if !size.x.is_finite() || !size.y.is_finite() || size.x <= 0. || size.y <= 0. {
        return;
    }
    // egui uses a large placeholder before the window reports its real size.
    if size.x > 8000. || size.y > 8000. {
        return;
    }
    let viewport = (size.x.round() as i32, size.y.round() as i32);
    let id = egui::Id::new("desktop-density-viewport");
    if ctx.data(|data| data.get_temp::<(i32, i32)>(id)) == Some(viewport) {
        return;
    }
    ctx.data_mut(|data| data.insert_temp(id, viewport));
    let target = desktop_zoom(size.x, size.y);
    if (zoom - target).abs() > 0.004 {
        ctx.set_zoom_factor(target);
    }
}

#[cfg(target_os = "android")]
pub fn adapt_density(_ctx: &egui::Context) {}

pub fn theme(ctx: &egui::Context) {
    crate::signal::install_fonts(ctx);
    // The app's own palette decides the appearance, so egui must not swap in
    // its stock styles when the system theme changes.
    ctx.set_theme(egui::ThemePreference::Dark);
    let light = is_light();
    let mut visuals = if light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    visuals.panel_fill = CANVAS();
    visuals.window_fill = SURFACE();
    visuals.extreme_bg_color = FIELD();
    visuals.override_text_color = Some(INK());
    visuals.faint_bg_color = RAISED();
    visuals.code_bg_color = RAISED();
    visuals.hyperlink_color = FOCUS();
    visuals.warn_fg_color = WARNING();
    visuals.error_fg_color = DANGER();
    visuals.selection.bg_fill = SELECTED();
    visuals.selection.stroke = egui::Stroke::new(2.0_f32, FOCUS());
    // Rounder controls than before, in step with the larger card corners.
    for (widget, fill, border, radius) in [
        (&mut visuals.widgets.noninteractive, SURFACE(), LINE(), 10),
        (&mut visuals.widgets.inactive, RAISED(), OUTLINE(), 10),
        (&mut visuals.widgets.hovered, HOVER(), FOCUS(), 10),
        (&mut visuals.widgets.active, SELECTED(), FOCUS(), 10),
        (&mut visuals.widgets.open, SELECTED(), OUTLINE(), 10),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.fg_stroke = egui::Stroke::new(1.5_f32, INK());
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
        style.spacing.scroll = egui::style::ScrollStyle::floating();
    });
}

pub fn text_field(
    ui: &mut egui::Ui,
    id: &str,
    field: egui::TextEdit<'_>,
    _password: bool,
) -> egui::Response {
    let height = ui.spacing().interact_size.y;
    let field = field
        .margin(egui::Margin::symmetric(13, 5))
        .min_size(egui::vec2(0., height))
        .vertical_align(egui::Align::Center);
    text_field_with_mode(ui, id, field, _password, false)
}

pub fn multiline_field(ui: &mut egui::Ui, id: &str, field: egui::TextEdit<'_>) -> egui::Response {
    text_field_with_mode(ui, id, field, false, true)
}

pub fn certificate_field(ui: &mut egui::Ui, pem: &mut String) -> egui::Response {
    let font = egui::FontId::monospace(13.);
    let mut layout_pem = |ui: &egui::Ui, text: &str, width: f32| {
        let mut job = egui::text::LayoutJob::simple(text.into(), font.clone(), INK(), width);
        // PEM body lines have no spaces. Soft-wrap without changing the bytes
        // or adding a nested scroll area that competes with the form and IME.
        job.wrap.break_anywhere = true;
        ui.fonts(|fonts| fonts.layout_job(job))
    };
    let field = egui::TextEdit::multiline(pem)
        .font(font.clone())
        .desired_width(ui.available_width())
        .desired_rows(3)
        .margin(egui::Margin::symmetric(12, 8))
        .hint_text(RichText::new("Public CA certificate (PEM)").size(13.))
        .layouter(&mut layout_pem);
    multiline_field(ui, "peer-ca", field)
}

pub fn certificate_fingerprint(ui: &mut egui::Ui, fingerprint: String) -> egui::Response {
    ui.add(egui::Label::new(RichText::new(fingerprint).monospace()).wrap())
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
fn reveal_keyboard_field_id() -> egui::Id {
    egui::Id::new("reveal-keyboard-field")
}

#[cfg(target_os = "android")]
fn clipboard_menu_id() -> egui::Id {
    egui::Id::new("android-clipboard-menu")
}

#[cfg(target_os = "android")]
pub fn dismiss_clipboard_menu(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<egui::Id>(clipboard_menu_id()));
}

#[cfg(target_os = "android")]
pub fn set_keyboard_viewport_shrinking(ctx: &egui::Context, shrinking: bool) {
    ctx.data_mut(|data| data.insert_temp(reveal_keyboard_field_id(), shrinking));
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
    record_keyboard_field_with(response, password, multiline, false);
}

#[cfg(any(target_os = "android", test))]
fn record_keyboard_field_with(
    response: &egui::Response,
    password: bool,
    multiline: bool,
    pressed: bool,
) {
    let ctx = &response.ctx;
    let id = response.id;
    if response.enabled() && ctx.memory(|memory| memory.has_focus(id)) {
        // clicked() reads the context. Check it before taking the data lock.
        let field = KeyboardField {
            id,
            password,
            multiline,
        };
        let reopen = pressed
            || response.clicked()
            || response.long_touched()
            || response.secondary_clicked();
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
) -> egui::text_edit::TextEditOutput {
    if edits.is_empty() {
        return field.show(ui);
    }
    // TextEdit can remove IME events itself on a focus change. Restore the
    // original events, rather than truncating a list that may have shifted.
    let original = ui.input_mut(|input| {
        let original = input.events.clone();
        input.events.extend(edits);
        original
    });
    let output = field.show(ui);
    ui.input_mut(|input| input.events = original);
    output
}

fn text_field_with_mode(
    ui: &mut egui::Ui,
    id: &str,
    field: egui::TextEdit<'_>,
    _password: bool,
    _multiline: bool,
) -> egui::Response {
    let id = ui.make_persistent_id(id);
    ui.scope(|ui| {
        let field = field.id(id);
        field_corners(ui);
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
            let mut output = edit_with_events(ui, field, edits);
            let response = &output.response;
            if response.enabled() && response.secondary_clicked() {
                response.request_focus();
                if response.long_touched()
                    || !output
                        .state
                        .cursor
                        .char_range()
                        .is_some_and(|range| range.primary.index != range.secondary.index)
                {
                    if let Some(position) = response.interact_pointer_pos() {
                        let cursor = output.galley.cursor_from_pos(position - output.galley_pos);
                        output
                            .state
                            .cursor
                            .set_char_range(word_at(output.galley.text(), cursor.ccursor.index));
                        output.state.store(ui.ctx(), id);
                    }
                }
                ui.ctx().request_repaint();
            }
            output.response
        };
        #[cfg(not(target_os = "android"))]
        let response = ui.add(field);
        #[cfg(any(target_os = "android", test))]
        let pressed = {
            // egui only focuses an unfocused touch field when the finger
            // lifts, and only treats the gesture as a click if it was short.
            // Hand the field to Android on the press itself so a tap or a
            // press-and-hold opens the keyboard immediately.
            let pressed = response.enabled()
                && response.is_pointer_button_down_on()
                && ui.input(|input| input.pointer.primary_pressed());
            if pressed {
                response.request_focus();
            }
            pressed
        };
        #[cfg(any(target_os = "android", test))]
        record_keyboard_field_with(&response, _password, _multiline, pressed);
        #[cfg(target_os = "android")]
        if response.enabled() {
            let shrinking = ui.ctx().data(|data| {
                data.get_temp::<bool>(reveal_keyboard_field_id())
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
            let selected = egui::TextEdit::load_state(ui.ctx(), id)
                .and_then(|state| state.cursor.char_range())
                .is_some_and(|range| range.primary.index != range.secondary.index);
            clipboard_menu(&response, _password, _multiline, selected);
        }
        response
    })
    .inner
}

pub fn field_corners(ui: &mut egui::Ui) {
    let widgets = &mut ui.visuals_mut().widgets;
    for state in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
        &mut widgets.noninteractive,
    ] {
        state.corner_radius = egui::CornerRadius::same(10);
        state.expansion = 0.;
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
    // touch momentum and wheel scrolling keep their kinetic feel.
    egui::ScrollArea::vertical().animated(false)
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
    assert_eq!(frame(down).0, Some(second_id));
    assert_eq!(frame(vec![]).0, Some(second_id));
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

#[cfg(any(target_os = "android", test))]
fn word_at(text: &str, index: usize) -> Option<egui::text::CCursorRange> {
    use egui::text::{CCursor, CCursorRange};
    use unicode_segmentation::UnicodeSegmentation as _;

    let selection = |start, end| CCursorRange::two(CCursor::new(start), CCursor::new(end));
    // Keep egui's character offsets in logical order. Unicode word breaks keep
    // combining marks with their base; emoji and punctuation select one grapheme.
    let mut start = 0;
    let mut previous_word = None;
    for part in text.split_word_bounds() {
        let end = start + part.chars().count();
        let is_word = part.chars().any(|ch| ch.is_alphanumeric() || ch == '_');
        if index < end {
            if is_word {
                return Some(selection(start, end));
            }
            if index == start && previous_word.is_some() {
                return previous_word;
            }
            let mut offset = start;
            for cluster in part.graphemes(true) {
                let next = offset + cluster.chars().count();
                if index < next {
                    return (!cluster.chars().all(char::is_whitespace))
                        .then(|| selection(offset, next));
                }
                offset = next;
            }
        }
        previous_word = is_word.then(|| selection(start, end));
        start = end;
    }
    previous_word
}

#[cfg(test)]
#[test]
fn long_press_selects_the_word_under_the_caret() {
    let selected = |text, index| {
        let [start, end] = word_at(text, index).unwrap().sorted();
        start.index..end.index
    };
    assert_eq!(selected("héllo world", 5), 0..5);
    assert_eq!(selected("héllo world", 8), 6..11);
    assert_eq!(selected("a\u{0301} سلام", 1), 0..2);
    assert_eq!(selected("a\u{0301} سلام", 4), 3..7);
    assert_eq!(selected("👩🏽‍💻!", 2), 0..4);
    assert!(word_at("", 0).is_none());
}

#[cfg(target_os = "android")]
fn clipboard_menu(field: &egui::Response, password: bool, multiline: bool, selected: bool) {
    let ctx = &field.ctx;
    let menu_id = clipboard_menu_id();
    if field.secondary_clicked() {
        ctx.data_mut(|data| data.insert_temp(menu_id, field.id));
    }
    if ctx.data(|data| data.get_temp::<egui::Id>(menu_id)) != Some(field.id) {
        return;
    }
    let area_id = menu_id.with(field.id);
    let safe = crate::ui::safe_rect(ctx).shrink(8.);
    let anchor = field.interact_rect.intersect(safe);
    let previous = egui::AreaState::load(ctx, area_id).map(|state| state.rect());
    let dismiss = ctx.input(|input| {
        input.key_pressed(egui::Key::Escape)
            || (input.pointer.any_pressed()
                && input
                    .pointer
                    .interact_pos()
                    .is_some_and(|pos| !previous.is_some_and(|rect| rect.contains(pos))))
    });
    if !anchor.is_positive() || crate::android_host::ime_closed() || dismiss {
        dismiss_clipboard_menu(ctx);
        return;
    }
    // Anchor to the visible field, with room above the keyboard even when the
    // composer occupies the bottom of the screen.
    let above = anchor.top() - safe.top() >= 58. || safe.bottom() - anchor.bottom() < 58.;
    let position = egui::pos2(
        anchor.center().x,
        if above {
            anchor.top() - 4.
        } else {
            anchor.bottom() + 4.
        },
    );
    let menu = egui::Area::new(area_id)
        .order(egui::Order::Foreground)
        .default_width(220.)
        .constrain_to(safe)
        .pivot(if above {
            egui::Align2::CENTER_BOTTOM
        } else {
            egui::Align2::CENTER_TOP
        })
        .fixed_pos(position)
        .show(ctx, |ui| {
            egui::Frame::menu(ui.style())
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let mut event = None;
                        ui.spacing_mut().interact_size.y = 44.;
                        ui.spacing_mut().item_spacing.x = 2.;
                        ui.spacing_mut().button_padding.x = 6.;
                        if !password {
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
                        let paste = ui.button("Paste").clicked();
                        if paste {
                            match crate::android_host::paste_text() {
                                Ok(Some(text)) => {
                                    event = Some(egui::Event::Paste(
                                        crate::android_text::normalize(&text, multiline),
                                    ));
                                }
                                Ok(None) => (),
                                Err(e) => crate::android_host::report_notice(format!(
                                    "Could not read Android clipboard: {e}"
                                )),
                            }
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
                        (event, paste)
                    })
                    .inner
                })
                .inner
        });
    let (event, paste) = menu.inner;
    if event.is_some() || paste {
        field.request_focus();
        record_keyboard_field(field, password, multiline);
        ctx.data_mut(|data| {
            data.remove::<egui::Id>(menu_id);
            data.insert_temp(field.id, event);
            data.insert_temp(keep_chat_keyboard_id(), true);
        });
        ctx.request_repaint();
    }
}

pub fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(SURFACE())
        .inner_margin(16)
        .corner_radius(20)
        .stroke(egui::Stroke::new(1.0_f32, LINE()))
}

pub fn status_pill(
    ui: &mut egui::Ui,
    label: impl Into<String>,
    color: Color32,
    font_size: f32,
    min_width: f32,
) {
    let font = egui::FontId::proportional(font_size);
    let label = ui.painter().layout_no_wrap(label.into(), font, color);
    let size = egui::vec2((label.size().x + 32.).max(min_width), 30.);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let active = color == PRIMARY();
    let painter = ui.painter();
    painter.rect(
        rect,
        15,
        if active {
            crate::signal::ROOM_PILL()
        } else {
            crate::signal::SUBTLE()
        },
        (
            1.,
            if active {
                crate::signal::ROOM_PILL_OUTLINE()
            } else {
                LINE()
            },
        ),
        egui::StrokeKind::Inside,
    );
    painter.circle_filled(rect.left_center() + egui::vec2(13., 0.), 3., color);
    painter.galley(
        rect.left_center() + egui::vec2(23., -label.size().y / 2.),
        label.clone(),
        color,
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, label.text()));
}

pub fn empty_state(ui: &mut egui::Ui, title: &str, hint: &str) {
    egui::Frame::new()
        .fill(CANVAS())
        .stroke(egui::Stroke::new(1.0_f32, LINE()))
        .corner_radius(12)
        .inner_margin(12)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(title).strong());
            ui.add(egui::Label::new(RichText::new(hint).small().color(MUTED())).wrap());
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
    ui.colored_label(MUTED(), format!("Page {} of {pages}", *page + 1));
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
            (&mut visuals.inactive, PRIMARY()),
            (&mut visuals.hovered, PRIMARY_HOVER()),
            (&mut visuals.active, PRIMARY_PRESSED()),
        ] {
            widget.weak_bg_fill = fill;
            widget.bg_fill = fill;
            widget.corner_radius = egui::CornerRadius::same(10);
        }
        ui.add_enabled(
            enabled,
            egui::Button::new(RichText::new(label).strong().color(ON_PRIMARY())),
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
        CANVAS(),
        (1.0_f32, LINE()),
        egui::StrokeKind::Inside,
    );
    let label = extension_label(name);
    if !label.is_empty() {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(10.5),
            FOCUS(),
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

const BOTTOM_NAV_HEIGHT: f32 = 60.;
const BOTTOM_NAV_INSET: f32 = 16.;
pub const BOTTOM_NAV_CLEARANCE: f32 = BOTTOM_NAV_HEIGHT + BOTTOM_NAV_INSET + 18.;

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

pub fn bottom_nav(
    ctx: &egui::Context,
    safe: egui::Rect,
    items: &[(NavIcon, bool, bool); 4],
) -> Option<usize> {
    let height = BOTTOM_NAV_HEIGHT.min(safe.height() - BOTTOM_NAV_INSET);
    if height <= 0. || safe.width() <= 0. {
        return None;
    }
    let width = (safe.width() - 32.).clamp(1., 340.).min(safe.width());
    let size = egui::vec2(width, height);
    let bar = egui::Rect::from_min_size(
        egui::pos2(
            safe.center().x - size.x / 2.,
            safe.bottom() - BOTTOM_NAV_INSET - height,
        ),
        size,
    );
    egui::Area::new(egui::Id::new("floating-navigation"))
        .order(egui::Order::Foreground)
        .fixed_pos(bar.min)
        .default_size(size)
        // Clip the hit region too, even during an IME or window resize.
        .constrain_to(bar)
        .constrain(false)
        .sense(egui::Sense::hover())
        .fade_in(false)
        .show(ctx, |ui| {
            let mut shadow = ui.painter().clone();
            shadow.set_clip_rect(safe);
            shadow.add(
                egui::epaint::Shadow {
                    offset: [0, 7],
                    blur: 17,
                    spread: 0,
                    color: Color32::from_black_alpha(if is_light() { 48 } else { 110 }),
                }
                .as_shape(bar, 34),
            );
            ui.set_clip_rect(bar);
            ui.set_min_size(size);
            paint_bottom_nav(ui, bar, items)
        })
        .inner
}

/// The active tab grows to this many inactive-tab widths and shows its label.
pub const NAV_ACTIVE_WEIGHT: f32 = 2.;

fn paint_bottom_nav(
    ui: &mut egui::Ui,
    bar: egui::Rect,
    items: &[(NavIcon, bool, bool); 4],
) -> Option<usize> {
    let inner = (bar.width() - 14.).max(1.);
    let painter = ui.painter();
    crate::signal::vertical_gradient(painter, bar, 34, NAV_TOP(), NAV_BOTTOM());
    painter.rect_stroke(bar, 34, (1., NAV_OUTLINE()), egui::StrokeKind::Inside);
    let highlight = painter.add(egui::Shape::Noop);
    let duration = if crate::motion::enabled() {
        crate::motion::SECONDS as f32
    } else {
        0.
    };
    // Weights animate so the lime pill glides between tabs as they trade widths.
    let weights: Vec<f32> = items
        .iter()
        .enumerate()
        .map(|(index, &(_, active, _))| {
            let goal = if active { NAV_ACTIVE_WEIGHT } else { 1. };
            ui.ctx()
                .animate_value_with_time(ui.id().with(("tab-weight", index)), goal, duration)
        })
        .collect();
    let total: f32 = weights.iter().sum();
    let mut left = bar.left() + 7.;
    let cells: Vec<egui::Rect> = weights
        .iter()
        .map(|weight| {
            let width = inner * weight / total.max(1.);
            let cell = egui::Rect::from_min_size(
                egui::pos2(left, bar.top()),
                egui::vec2(width, bar.height()),
            );
            left += width;
            cell
        })
        .collect();
    let highlight_rect = |cell: egui::Rect| cell.shrink2(egui::vec2(3., 6.));
    let tab_radius = (bar.height() / 2. - 6.).max(0.) as u8;
    let active_width = inner * NAV_ACTIVE_WEIGHT / (items.len() as f32 - 1. + NAV_ACTIVE_WEIGHT);
    let widest_label = items.iter().fold(0_f32, |width, &(icon, _, _)| {
        let galley = painter.layout_no_wrap(
            icon.label().to_owned(),
            egui::FontId::proportional(13.),
            NAV_INK(),
        );
        width.max(galley.size().x)
    });
    // Keep the icon, gap and label inside the pill even with a narrow window.
    let font_size = 13. * ((active_width - 16. - 30.) / widest_label.max(1.)).clamp(0.7, 1.);
    let mut clicked = None;
    for (index, &(icon, active, badge)) in items.iter().enumerate() {
        let label = icon.label();
        let cell = cells[index];
        let inner_cell = highlight_rect(cell);
        let response = ui.interact(cell, ui.id().with(("tabs", index)), egui::Sense::click());
        nav_widget_info(&response, icon, active, badge);
        if !cfg!(target_os = "android") && !active && response.hovered() && !response.clicked() {
            painter.rect_filled(inner_cell, tab_radius, NAV_HOVER());
        }
        if response.has_focus() {
            painter.rect_stroke(
                inner_cell,
                tab_radius,
                egui::Stroke::new(2.0_f32, ACCENT()),
                egui::StrokeKind::Inside,
            );
        }
        let grown = ((weights[index] - 1.) / (NAV_ACTIVE_WEIGHT - 1.)).clamp(0., 1.);
        let fade = ((grown - 0.5) * 2.).clamp(0., 1.);
        let color = if active { NAV_ON_ACCENT() } else { NAV_INK() };
        let galley = painter.layout_no_wrap(
            label.to_owned(),
            egui::FontId::proportional(font_size),
            color.gamma_multiply(fade),
        );
        let gap = 8.;
        let shift = grown * (galley.size().x + gap) / 2.;
        let icon_center = egui::pos2(cell.center().x - shift, cell.center().y);
        let tab_painter = painter.with_clip_rect(cell);
        icon.paint(&tab_painter, icon_center, color);
        if fade > 0. {
            tab_painter.galley(
                egui::pos2(
                    icon_center.x + 11. + gap,
                    cell.center().y - galley.size().y / 2.,
                ),
                galley,
                color,
            );
        }
        if badge {
            tab_painter.circle_filled(icon_center + egui::vec2(11., -9.), 3., NAV_BADGE());
        }
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() {
            clicked = Some(index);
        }
    }
    if let Some(selected) = items.iter().position(|&(_, active, _)| active) {
        painter.set(
            highlight,
            egui::Shape::rect_filled(highlight_rect(cells[selected]), tab_radius, ACCENT()),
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
        (true, Some(_)) if response.is_pointer_button_down_on() => {
            (PRIMARY_PRESSED(), ON_PRIMARY())
        }
        (true, Some(_)) if response.hovered() => (PRIMARY_HOVER(), ON_PRIMARY()),
        (true, Some(fill)) => (fill, ON_PRIMARY()),
        (true, None) => {
            let visuals = ui.style().interact(&response);
            (visuals.weak_bg_fill, visuals.text_color())
        }
        (false, _) => (
            ui.visuals().widgets.noninteractive.bg_fill,
            ui.visuals().widgets.noninteractive.text_color(),
        ),
    };
    let radius = if matches!(icon, Icon::Send) { 15. } else { 8. };
    let (tile, color) = if matches!(icon, Icon::Send) && !enabled && fill.is_some() {
        (PRIMARY(), ON_PRIMARY())
    } else {
        (tile, color)
    };
    ui.painter().rect_filled(rect, radius, tile);
    if enabled && (response.hovered() || response.has_focus()) {
        ui.painter().rect_stroke(
            rect.shrink(1.),
            radius,
            egui::Stroke::new(
                2.0_f32,
                if fill.is_some() {
                    ON_PRIMARY()
                } else {
                    FOCUS()
                },
            ),
            egui::StrokeKind::Inside,
        );
    }
    paint_icon(ui.painter(), rect, icon, color, 0.);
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
        HOVER()
    } else {
        RAISED()
    };
    ui.painter().rect_filled(rect, 8., fill);
    if enabled && (response.hovered() || response.has_focus()) {
        ui.painter().rect_stroke(
            rect,
            8.,
            egui::Stroke::new(1.0_f32, FOCUS()),
            egui::StrokeKind::Inside,
        );
    }
    let color = if enabled { INK() } else { MUTED() };
    let sound = match icon {
        Icon::Speaker(on) => switch_position(ui, response, rect, on),
        _ => 0.,
    };
    paint_icon(ui.painter(), rect, icon, color, sound);
}

/// Shortens `text` with a trailing ellipsis so it fits `width` on one row.
///
/// Measuring with the real font keeps the result exact on every platform,
/// scale and font fallback, unlike clipping a laid-out paragraph. Custom rows
/// use this to keep fixed geometry without hiding words under a neighbour.
pub fn elide_text(painter: &egui::Painter, text: &str, size: f32, width: f32) -> String {
    let font = egui::FontId::proportional(size);
    elide_with_font(painter, text, &font, width)
}

pub fn elide_with_font(
    painter: &egui::Painter,
    text: &str,
    font: &egui::FontId,
    width: f32,
) -> String {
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
    if !fits("…") {
        return String::new();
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
fn paint_icon(painter: &egui::Painter, rect: egui::Rect, icon: Icon, color: Color32, sound: f32) {
    let c = rect.center();
    // Icon shapes are drawn on a 40-point grid and scale to the button.
    let k = rect.width() / 40.;
    let v = |x: f32, y: f32| c + egui::vec2(x * k, y * k);
    match icon {
        Icon::Speaker(_) => {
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
            if sound > 0. {
                let wave = egui::Stroke::new(2.4 * k, color.gamma_multiply(sound));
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
            }
            if sound < 1. {
                let cross = egui::Stroke::new(2.4 * k, color.gamma_multiply(1. - sound));
                painter.add(egui::Shape::line(vec![v(7., -6.), v(14., 5.)], cross));
                painter.add(egui::Shape::line(vec![v(14., -6.), v(7., 5.)], cross));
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
            let stroke = egui::Stroke::new(1.7_f32 * k, color);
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

/// An icon-only button with a text alternative for accessibility.
pub fn glyph_button(
    ui: &mut egui::Ui,
    glyph: crate::signal::Glyph,
    label: &str,
    danger: bool,
    enabled: bool,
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
    let fill = if !enabled {
        ui.visuals().widgets.noninteractive.bg_fill
    } else if response.is_pointer_button_down_on() {
        PRIMARY_PRESSED()
    } else if response.hovered() {
        HOVER()
    } else {
        RAISED()
    };
    ui.painter().rect_filled(rect, 8., fill);
    if enabled && (response.hovered() || response.has_focus()) {
        ui.painter().rect_stroke(
            rect.shrink(1.),
            8.,
            egui::Stroke::new(2.0_f32, FOCUS()),
            egui::StrokeKind::Inside,
        );
    }
    let color = if !enabled {
        MUTED()
    } else if danger {
        DANGER()
    } else {
        INK()
    };
    glyph.paint(ui.painter(), rect.center(), 19., color);
    if enabled {
        response.on_hover_text(label)
    } else {
        response.on_disabled_hover_text(label)
    }
}

pub fn format_transfer_size(bytes: u64) -> String {
    const UNITS: [(&str, u64); 4] = [
        ("GB", 1024 * 1024 * 1024),
        ("MB", 1024 * 1024),
        ("KB", 1024),
        ("B", 1),
    ];
    let (unit, scale) = UNITS
        .into_iter()
        .find(|(_, scale)| bytes >= *scale)
        .unwrap_or(("B", 1));
    if scale == 1 {
        format!("{bytes} {unit}")
    } else {
        format!("{:.1} {unit}", bytes as f64 / scale as f64)
    }
}

pub fn format_transfer_speed(bytes_per_second: f64) -> String {
    if !bytes_per_second.is_finite() || bytes_per_second <= 0. {
        return "—".into();
    }
    const UNITS: [(&str, f64); 4] = [
        ("GB/s", 1024. * 1024. * 1024.),
        ("MB/s", 1024. * 1024.),
        ("KB/s", 1024.),
        ("B/s", 1.),
    ];
    let (unit, scale) = UNITS
        .into_iter()
        .find(|(_, scale)| bytes_per_second >= *scale)
        .unwrap_or(("B/s", 1.));
    if scale == 1. {
        format!("{:.0} {unit}", bytes_per_second)
    } else {
        format!("{:.1} {unit}", bytes_per_second / scale)
    }
}

/// A compact transfer row with size, speed, percentage, progress bar and cancel.
/// Returns true when the trash button was clicked.
pub fn transfer_row(
    ui: &mut egui::Ui,
    direction: &str,
    name: &str,
    loaded: u64,
    total: u64,
    speed: f64,
    cancel_label: &str,
) -> bool {
    let mut cancel = false;
    egui::Frame::new()
        .fill(RAISED())
        .stroke(egui::Stroke::new(1.0_f32, LINE()))
        .inner_margin(10)
        .corner_radius(10)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - 56.).max(60.));
                    ui.add(
                        egui::Label::new(RichText::new(format!("{direction} · {name}")).strong())
                            .truncate(),
                    )
                    .on_hover_text(name);
                    let percent = if total > 0 {
                        (loaded.min(total) as f64 * 100. / total as f64).round()
                    } else {
                        0.
                    };
                    let total_text = if total > 0 {
                        format_transfer_size(total)
                    } else {
                        "—".into()
                    };
                    ui.label(
                        RichText::new(format!(
                            "{} / {}  ·  {}  ·  {:.0}%",
                            format_transfer_size(loaded),
                            total_text,
                            format_transfer_speed(speed),
                            percent
                        ))
                        .small()
                        .color(MUTED()),
                    );
                });
                if ui
                    .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        glyph_button(ui, crate::signal::Glyph::Trash, cancel_label, true, true)
                    })
                    .inner
                    .clicked()
                {
                    cancel = true;
                }
            });
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 6.), egui::Sense::hover());
            ui.painter().rect_filled(rect, 3., LINE());
            let fraction = if total > 0 {
                (loaded as f32 / total as f32).clamp(0., 1.)
            } else {
                0.
            };
            if fraction > 0. {
                let mut fill = rect;
                fill.max.x = rect.min.x + rect.width() * fraction;
                ui.painter().rect_filled(fill, 3., PRIMARY());
            }
        });
    cancel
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

pub fn host_https(ui: &mut egui::Ui, on: &mut bool, compact: bool) -> egui::Response {
    let width = if compact { 110. } else { ui.available_width() };
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(width, 30.), egui::Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            ui.is_enabled(),
            *on,
            "Use HTTPS",
        )
    });
    let left = rect.left_center();
    crate::signal::Glyph::Shield.paint(ui.painter(), left + egui::vec2(9., 0.), 19., PRIMARY());
    ui.painter().text(
        left + egui::vec2(if compact { 24. } else { 28. }, 0.),
        egui::Align2::LEFT_CENTER,
        if compact { "HTTPS" } else { "Use HTTPS" },
        egui::FontId::proportional(14.),
        INK(),
    );
    let center = rect.right_center() - egui::vec2(20., 0.);
    let track = egui::Rect::from_center_size(center, egui::vec2(38., 22.));
    paint_switch(ui, &response, track, *on, 8.);
    focus_ring(ui, &response, 10.);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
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
            if response.hovered() {
                HOVER()
            } else {
                CANVAS()
            },
            (1., LINE()),
            egui::StrokeKind::Inside,
        );
        rect.right() - 34.
    } else {
        rect.left() + 23.
    };
    let track = egui::Rect::from_center_size(egui::pos2(track_x, mid), egui::vec2(44., 26.));
    let visuals = ui.style().interact(&response);
    paint_switch(ui, &response, track, *on, 10.);
    if response.has_focus() || response.hovered() {
        ui.painter().rect_stroke(
            track.expand(2.),
            13.,
            egui::Stroke::new(2.0_f32, FOCUS()),
            egui::StrokeKind::Outside,
        );
    }
    let text_x = if full_row {
        rect.left() + 10.
    } else {
        track.right() + 12.
    };
    let pos = egui::pos2(text_x, mid - text.size().y / 2.);
    ui.painter().galley(pos, text, visuals.text_color());
    response
}

fn paint_switch(
    ui: &egui::Ui,
    response: &egui::Response,
    track: egui::Rect,
    on: bool,
    radius: f32,
) {
    let t = switch_position(ui, response, track, on);
    let inset = radius + 3.;
    ui.painter()
        .rect_filled(track, 11., OUTLINE().lerp_to_gamma(PRIMARY(), t));
    ui.painter().circle_filled(
        egui::pos2(
            egui::lerp(track.left() + inset..=track.right() - inset, t),
            track.center().y,
        ),
        radius,
        CANVAS().lerp_to_gamma(ON_PRIMARY(), t),
    );
}

fn switch_position(ui: &egui::Ui, response: &egui::Response, rect: egui::Rect, on: bool) -> f32 {
    let now = ui.input(|i| i.time);
    let animate = ui.is_rect_visible(rect) && crate::motion::enabled();
    let (position, moving) = ui.data_mut(|data| {
        data.get_temp_mut_or_insert_with(response.id.with("switch-motion"), || {
            crate::motion::Toggle::new(on)
        })
        .sample(now, on, animate)
    });
    if moving {
        ui.ctx().request_repaint_after(crate::motion::FRAME);
    }
    position
}

#[derive(Default)]
struct MessageClock;

impl egui::cache::ComputerMut<(i64, i64), Option<time::OffsetDateTime>> for MessageClock {
    fn compute(&mut self, (seconds, _minute): (i64, i64)) -> Option<time::OffsetDateTime> {
        let date = time::OffsetDateTime::from_unix_timestamp(seconds).ok()?;
        Some(date.to_offset(time::UtcOffset::local_offset_at(date).ok()?))
    }
}

fn chat_day(ui: &mut egui::Ui, label: &str) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 19.), egui::Sense::hover());
    let center = rect.center();
    let painter = ui.painter();
    if rect.width() > 120. {
        let stroke = egui::Stroke::new(1.0_f32, LINE());
        painter.hline(rect.left()..=(center.x - 48.), center.y, stroke);
        painter.hline((center.x + 48.)..=rect.right(), center.y, stroke);
    }
    painter.text(
        center,
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(10.),
        MUTED(),
    );
}

fn sent_time(msg: &Message, local: Option<time::OffsetDateTime>) -> String {
    let clock = local.map(|date| (date.hour(), date.minute())).or_else(|| {
        let (hour, minute) = msg.time.split_once(':')?;
        let (hour, minute) = (hour.parse::<u8>().ok()?, minute.parse::<u8>().ok()?);
        (hour < 24 && minute < 60).then_some((hour, minute))
    });
    match clock {
        Some((hour, minute)) => format!(
            "Sent {}:{minute:02} {}",
            (hour + 11) % 12 + 1,
            if hour < 12 { "AM" } else { "PM" }
        ),
        None => format!("Sent {}", msg.time),
    }
}

fn bubble(ui: &mut egui::Ui, msg: &Message, local: Option<time::OffsetDateTime>, outgoing: bool) {
    use crate::native_text;
    use crate::signal::Glyph;
    let font = egui::FontId::proportional(14.);
    let compact = ui.available_width() < 500.;
    let max_width = ui.available_width() * if compact { 0.82 } else { 0.55 };
    let content = (max_width - 28.).max(1.);
    let measured = native_text::layout(ui.ctx(), &msg.message, font.clone(), INK(), content, None);
    let natural = measured.size().x;
    let extra_width = if compact { 52. } else { 94. };
    let min_width = match (compact, outgoing) {
        (true, true) => 254.,
        (true, false) => 280.,
        (false, true) => 286.,
        (false, false) => 360.,
    };
    let width = (natural + extra_width).max(min_width).min(max_width);
    let align = if outgoing {
        egui::Align::Max
    } else {
        egui::Align::Min
    };
    ui.with_layout(egui::Layout::top_down(align), |ui| {
        egui::Frame::new()
            .fill(if outgoing { SELECTED() } else { SURFACE() })
            .stroke(egui::Stroke::new(
                1.0_f32,
                if outgoing { COPY_OUTLINE() } else { LINE() },
            ))
            .inner_margin(egui::Margin {
                left: 13,
                right: 13,
                top: 12,
                bottom: 2,
            })
            .corner_radius(if outgoing {
                egui::CornerRadius {
                    nw: 15,
                    ne: 15,
                    sw: 15,
                    se: 4,
                }
            } else {
                egui::CornerRadius {
                    nw: 15,
                    ne: 15,
                    sw: 4,
                    se: 15,
                }
            })
            .show(ui, |ui| {
                ui.set_width((width - 28.).max(1.));
                ui.spacing_mut().item_spacing.y = 2.;
                // The outer alignment places the bubble, not its contents.
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    crate::signal::row(ui, 19., |ui| {
                        let start = ui.cursor().left();
                        let name = if msg.username.trim().is_empty() {
                            "User"
                        } else {
                            &msg.username
                        };
                        let timestamp = sent_time(msg, local);
                        let time_width = ui
                            .painter()
                            .layout_no_wrap(
                                timestamp.clone(),
                                egui::FontId::proportional(11.),
                                MUTED(),
                            )
                            .size()
                            .x;
                        let name_width =
                            (ui.available_width() - ui.spacing().item_spacing.x - time_width - 5.)
                                .max(1.);
                        let name_font = crate::signal::emphasis(13.);
                        let first_line = name.lines().next().unwrap_or("User");
                        if native_text::needs_shaping(first_line) {
                            let block = native_text::layout(
                                ui.ctx(),
                                first_line,
                                name_font,
                                PRIMARY(),
                                name_width,
                                Some(1),
                            );
                            native_text::show(ui, name, &block).on_hover_text(name);
                        } else {
                            let name =
                                elide_with_font(ui.painter(), first_line, &name_font, name_width);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(name).font(name_font).color(PRIMARY()),
                                )
                                .selectable(false),
                            )
                            .on_hover_text(&msg.username);
                        }
                        let gap = start + 47. - ui.cursor().left();
                        if gap > 0. && ui.available_width() >= time_width + gap {
                            ui.add_space(gap);
                        }
                        ui.add(
                            egui::Label::new(RichText::new(timestamp).size(11.).color(MUTED()))
                                .selectable(false),
                        );
                    });
                    if native_text::needs_shaping(&msg.message) {
                        let available = ui.available_width();
                        let block = if available < content {
                            native_text::layout(
                                ui.ctx(),
                                &msg.message,
                                font,
                                INK(),
                                available,
                                None,
                            )
                        } else {
                            measured
                        };
                        native_text::show(ui, &msg.message, &block);
                    } else {
                        ui.add(
                            egui::Label::new(RichText::new(&msg.message).size(14.))
                                .wrap()
                                .selectable(false),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        let (target, _) =
                            ui.allocate_exact_size(egui::vec2(44., 35.), egui::Sense::hover());
                        let response =
                            icon_button_at(ui, target, "copy-message", "Copy message", true)
                                .on_hover_cursor(egui::CursorIcon::Copy);
                        let tile = egui::Rect::from_center_size(
                            target.center() + egui::vec2(8., -2.),
                            egui::Vec2::splat(28.),
                        );
                        let clicked = response.clicked();
                        #[cfg(target_os = "android")]
                        if clicked
                            || (response.is_pointer_button_down_on()
                                && ui.input(|input| input.pointer.any_pressed()))
                        {
                            preserve_chat_keyboard(ui.ctx());
                        }
                        let copied = clicked && copy_message(ui.ctx(), &msg.message);
                        let now = ui.input(|input| input.time);
                        let feedback_id = response.id.with("copy-feedback");
                        if copied {
                            ui.data_mut(|data| data.insert_temp(feedback_id, now + 1.0));
                        }
                        let show_feedback = ui.data_mut(|data| {
                            let active = data
                                .get_temp::<f64>(feedback_id)
                                .is_some_and(|until| now < until);
                            if !active {
                                data.remove::<f64>(feedback_id);
                            }
                            active
                        });
                        // Transparent at rest and borderless: hover is the only fill.
                        if response.hovered() && !show_feedback {
                            ui.painter().rect_filled(
                                tile,
                                8,
                                PRIMARY().gamma_multiply(if is_light() { 0.14 } else { 0.2 }),
                            );
                        }
                        if show_feedback {
                            Glyph::Check.paint(ui.painter(), tile.center(), 19., PRIMARY());
                            if copied {
                                ui.ctx()
                                    .request_repaint_after(std::time::Duration::from_secs(1));
                            }
                        } else {
                            let tint = if response.hovered() {
                                PRIMARY_HOVER()
                            } else {
                                PRIMARY()
                            };
                            Glyph::Copy.paint(ui.painter(), tile.center(), 17., tint);
                        }
                        focus_ring(ui, &response, 8.);
                    });
                });
            });
    });
}

pub fn conversation(
    ui: &mut egui::Ui,
    messages: &[std::sync::Arc<Message>],
    outgoing: &std::collections::BTreeSet<u64>,
    max_height: f32,
    show_dates: bool,
) {
    if max_height < 1. {
        return;
    }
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
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = if ui.available_width() < 500. {
                12.
            } else {
                20.
            };
            let now = time::OffsetDateTime::now_utc();
            let today = show_dates.then(|| time::OffsetDateTime::now_local().unwrap_or(now).date());
            // Expire cached offsets so a system time zone change takes effect.
            let minute = now.unix_timestamp().div_euclid(60);
            let mut previous = None;
            for message in messages {
                let local = message.sent_at.and_then(|seconds| {
                    ui.memory_mut(|memory| {
                        memory
                            .caches
                            .cache::<egui::cache::FrameCache<_, MessageClock>>()
                            .get((seconds, minute))
                    })
                });
                if let Some(today) = today {
                    let date = local
                        .or_else(|| {
                            time::OffsetDateTime::from_unix_timestamp(message.sent_at?).ok()
                        })
                        .map(|date| date.date());
                    if let Some(date) = date.filter(|date| Some(*date) != previous) {
                        let label = if date == today {
                            "TODAY".into()
                        } else {
                            date.to_string()
                        };
                        let gap = ui.spacing().item_spacing.y;
                        ui.spacing_mut().item_spacing.y = 10.;
                        chat_day(ui, &label);
                        ui.spacing_mut().item_spacing.y = gap;
                    }
                    previous = date;
                }
                ui.push_id(message.id, |ui| {
                    bubble(ui, message, local, outgoing.contains(&message.id));
                });
            }
        });
}

/// A paint-only focus cue for controls drawn without egui's button widget.
pub fn focus_ring(ui: &egui::Ui, response: &egui::Response, radius: f32) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect.shrink(1.),
            radius,
            (2., FOCUS()),
            egui::StrokeKind::Inside,
        );
    }
}

#[cfg(target_os = "android")]
fn preserve_chat_keyboard(ctx: &egui::Context) {
    if let Some(field) =
        crate::android_host::active_keyboard_field().filter(|field| field.multiline)
    {
        if let Some(response) = ctx
            .read_response(field.id)
            .filter(|response| response.enabled())
        {
            response.request_focus();
            ctx.data_mut(|data| {
                data.insert_temp(KEYBOARD_FIELD, Some((field, false)));
                data.insert_temp(keep_chat_keyboard_id(), true);
            });
            ctx.request_repaint();
        }
    }
}

pub fn copy_text(_ctx: &egui::Context, text: &str) -> anyhow::Result<()> {
    #[cfg(target_os = "android")]
    {
        crate::android_host::copy_text(text)
    }
    #[cfg(not(target_os = "android"))]
    {
        _ctx.copy_text(text.to_owned());
        Ok(())
    }
}

fn copy_message(ctx: &egui::Context, text: &str) -> bool {
    match copy_text(ctx, text) {
        Ok(()) => true,
        Err(error) => {
            #[cfg(target_os = "android")]
            crate::android_host::report_notice(format!("Could not copy message: {error}"));
            #[cfg(not(target_os = "android"))]
            eprintln!("Could not copy message: {error}");
            false
        }
    }
}

fn message_editor(ui: &mut egui::Ui, draft: &mut String, height: f32) -> (egui::Response, bool) {
    let id = ui.make_persistent_id("chat-message");
    #[cfg(target_os = "android")]
    let edits = {
        let menu_event = ui.data_mut(|data| data.remove_temp::<Option<egui::Event>>(id).flatten());
        if menu_event.is_some() && ui.is_enabled() {
            ui.memory_mut(|memory| memory.request_focus(id));
        }
        let mut edits = if ui.is_enabled() && ui.memory(|memory| memory.has_focus(id)) {
            crate::android_host::take_keyboard_events(id, ui.ctx())
        } else {
            Vec::new()
        };
        edits.extend(menu_event);
        edits
    };
    #[cfg(not(target_os = "android"))]
    let edits = Vec::new();
    let (field, send, _selected) = crate::chat_editor::show(ui, id, draft, height, edits);
    #[cfg(any(target_os = "android", test))]
    record_keyboard_field(&field, false, true);
    #[cfg(target_os = "android")]
    if field.enabled() {
        let shrinking = ui.data(|data| {
            data.get_temp::<bool>(reveal_keyboard_field_id())
                .unwrap_or(false)
        });
        if field.has_focus() && (shrinking || field.gained_focus()) {
            reveal_keyboard_field(
                ui,
                field.rect.intersect(ui.clip_rect()).union(
                    ui.output(|out| out.ime.map(|ime| ime.cursor_rect))
                        .unwrap_or(field.rect),
                ),
            );
        }
        clipboard_menu(&field, false, true, _selected);
    }
    (field, send)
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
                Event::Ime(ImeEvent::Commit("あ سلام नमस्ते 👩🏽‍💻".into())),
                press(),
                release()
            ]
        ),
        (false, "Hello\nあ سلام नमस्ते 👩🏽‍💻".into())
    );
    assert!(frame(true, vec![press(), release()]).0);
    assert!(!frame(false, vec![press(), release()]).0);
}

pub fn display_name(ui: &mut egui::Ui, username: &mut String) -> bool {
    use crate::signal::Glyph;
    use unicode_segmentation::UnicodeSegmentation as _;
    let editor_font = egui::TextStyle::Body.resolve(ui.style());
    crate::native_text::add_editor_fallbacks(ui.ctx(), username, &editor_font);
    card()
        .inner_margin(egui::Margin::symmetric(9, 8))
        .corner_radius(14)
        .show(ui, |ui| {
            crate::signal::row(ui, 36., |ui| {
                let (badge, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(36.), egui::Sense::hover());
                let initial = username.trim().graphemes(true).next().unwrap_or("U");
                ui.painter().rect_filled(badge, 10, SELECTED());
                crate::native_text::single_line(
                    ui.painter(),
                    badge.center(),
                    egui::Align2::CENTER_CENTER,
                    &initial.to_uppercase(),
                    egui::FontId::proportional(15.),
                    PRIMARY(),
                    badge.width() - 4.,
                );
                let width = (ui.available_width() - ui.spacing().item_spacing.x - 36.).max(24.);
                let result = ui
                    .allocate_ui_with_layout(
                        egui::vec2(width, 36.),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 0.;
                            let label =
                                ui.label(RichText::new("Display name").size(11.).color(MUTED()));
                            text_field_with_mode(
                                ui,
                                "chat-name",
                                egui::TextEdit::singleline(username)
                                    .hint_text("User")
                                    .frame(false)
                                    .margin(egui::Margin::ZERO)
                                    .desired_width(width),
                                false,
                                false,
                            )
                            .labelled_by(label.id)
                        },
                    )
                    .inner;
                let (target, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(36.), egui::Sense::hover());
                let edit =
                    icon_button_at(ui, target, "edit-display-name", "Edit display name", true);
                Glyph::Edit.paint(
                    ui.painter(),
                    target.center(),
                    19.,
                    if edit.hovered() { PRIMARY() } else { MUTED() },
                );
                focus_ring(ui, &edit, 8.);
                if edit.clicked() {
                    result.request_focus();
                    #[cfg(any(target_os = "android", test))]
                    {
                        record_keyboard_field(&result, false, false);
                        ui.data_mut(|data| data.insert_temp(keep_chat_keyboard_id(), true));
                    }
                }
                result.changed()
            })
        })
        .inner
}

pub fn composer(ui: &mut egui::Ui, draft: &mut String, ready: bool, message_height: f32) -> bool {
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), message_height),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().interact_size = egui::vec2(48., 48.);
            let width = (ui.available_width() - 48. - ui.spacing().item_spacing.x).max(44.);
            // Fixed viewport: a long draft scrolls inside the editor instead
            // of pushing the conversation, Send, or the dock offscreen.
            let (_field, enter) = ui
                .allocate_ui_with_layout(
                    egui::vec2(width, message_height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        let mut frame = egui::Frame::new()
                            .corner_radius(18)
                            .fill(crate::signal::CHAT_FIELD())
                            .inner_margin(egui::Margin::symmetric(14, 14))
                            .stroke(egui::Stroke::new(1.0_f32, OUTLINE()))
                            .begin(ui);
                        let inner_height = (message_height - 30.).max(1.);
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
                            frame.frame.stroke.color = FOCUS();
                        }
                        frame.end(ui);
                        (field, enter)
                    },
                )
                .inner;
            let can_send = ready && !draft.trim().is_empty();
            let send = icon_button_on(ui, Icon::Send, "Send message", can_send, Some(PRIMARY()));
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
    let height = 42.;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.;
        let button_width = 44.;
        let width = (ui.available_width() - button_width * 3. - 7.).max(0.);
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click_and_drag());
        ui.painter()
            .rect_filled(rect, 0., crate::signal::TITLE_BAR());
        if width >= 48. {
            // Keep the drag area behind the mark.
            let center = egui::pos2(rect.left() + 27., rect.center().y);
            let tile = egui::Rect::from_center_size(center, egui::Vec2::splat(28.));
            ui.painter().rect_filled(tile, 8, SELECTED());
            crate::signal::Glyph::Link.paint(ui.painter(), center, 22., PRIMARY());
        }
        if response.dragged() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
        let button = |ui: &mut egui::Ui, name: &str, cmd, hot| {
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(button_width, height), egui::Sense::click());
            ui.painter()
                .rect_filled(rect, 0., crate::signal::TITLE_BAR());
            if response.hovered() {
                ui.painter()
                    .rect_filled(rect, 0., if hot { DANGER() } else { HOVER() });
            }
            let color = match (hot, response.hovered()) {
                (true, true) => ON_PRIMARY(),
                (true, false) => INK(),
                _ => MUTED(),
            };
            let point = |x, y| rect.center() + egui::vec2(x, y);
            let stroke = egui::Stroke::new(1.5_f32, color);
            let painter = ui.painter();
            match name {
                "Minimize" => {
                    painter.line_segment([point(-4., 0.), point(4., 0.)], stroke);
                }
                "Close" => {
                    painter.line_segment([point(-4., -4.), point(4., 4.)], stroke);
                    painter.line_segment([point(-4., 4.), point(4., -4.)], stroke);
                }
                "Restore" => {
                    painter.add(egui::Shape::line(
                        vec![
                            point(-2., -5.),
                            point(5., -5.),
                            point(5., 2.),
                            point(3., 2.),
                        ],
                        stroke,
                    ));
                    painter.rect_stroke(
                        egui::Rect::from_min_max(point(-5., -2.), point(2., 5.)),
                        0,
                        stroke,
                        egui::StrokeKind::Inside,
                    );
                }
                _ => {
                    painter.rect_stroke(
                        egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(10.)),
                        0,
                        stroke,
                        egui::StrokeKind::Inside,
                    );
                }
            }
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
            "Minimize",
            egui::ViewportCommand::Minimized(true),
            false,
        );
        button(
            ui,
            if maximized { "Restore" } else { "Maximize" },
            egui::ViewportCommand::Maximized(!maximized),
            false,
        );
        button(ui, "Close", egui::ViewportCommand::Close, true);
        let (edge, _) = ui.allocate_exact_size(egui::vec2(7., height), egui::Sense::hover());
        ui.painter()
            .rect_filled(edge, 0., crate::signal::TITLE_BAR());
    });
    let rect = ui.max_rect();
    ui.painter()
        .hline(rect.x_range(), rect.top() + height - 1., (1., LINE()));
}
