use smithay::backend::input::ButtonState;
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;

use super::{
    Fixture,
    test_outputs::{two_outputs, windows_open_on_second},
    test_pointer_lock::{client, open_window, window_center},
};
use crate::{config::Config, shell::SeatExt};

fn keyboard_client(f: &mut Fixture) -> usize {
    let c = client(f);
    f.client_mut(c).bind_keyboard();
    f.roundtrip(c);
    c
}

fn click_to_focus() -> Config {
    Config::parse(r#"(seats: {"seat0": (focus_follows_cursor: false)})"#).expect("config")
}

fn pointer_to_the_second_output(f: &mut Fixture) {
    f.absolute_motion((1500.0, 100.0).into());
}

pub(super) fn active_output(f: &Fixture) -> String {
    f.mt.state.seat.active_output().name()
}

#[test]
fn pointer_on_an_empty_output_takes_the_keyboard_from_the_window() {
    let mut f = two_outputs(Config::new());
    let c = keyboard_client(&mut f);
    let w = open_window(&mut f, c);
    f.absolute_motion(window_center(&f, c, w));

    pointer_to_the_second_output(&mut f);
    f.roundtrip(c);

    assert_eq!(active_output(&f), "second");
    assert_eq!(f.client(c).keyboard_focus(), None);
}

#[test]
fn pointer_on_no_window_gives_the_keyboard_to_the_last_window_of_that_output() {
    let mut f = two_outputs(Config::new());
    let c = keyboard_client(&mut f);
    let first = open_window(&mut f, c);
    let on_first = window_center(&f, c, first);
    pointer_to_the_second_output(&mut f);
    let second = open_window(&mut f, c);
    f.absolute_motion(on_first);
    f.roundtrip(c);
    assert_eq!(
        f.client(c).keyboard_focus(),
        Some(&f.client(c).window(first).surface),
    );

    // the gap between the edge of the second output and its window
    f.absolute_motion((1000.5, 0.5).into());
    f.roundtrip(c);

    assert_eq!(active_output(&f), "second");
    assert_eq!(
        f.client(c).keyboard_focus(),
        Some(&f.client(c).window(second).surface),
    );
}

#[test]
fn click_to_focus_needs_a_press_to_change_the_output() {
    let mut f = two_outputs(click_to_focus());
    let c = keyboard_client(&mut f);
    let w = open_window(&mut f, c);

    pointer_to_the_second_output(&mut f);
    f.roundtrip(c);
    assert_eq!(active_output(&f), "test");
    assert_eq!(
        f.client(c).keyboard_focus(),
        Some(&f.client(c).window(w).surface),
    );

    f.left_button(ButtonState::Pressed);
    f.left_button(ButtonState::Released);
    f.roundtrip(c);
    assert_eq!(active_output(&f), "second");
    assert_eq!(f.client(c).keyboard_focus(), None);
}

#[test]
fn new_window_opens_on_the_output_of_the_pointer_and_gets_the_keyboard() {
    let mut f = two_outputs(Config::new());
    let c = keyboard_client(&mut f);
    let first = open_window(&mut f, c);
    pointer_to_the_second_output(&mut f);

    let second = open_window(&mut f, c);
    f.roundtrip(c);

    let first = &f.client(c).window(first).surface;
    let second = &f.client(c).window(second).surface;
    assert_eq!(f.client(c).entered_outputs(first), ["test"]);
    assert_eq!(f.client(c).entered_outputs(second), ["second"]);
    assert_eq!(f.client(c).keyboard_focus(), Some(second));
}

#[test]
fn window_placed_by_a_rule_on_another_output_does_not_get_the_keyboard() {
    let mut f = two_outputs(windows_open_on_second());
    let c = keyboard_client(&mut f);

    let w = open_window(&mut f, c);
    f.roundtrip(c);

    let surface = &f.client(c).window(w).surface;
    assert_eq!(f.client(c).entered_outputs(surface), ["second"]);
    assert_eq!(active_output(&f), "test");
    assert_eq!(f.client(c).keyboard_focus(), None);
}

#[test]
fn layer_surface_without_an_output_opens_on_the_output_of_the_pointer() {
    let mut f = two_outputs(Config::new());
    let c = client(&mut f);
    pointer_to_the_second_output(&mut f);

    let ls = f
        .client_mut(c)
        .create_layer_surface_on_output(Layer::Top, None);
    f.client_mut(c).layer_commit(ls);
    f.roundtrip(c);
    f.client(c).layer_ack_and_commit_sized(ls, 1920, 30);
    f.roundtrip(c);

    let surface = &f.client(c).layer(ls).surface;
    assert_eq!(f.client(c).entered_outputs(surface), ["second"]);
}

#[test]
fn exclusive_layer_surface_gets_the_keyboard_on_any_output() {
    let mut f = two_outputs(Config::new());
    let c = keyboard_client(&mut f);
    let w = open_window(&mut f, c);
    assert_eq!(
        f.client(c).keyboard_focus(),
        Some(&f.client(c).window(w).surface),
    );

    let ls = f
        .client_mut(c)
        .create_layer_surface_on_output(Layer::Top, Some(1));
    f.client_mut(c).layer_exclusive_keyboard(ls);
    f.client_mut(c).layer_commit(ls);
    f.client_mut(c).layer_attach_and_commit(ls);
    f.dispatch();
    f.roundtrip(c);

    assert_eq!(active_output(&f), "test");
    assert_eq!(
        f.client(c).keyboard_focus(),
        Some(&f.client(c).layer(ls).surface),
    );
}
