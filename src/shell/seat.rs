// SPDX-License-Identifier: GPL-3.0-only

use std::cell::RefCell;

use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    desktop::PopupGrab,
    input::{Seat, pointer::PointerHandle},
    output::Output,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, Rectangle},
    wayland::pointer_constraints::{PointerConstraint, with_pointer_constraint},
};

use super::{OutputExt, monitor::clamp_inside};
use crate::Monotile;

struct ActiveOutput(RefCell<Output>);

#[derive(Default)]
struct ActivePopupGrab(RefCell<Option<PopupGrab<Monotile>>>);

pub trait SeatExt {
    fn active_output(&self) -> Output;
    fn set_active_output(&self, output: &Output);
    fn set_popup_grab(&self, grab: PopupGrab<Monotile>);
    fn take_popup_grab(&self) -> Option<PopupGrab<Monotile>>;

    fn exclusive_layer(&self) -> Option<WlSurface> {
        self.active_output().exclusive_layer()
    }
}

pub trait PointerExt {
    fn confined_position(
        &self,
        pos: Point<f64, Logical>,
        target: Option<&(WlSurface, Point<f64, Logical>)>,
    ) -> Point<f64, Logical>;
    fn locked(&self, target: Option<&(WlSurface, Point<f64, Logical>)>) -> bool;
    fn activate_constraint(&self, target: Option<&(WlSurface, Point<f64, Logical>)>);
    fn deactivate_constraint(&self);
}

impl SeatExt for Seat<Monotile> {
    fn active_output(&self) -> Output {
        self.user_data()
            .get::<ActiveOutput>()
            .expect("set when the first monitor was added")
            .0
            .borrow()
            .clone()
    }

    fn set_active_output(&self, output: &Output) {
        let data = self.user_data();
        data.insert_if_missing(|| ActiveOutput(RefCell::new(output.clone())));
        *data.get::<ActiveOutput>().unwrap().0.borrow_mut() = output.clone();
    }

    fn set_popup_grab(&self, grab: PopupGrab<Monotile>) {
        let data = self.user_data();
        data.insert_if_missing(ActivePopupGrab::default);
        data.get::<ActivePopupGrab>().unwrap().0.replace(Some(grab));
    }

    fn take_popup_grab(&self) -> Option<PopupGrab<Monotile>> {
        self.user_data().get::<ActivePopupGrab>()?.0.take()
    }
}

impl PointerExt for PointerHandle<Monotile> {
    fn confined_position(
        &self,
        pos: Point<f64, Logical>,
        target: Option<&(WlSurface, Point<f64, Logical>)>,
    ) -> Point<f64, Logical> {
        let Some((surface, surface_loc)) = target else {
            return pos;
        };
        let confined = with_pointer_constraint(surface, self, |constraint| {
            let Some(constraint) = constraint else {
                return false;
            };
            match &*constraint {
                PointerConstraint::Confined(_) => constraint.is_active(),
                PointerConstraint::Locked(_) => false,
            }
        });
        if !confined {
            return pos;
        }
        let size = with_renderer_surface_state(surface, |state| state.surface_size());
        let Some(size) = size.flatten() else {
            return pos;
        };
        clamp_inside(pos, Rectangle::new(*surface_loc, size.to_f64()))
    }

    fn locked(&self, target: Option<&(WlSurface, Point<f64, Logical>)>) -> bool {
        let Some((surface, _)) = target else {
            return false;
        };
        with_pointer_constraint(surface, self, |constraint| {
            let Some(constraint) = constraint else {
                return false;
            };
            match &*constraint {
                PointerConstraint::Locked(_) => constraint.is_active(),
                PointerConstraint::Confined(_) => false,
            }
        })
    }

    fn activate_constraint(&self, target: Option<&(WlSurface, Point<f64, Logical>)>) {
        let Some((surface, surface_loc)) = target else {
            return;
        };
        if self.current_focus().as_ref() != Some(surface) {
            return;
        }
        let pos = (self.current_location() - *surface_loc).to_i32_floor();
        with_pointer_constraint(surface, self, |constraint| {
            let Some(constraint) = constraint else {
                return;
            };
            if let Some(region) = constraint.region()
                && !region.contains(pos)
            {
                return;
            }
            constraint.activate();
        })
    }

    fn deactivate_constraint(&self) {
        let Some(surface) = self.current_focus() else {
            return;
        };
        with_pointer_constraint(&surface, self, |constraint| {
            if let Some(constraint) = constraint {
                constraint.deactivate();
            }
        })
    }
}
