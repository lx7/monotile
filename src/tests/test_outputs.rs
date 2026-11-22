use smithay::{
    desktop::layer_map_for_output,
    output::{Output, Scale},
    utils::{Rectangle, Transform},
};
use wayland_protocols::xdg::shell::client::xdg_positioner::Gravity;
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;

use super::{
    Fixture,
    client::{Configure, CursorSessionEvent, OutputState},
    test_pointer_lock::{client, open_window, window_rect},
};
use crate::{
    config::{Action, Config, WindowInit, WindowRule},
    shell::SeatExt,
};

fn summary(outputs: &[OutputState]) -> Vec<(&str, (i32, i32))> {
    outputs.iter().map(|o| (o.name.as_str(), o.mode)).collect()
}

pub(super) fn set_output_state(f: &mut Fixture, transform: Transform, scale: f64) -> Output {
    let output = f.mt.state.seat.active_output();
    output.change_current_state(None, Some(transform), Some(Scale::Fractional(scale)), None);
    f.mt.state.monitors.arrange_outputs();
    layer_map_for_output(&output).arrange();
    f.mt.recompute_layout(&output);
    output
}

fn fullscreen_size(f: &mut Fixture) -> (i32, i32) {
    let c = f.add_client();
    let w = f.client_mut(c).create_window();
    f.client_mut(c).commit(w);
    f.roundtrip(c);
    f.client_mut(c).ack_and_commit_sized(w);
    f.roundtrip(c);
    f.mt.advance_view_queues();

    f.action(Action::ToggleFullscreen);
    f.roundtrip(c);
    let configures = f.client_mut(c).take_configures(w);
    let Configure { width, height, .. } = configures.last().expect("fullscreen configure");
    (*width, *height)
}

#[test]
fn fullscreen_window_fills_a_rotated_output() {
    let mut f = Fixture::new();
    set_output_state(&mut f, Transform::_90, 1.0);
    assert_eq!(fullscreen_size(&mut f), (800, 1000));
}

#[test]
fn fullscreen_window_fills_a_scaled_output() {
    let mut f = Fixture::new();
    set_output_state(&mut f, Transform::Normal, 2.0);
    assert_eq!(fullscreen_size(&mut f), (500, 400));
}

#[test]
fn pointer_is_clamped_to_a_rotated_output() {
    let mut f = Fixture::new();
    set_output_state(&mut f, Transform::_90, 1.0);
    let pointer = f.mt.state.seat.get_pointer().unwrap();

    f.relative_motion((5000.0, 5000.0).into());

    let location = pointer.current_location();
    assert!((799.0..800.0).contains(&location.x), "x is {}", location.x);
    assert!((999.0..1000.0).contains(&location.y), "y is {}", location.y);
}

pub(super) fn cursor_capture_client(f: &mut Fixture) -> (usize, impl Sized + use<>) {
    let c = f.add_client();
    f.roundtrip(c);
    let source = f.client(c).create_output_capture_source().expect("source");
    let cursor_session = f
        .client(c)
        .create_cursor_session(&source)
        .expect("cursor session");
    let capture_session = f
        .client(c)
        .cursor_session_get_capture_session(&cursor_session);
    f.roundtrip(c);
    (c, (cursor_session, capture_session))
}

#[test]
fn cursor_capture_position_on_a_rotated_output() {
    let mut f = Fixture::new();
    set_output_state(&mut f, Transform::_90, 1.0);
    let (c, _sessions) = cursor_capture_client(&mut f);

    f.absolute_motion((100.0, 50.0).into());
    f.mt.state.flush_clients();
    f.roundtrip(c);

    // the 800x1000 logical area maps to the 1000x800 buffer: (x, y) -> (1000 - y, x)
    let events = f.client_mut(c).take_cursor_session_events();
    assert!(
        events.contains(&CursorSessionEvent::Position { x: 950, y: 100 }),
        "got {events:?}"
    );
}

#[test]
fn client_sees_each_output_once() {
    let mut f = Fixture::new();
    f.add_output("second", (1920, 1080));
    let c = f.add_client();
    f.roundtrip(c);

    assert_eq!(
        summary(f.client(c).outputs()),
        [("test", (1000, 800)), ("second", (1920, 1080))]
    );
}

#[test]
fn output_added_later_is_announced_once() {
    let mut f = Fixture::new();
    let c = f.add_client();
    f.roundtrip(c);
    assert_eq!(summary(f.client(c).outputs()), [("test", (1000, 800))]);

    f.add_output("second", (1920, 1080));
    f.roundtrip(c);
    f.roundtrip(c);

    assert_eq!(
        summary(f.client(c).outputs()),
        [("test", (1000, 800)), ("second", (1920, 1080))]
    );
}

pub(super) fn two_outputs(config: Config) -> Fixture {
    let mut f = Fixture::with_config(config);
    f.add_output("second", (1920, 1080));
    f
}

pub(super) fn windows_open_on_second() -> Config {
    let mut config = Config::new();
    config.windows.push(WindowRule {
        init: Some(WindowInit {
            output: Some("second".into()),
            ..Default::default()
        }),
        ..Default::default()
    });
    config
}

#[test]
fn window_enters_the_output_it_is_mapped_on() {
    let mut f = two_outputs(Config::new());
    let c = client(&mut f);
    let w = open_window(&mut f, c);

    let surface = &f.client(c).window(w).surface;
    assert_eq!(f.client(c).entered_outputs(surface), ["test"]);
}

#[test]
fn window_placed_by_a_rule_enters_that_output() {
    let mut f = two_outputs(windows_open_on_second());
    let c = client(&mut f);
    let w = open_window(&mut f, c);

    let surface = &f.client(c).window(w).surface;
    assert_eq!(f.client(c).entered_outputs(surface), ["second"]);
}

#[test]
fn popup_enters_the_output_of_its_window() {
    let mut f = two_outputs(windows_open_on_second());
    let c = client(&mut f);
    let w = open_window(&mut f, c);
    let p = f.client_mut(c).create_popup(w);
    f.client(c).popup_commit(p);
    f.roundtrip(c);
    f.client(c).popup_ack_and_commit(p);
    f.roundtrip(c);

    let surface = &f.client(c).popup(p).surface;
    assert_eq!(f.client(c).entered_outputs(surface), ["second"]);
}

#[test]
fn layer_surface_enters_its_output() {
    let mut f = two_outputs(Config::new());
    let c = client(&mut f);
    let ls = f
        .client_mut(c)
        .create_layer_surface_on_output(Layer::Top, Some(1));
    f.client_mut(c).layer_commit(ls);
    f.roundtrip(c);
    f.client(c).layer_ack_and_commit_sized(ls, 1920, 30);
    f.roundtrip(c);

    let surface = &f.client(c).layer(ls).surface;
    assert_eq!(f.client(c).entered_outputs(surface), ["second"]);
}

#[test]
fn layer_popup_is_constrained_to_the_output_of_its_layer_surface() {
    let mut f = two_outputs(Config::new());
    let c = client(&mut f);
    let ls = f
        .client_mut(c)
        .create_layer_surface_on_output(Layer::Top, Some(1));
    f.client_mut(c).layer_commit(ls);
    f.roundtrip(c);
    let output_width = 1920;
    f.client(c).layer_ack_and_commit_sized(ls, output_width, 30);
    f.roundtrip(c);

    let popup_width = 100;
    let half_over_the_right_edge = output_width - popup_width / 2;
    let anchor = Rectangle::new((half_over_the_right_edge, 29).into(), (1, 1).into());
    let p = f
        .client_mut(c)
        .create_layer_popup_at(ls, anchor, Gravity::BottomRight);
    f.client(c).popup_commit(p);
    f.roundtrip(c);

    let popup_x = f.client(c).popup(p).position.0;
    assert_eq!(popup_x + popup_width, output_width);
}

#[test]
fn window_popup_is_constrained_to_a_rotated_output() {
    let mut f = Fixture::new();
    set_output_state(&mut f, Transform::_90, 1.0);
    let c = client(&mut f);
    let w = open_window(&mut f, c);
    let window = window_rect(&f, c, w);

    let rotated_output_height = 1000;
    let popup_height = 100;
    let half_below_the_window = window.size.h - popup_height / 2;
    let anchor = Rectangle::new((10, half_below_the_window).into(), (1, 1).into());
    let p = f
        .client_mut(c)
        .create_popup_at(w, anchor, Gravity::BottomRight);
    f.client(c).popup_commit(p);
    f.roundtrip(c);

    let popup_y = window.loc.y + f.client(c).popup(p).position.1;
    assert_eq!(popup_y + popup_height, rotated_output_height);
}

fn positions(outputs: &[OutputState]) -> Vec<(&str, (i32, i32))> {
    let positions = outputs.iter().map(|o| (o.name.as_str(), o.position));
    positions.collect()
}

#[test]
fn outputs_without_a_position_are_placed_side_by_side() {
    let mut f = two_outputs(Config::new());
    let c = f.add_client();
    f.roundtrip(c);

    assert_eq!(
        positions(f.client(c).outputs()),
        [("test", (0, 0)), ("second", (1000, 0))]
    );
}

#[test]
fn configured_position_is_used_and_the_others_go_to_its_right() {
    let config = r#"(
        seats: {"seat0": ()},
        outputs: [(match: (name: Some("test")), pos: Some((100, 50)))],
    )"#;
    let mut f = two_outputs(Config::parse(config).expect("config"));
    let c = f.add_client();
    f.roundtrip(c);

    assert_eq!(
        positions(f.client(c).outputs()),
        [("test", (100, 50)), ("second", (1100, 0))]
    );
}

#[test]
fn removing_an_output_closes_the_gap() {
    let mut f = two_outputs(Config::new());
    let c = f.add_client();
    f.roundtrip(c);
    let first = f.mt.state.monitors[0].output.clone();

    f.mt.state.remove_monitor(&first);
    f.roundtrip(c);

    let second = &f.client(c).outputs()[1];
    assert_eq!((second.name.as_str(), second.position), ("second", (0, 0)));
}
