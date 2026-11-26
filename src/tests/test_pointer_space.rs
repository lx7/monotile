use smithay::{
    backend::input::ButtonState,
    utils::{Logical, Point, Rectangle},
};
use wayland_protocols::wp::pointer_constraints::zv1::client::zwp_pointer_constraints_v1::Lifetime;

use super::{
    Fixture,
    client::{ConstraintEvent, CursorSessionEvent},
    test_outputs::{cursor_capture_client, two_outputs, windows_open_on_second},
    test_pointer_lock::{
        client, open_two_windows, open_window, pointer_location, window_center, window_rect,
    },
};
use crate::{
    config::{Action, Config, Rel},
    shell::{SeatExt, WindowId},
};

fn output_origin() -> Point<f64, Logical> {
    Point::new(500.0, 300.0)
}

fn fixture(seat: &str, binds: &str) -> Fixture {
    let config = format!(
        r#"(
            seats: {{"seat0": ({seat})}},
            binds: [{binds}],
            outputs: [(match: (name: Some("test")), pos: Some((500, 300)))],
        )"#
    );
    Fixture::with_config(Config::parse(&config).expect("config"))
}

fn focused(f: &Fixture) -> WindowId {
    f.mt.state.seat_mon().tag().focused_id().expect("focus")
}

fn click(f: &mut Fixture) {
    f.left_button(ButtonState::Pressed);
    f.left_button(ButtonState::Released);
}

pub(super) fn floating_window(f: &mut Fixture, c: usize) -> (usize, WindowId) {
    let w = open_window(f, c);
    f.action(Action::ToggleFloat);
    f.roundtrip(c);
    f.client_mut(c).ack_and_commit_sized(w);
    f.roundtrip(c);
    f.client(c).commit_buffer(w, 200, 150);
    f.roundtrip(c);
    f.mt.advance_view_queues();
    (w, focused(f))
}

fn hover(f: &mut Fixture) -> Option<(f64, f64)> {
    let c = client(f);
    let w = open_window(f, c);
    let on_window = window_rect(f, c, w).loc.to_f64() + Point::new(10.0, 20.0);
    f.absolute_motion(on_window);
    f.roundtrip(c);
    assert_eq!(
        f.client(c).pointer_focus(),
        Some(&f.client(c).window(w).surface),
    );
    f.client(c).pointer_position()
}

#[test]
fn absolute_motion_is_relative_to_the_output() {
    let mut f = fixture("", "");

    f.absolute_motion((100.0, 50.0).into());

    assert_eq!(
        pointer_location(&f),
        output_origin() + Point::new(100.0, 50.0)
    );
}

#[test]
fn hover_sends_the_same_surface_coordinates_as_at_the_origin() {
    let at_origin = hover(&mut Fixture::new());
    let at_position = hover(&mut fixture("", ""));

    assert!(at_origin.is_some());
    assert_eq!(at_position, at_origin);
}

#[test]
fn relative_motion_is_clamped_to_the_output() {
    let mut f = fixture("", "");

    f.relative_motion((-5000.0, -5000.0).into());
    assert_eq!(pointer_location(&f), output_origin());

    f.relative_motion((5000.0, 5000.0).into());
    let location = pointer_location(&f);
    assert!(
        (1499.0..1500.0).contains(&location.x),
        "x is {}",
        location.x
    );
    assert!(
        (1099.0..1100.0).contains(&location.y),
        "y is {}",
        location.y
    );
}

#[test]
fn click_focuses_the_window_under_the_pointer() {
    let mut f = fixture("", "");
    let c = client(&mut f);
    let (a, b) = open_two_windows(&mut f, c);

    for w in [a, b] {
        f.absolute_motion(window_center(&f, c, w));
        click(&mut f);

        let windows = &f.mt.state.windows;
        assert_eq!(
            f.mt.state.monitors.window_rect(windows, focused(&f)),
            Some(window_rect(&f, c, w)),
        );
    }
}

#[test]
fn cursor_warp_lands_on_the_focused_window() {
    let mut f = fixture("cursor_warp: true", "");
    let c = client(&mut f);
    let (a, b) = open_two_windows(&mut f, c);
    f.absolute_motion(window_center(&f, c, a));
    click(&mut f);

    f.action(Action::Focus(Rel::Next));

    assert_eq!(
        pointer_location(&f),
        output_origin() + window_center(&f, c, b)
    );
}

#[test]
fn lock_activates_only_inside_its_region() {
    let mut f = fixture("", "");
    let c = client(&mut f);
    let w = open_window(&mut f, c);
    f.absolute_motion(window_center(&f, c, w));

    let region = Rectangle::new((0, 0).into(), (10, 10).into());
    f.client_mut(c)
        .lock_pointer(w, Some(region), Lifetime::Persistent);
    f.roundtrip(c);
    assert_eq!(f.client_mut(c).take_constraint_events(), vec![]);

    let in_region = output_origin() + window_rect(&f, c, w).loc.to_f64() + Point::new(5.0, 5.0);
    f.relative_motion(in_region - pointer_location(&f));
    f.roundtrip(c);
    assert_eq!(
        f.client_mut(c).take_constraint_events(),
        vec![ConstraintEvent::Locked],
    );
}

#[test]
fn confined_pointer_stays_on_the_surface() {
    let mut f = fixture("", "");
    let c = client(&mut f);
    let (a, _) = open_two_windows(&mut f, c);
    f.absolute_motion(window_center(&f, c, a));
    f.client_mut(c).confine_pointer(a, Lifetime::Persistent);
    f.roundtrip(c);
    let mut rect = window_rect(&f, c, a).to_f64();
    rect.loc += output_origin();

    for delta in [(5000.0, 5000.0), (-5000.0, -5000.0)] {
        f.relative_motion(delta.into());
        f.roundtrip(c);

        assert!(rect.contains(pointer_location(&f)));
        assert_eq!(
            f.client(c).pointer_focus(),
            Some(&f.client(c).window(a).surface),
        );
    }
}

#[test]
fn move_grab_drags_the_window_with_the_pointer() {
    let mut f = fixture("", "([], Mouse(Left), Move)");
    let c = client(&mut f);
    let (w, id) = floating_window(&mut f, c);
    let before = f.mt.state.windows[id].float_geo;

    f.absolute_motion(window_center(&f, c, w));
    f.left_button(ButtonState::Pressed);
    f.relative_motion((40.0, 30.0).into());
    f.left_button(ButtonState::Released);

    assert_eq!(
        f.mt.state.windows[id].float_geo.loc,
        before.loc + Point::new(40, 30),
    );
    assert_eq!(
        f.mt.state.surface_under(pointer_location(&f)).window,
        Some(id),
        "the window is hit where the drag put it",
    );
}

#[test]
fn resize_grab_starts_at_the_corner_of_the_window() {
    let mut f = fixture("", "([], Mouse(Left), Resize)");
    let c = client(&mut f);
    let (w, id) = floating_window(&mut f, c);
    let before = f.mt.state.windows[id].float_geo;

    f.absolute_motion(window_center(&f, c, w));
    f.left_button(ButtonState::Pressed);
    let corner = (before.loc + before.size - Point::new(2, 2)).to_f64();
    assert_eq!(pointer_location(&f), output_origin() + corner);

    f.relative_motion((40.0, 30.0).into());
    f.left_button(ButtonState::Released);
    assert_eq!(
        f.mt.state.windows[id].float_geo.size,
        before.size + (40, 30).into(),
    );
}

#[test]
fn cursor_capture_position_is_relative_to_the_output() {
    let mut f = fixture("", "");
    let (c, _sessions) = cursor_capture_client(&mut f);

    f.absolute_motion((100.0, 50.0).into());
    f.mt.state.flush_clients();
    f.roundtrip(c);

    let events = f.client_mut(c).take_cursor_session_events();
    assert!(
        events.contains(&CursorSessionEvent::Position { x: 100, y: 50 }),
        "got {events:?}"
    );
}

fn side_by_side() -> Fixture {
    two_outputs(Config::new())
}

fn with_a_gap() -> Fixture {
    let config = r#"(
        seats: {"seat0": ()},
        outputs: [
            (match: (name: Some("test")), pos: Some((0, 0))),
            (match: (name: Some("second")), pos: Some((1500, 0))),
        ],
    )"#;
    two_outputs(Config::parse(config).expect("config"))
}

#[test]
fn relative_motion_crosses_to_the_adjacent_output() {
    let mut f = side_by_side();
    f.absolute_motion((990.0, 100.0).into());

    f.relative_motion((20.0, 0.0).into());

    assert_eq!(pointer_location(&f), Point::new(1010.0, 100.0));
}

#[test]
fn absolute_device_covers_the_bounding_box_of_all_outputs() {
    let config = r#"(
        seats: {"seat0": ()},
        outputs: [
            (match: (name: Some("test")), pos: Some((1920, 280))),
            (match: (name: Some("second")), pos: Some((0, 0))),
        ],
    )"#;
    let mut f = two_outputs(Config::parse(config).expect("config"));
    assert_eq!(
        f.mt.state.monitors.bounds(),
        Rectangle::new((0, 0).into(), (2920, 1080).into()),
    );

    f.absolute_motion((100.0, 50.0).into());

    assert_eq!(pointer_location(&f), Point::new(100.0, 50.0));
}

#[test]
fn pointer_on_no_output_moves_onto_the_first_output() {
    let mut f = fixture("", "");
    assert_eq!(pointer_location(&f), Point::new(0.0, 0.0));

    f.relative_motion((1.0, 1.0).into());

    assert_eq!(pointer_location(&f), output_origin());
}

#[test]
fn cursor_capture_gets_leave_when_the_pointer_changes_output() {
    let mut f = side_by_side();
    let (c, _sessions) = cursor_capture_client(&mut f);
    f.absolute_motion((990.0, 100.0).into());
    f.mt.state.flush_clients();
    f.roundtrip(c);
    f.client_mut(c).take_cursor_session_events();

    f.relative_motion((20.0, 0.0).into());
    f.mt.state.flush_clients();
    f.roundtrip(c);

    assert_eq!(
        f.client_mut(c).take_cursor_session_events(),
        vec![CursorSessionEvent::Leave],
    );
}

fn open_window_on_second(f: &mut Fixture, c: usize) -> usize {
    let w = open_window(f, c);
    // the window was first configured for the active output, then for the second
    f.client_mut(c).ack_and_commit_sized(w);
    f.roundtrip(c);
    f.mt.advance_view_queues();
    w
}

#[test]
fn focusing_a_window_on_the_second_output_makes_that_output_active() {
    let mut f = two_outputs(windows_open_on_second());
    let c = client(&mut f);
    open_window_on_second(&mut f, c);

    f.absolute_motion((1300.0, 200.0).into());
    click(&mut f);

    assert_eq!(f.mt.state.seat.active_output().name(), "second");
    let first = f.mt.state.monitors.values().next().expect("monitor");
    assert_eq!(
        first.tag().focused_id(),
        None,
        "the window is not added to the first output",
    );
}

#[test]
fn window_on_the_second_output_gets_surface_coordinates() {
    let mut f = two_outputs(windows_open_on_second());
    let c = client(&mut f);
    let w = open_window_on_second(&mut f, c);
    let on_second = Point::new(1000.0 + 300.0, 200.0);

    f.absolute_motion((990.0, 200.0).into());
    f.relative_motion(on_second - pointer_location(&f));
    f.roundtrip(c);

    assert_eq!(
        f.client(c).pointer_focus(),
        Some(&f.client(c).window(w).surface),
    );
    let id = f.mt.state.surface_under(on_second).window.expect("window");
    let windows = &f.mt.state.windows;
    let rect = f.mt.state.monitors.window_rect(windows, id).expect("rect");
    let on_window = Point::new(300.0, 200.0) - rect.loc.to_f64();
    assert_eq!(
        f.client(c).pointer_position(),
        Some((on_window.x, on_window.y))
    );
}

#[test]
fn motion_over_an_outer_edge_is_clamped() {
    let mut f = side_by_side();
    f.absolute_motion((1500.0, 100.0).into());

    f.relative_motion((5000.0, 5000.0).into());

    let location = pointer_location(&f);
    assert!(
        (2919.0..2920.0).contains(&location.x),
        "x is {}",
        location.x
    );
    assert!(
        (1079.0..1080.0).contains(&location.y),
        "y is {}",
        location.y
    );
}

#[test]
fn motion_to_where_no_output_is_stays_on_the_output() {
    let mut f = side_by_side();
    // below the first output, left of the second
    f.absolute_motion((1010.0, 900.0).into());

    f.relative_motion((-20.0, 0.0).into());

    assert_eq!(pointer_location(&f), Point::new(1000.0, 900.0));
}

#[test]
fn outputs_with_a_gap_do_not_connect() {
    let mut f = with_a_gap();
    f.absolute_motion((990.0, 100.0).into());

    f.relative_motion((100.0, 0.0).into());

    let location = pointer_location(&f);
    assert!((999.0..1000.0).contains(&location.x), "x is {}", location.x);
}

#[test]
fn confined_pointer_does_not_cross_to_the_adjacent_output() {
    let mut f = side_by_side();
    let c = client(&mut f);
    let w = open_window(&mut f, c);
    f.absolute_motion(window_center(&f, c, w));
    f.client_mut(c).confine_pointer(w, Lifetime::Persistent);
    f.roundtrip(c);

    f.relative_motion((5000.0, 0.0).into());
    f.roundtrip(c);

    let rect = window_rect(&f, c, w).to_f64();
    assert!(rect.contains(pointer_location(&f)));
    assert_eq!(
        f.client(c).pointer_focus(),
        Some(&f.client(c).window(w).surface),
    );
}
