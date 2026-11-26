// SPDX-License-Identifier: GPL-3.0-only

use smithay::{
    backend::input::InputTime,
    input::pointer::MotionEvent,
    output::Output,
    utils::{Logical, Point, SERIAL_COUNTER},
};

use super::{PointerExt, SeatExt, WindowId};
use crate::{Monotile, config::Direction};

impl Monotile {
    pub fn update_focus(&mut self) {
        self.set_keyboard_focus(self.state.seat_mon().tag().focused_id());
        self.refresh_pointer_focus();
    }

    pub fn activate_output_at(&mut self, pos: Point<f64, Logical>) {
        // TODO: move to seat
        let Some(output) = self.state.monitors.output_at(pos) else {
            return;
        };
        if self.state.seat.active_output() == *output {
            return;
        }
        self.state.seat.set_active_output(output);
        self.state.ipc.dirty = true;
        self.update_focus();
        self.backend.schedule_render_all();
    }

    pub fn focus_output(&mut self, from: &Output, direction: Direction) {
        if self.state.seat.get_pointer().unwrap().is_grabbed() {
            return;
        }
        let Some(target) = self.state.monitors.neighbour(from, direction) else {
            return;
        };
        let center = target.geometry.loc + target.geometry.size.to_point().downscale(2.0);
        self.send_pointer_motion(center);
        self.activate_output_at(center);
    }

    pub fn refresh_pointer_focus(&mut self) {
        let location = self.state.seat.get_pointer().unwrap().current_location();
        self.send_pointer_motion(location);
    }

    pub fn set_keyboard_focus(&mut self, id: Option<WindowId>) {
        if id != self.state.windows.focused {
            self.dismiss_popup_grab();
        }

        // if locked, focus the lock surface
        if self.state.locked() {
            let surface = self
                .state
                .seat_mon()
                .lock_surface
                .as_ref()
                .map(|ls| ls.wl_surface().clone());
            if let Some(kb) = self.state.seat.get_keyboard() {
                kb.set_focus(self, surface, SERIAL_COUNTER.next_serial());
            }
            return;
        }

        // if exclusive layer exists, focus it
        if let Some(surface) = self.state.monitors.exclusive_layer() {
            self.dismiss_popup_grab();
            if let Some(kb) = self.state.seat.get_keyboard() {
                kb.set_focus(self, Some(surface), SERIAL_COUNTER.next_serial());
            }
            return;
        }

        // unfocus previous
        let previous = self.state.windows.focused;
        if previous != id
            && let Some(old) = previous
        {
            if let Some(we) = self.state.windows.get_mut(old) {
                we.set_focused(false);
            }
            self.state.windows.focused = None;
        }

        // if none of the above, focus window
        if let Some(id) = id {
            if let Some(we) = self.state.windows.get_mut(id) {
                we.set_focused(true);
                self.state.seat.set_active_output(&we.output);
            }
            self.state.seat_mon_mut().tag_mut().promote(id);
            self.state.windows.focused = id.into();
        }

        let target = self.state.windows.focused_surface();
        if let Some(kb) = self.state.seat.get_keyboard() {
            kb.set_focus(self, target, SERIAL_COUNTER.next_serial());
        }

        // warp the cursor
        if self.state.config.seats["seat0"].cursor_warp
            && previous != id
            && let Some(id) = id
        {
            self.warp_cursor(id);
        }
        self.state.ipc.dirty = true;
    }

    pub(crate) fn warp_cursor(&mut self, id: WindowId) {
        let Some(mut rect) = self.state.monitors.window_rect(&self.state.windows, id) else {
            return;
        };
        rect.loc += self.state.windows[id].output.current_location();
        let rect = rect.to_f64();
        let pointer = self.state.seat.get_pointer().unwrap();
        if rect.contains(pointer.current_location()) {
            return;
        }

        let center = rect.loc + rect.size.to_point().downscale(2.0);
        self.send_pointer_motion(center);
    }

    fn send_pointer_motion(&mut self, location: Point<f64, Logical>) {
        let pointer = self.state.seat.get_pointer().unwrap();
        let under = self.state.surface_under(location);
        if pointer.locked(under.surface.as_ref()) {
            return;
        }
        pointer.motion(
            self,
            under.surface,
            &MotionEvent {
                location,
                serial: SERIAL_COUNTER.next_serial(),
                time: InputTime::now(),
            },
        );
        pointer.frame(self);
    }
}
