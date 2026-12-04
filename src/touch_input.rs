use eframe::egui::{Event, TouchPhase};

#[derive(Default)]
pub struct TouchInput {
    pending_gone: bool,
}

impl TouchInput {
    pub fn prepare(&mut self, events: &mut Vec<Event>) {
        // egui-winit clears the emulated pointer immediately after touch-up.
        // egui's ScrollArea needs its velocity on that frame to start a fling.
        if std::mem::take(&mut self.pending_gone) {
            events.insert(0, Event::PointerGone);
        }

        let release = events.windows(3).rposition(|sequence| {
            matches!(
                sequence,
                [
                    Event::Touch {
                        phase: TouchPhase::End,
                        ..
                    },
                    Event::PointerButton { pressed: false, .. },
                    Event::PointerGone
                ]
            )
        });
        if let Some(index) = release {
            let gone = index + 2;
            // If another pointer event followed the release in the same batch,
            // its position or cancellation takes precedence.
            if !events[gone + 1..].iter().any(|event| {
                matches!(
                    event,
                    Event::PointerMoved(_) | Event::PointerButton { .. } | Event::PointerGone
                )
            }) {
                events.remove(gone);
                self.pending_gone = true;
            }
        }
    }

    pub fn needs_cleanup(&self) -> bool {
        self.pending_gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Context, Modifiers, PointerButton, Pos2, RawInput, TouchDeviceId, TouchId};

    fn touch(phase: TouchPhase, pos: Pos2) -> Event {
        Event::Touch {
            device_id: TouchDeviceId(0),
            id: TouchId(0),
            phase,
            pos,
            force: None,
        }
    }

    fn button(pressed: bool, pos: Pos2) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn touch_release_preserves_fling_velocity_then_clears_pointer() {
        let ctx = Context::default();
        let mut touch_input = TouchInput::default();
        let mut frame = |time, mut events| {
            touch_input.prepare(&mut events);
            let _ = ctx.run(
                RawInput {
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |_| {},
            );
            (
                ctx.input(|input| input.pointer.velocity().y),
                touch_input.needs_cleanup(),
            )
        };

        let start = Pos2::new(20., 100.);
        let middle = Pos2::new(20., 80.);
        let end = Pos2::new(20., 60.);
        frame(
            0.00,
            vec![
                touch(TouchPhase::Start, start),
                Event::PointerMoved(start),
                button(true, start),
            ],
        );
        frame(
            0.02,
            vec![touch(TouchPhase::Move, middle), Event::PointerMoved(middle)],
        );
        let (velocity, cleanup) = frame(
            0.04,
            vec![
                touch(TouchPhase::End, end),
                button(false, end),
                Event::PointerGone,
            ],
        );
        assert!(cleanup && velocity < -100.);
        assert_eq!(frame(0.06, Vec::new()), (0., false));
        assert!(ctx.input(|input| input.pointer.latest_pos().is_none()));
    }
}
