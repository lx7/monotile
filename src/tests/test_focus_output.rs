use smithay::{backend::input::ButtonState, utils::Point};
use wayland_protocols::wp::pointer_constraints::zv1::client::zwp_pointer_constraints_v1::Lifetime;

use super::{
    Fixture,
    client::ConstraintEvent,
    test_active_output::active_output,
    test_outputs::two_outputs,
    test_pointer_lock::{client, locked_window, open_window, pointer_location, window_center},
    test_pointer_space::floating_window,
};
use crate::config::{Action, Config, Direction};

fn side_by_side() -> Fixture {
    two_outputs(Config::new())
}

fn stacked() -> Fixture {
    let config = r#"(
        seats: {"seat0": ()},
        outputs: [
            (match: (name: Some("test")), pos: Some((0, 0))),
            (match: (name: Some("second")), pos: Some((0, 800))),
        ],
    )"#;
    two_outputs(Config::parse(config).expect("config"))
}

fn focus_outputs(f: &mut Fixture, steps: &[(Direction, &str)]) {
    for (direction, expected) in steps {
        f.action(Action::FocusOutput(*direction));
        assert_eq!(active_output(f), *expected, "after {direction:?}");
    }
}

#[test]
fn focus_output_goes_to_the_neighbour_and_stops_at_the_last_output() {
    use Direction::*;
    let mut f = side_by_side();
    f.add_output("third", (1920, 1080));

    focus_outputs(
        &mut f,
        &[
            (Right, "second"),
            (Right, "third"),
            (Right, "third"),
            (Up, "third"),
            (Down, "third"),
            (Left, "second"),
            (Left, "test"),
            (Left, "test"),
        ],
    );
}

#[test]
fn focus_output_follows_the_direction_of_stacked_outputs() {
    use Direction::*;
    let mut f = stacked();

    focus_outputs(
        &mut f,
        &[
            (Down, "second"),
            (Down, "second"),
            (Right, "second"),
            (Up, "test"),
            (Up, "test"),
        ],
    );
}

#[test]
fn focus_output_goes_to_the_output_beside_and_not_to_a_diagonal_one() {
    let config = r#"(
        seats: {"seat0": ()},
        outputs: [
            (match: (name: Some("test")), pos: Some((0, 1080))),
            (match: (name: Some("second")), pos: Some((1000, 1480))),
            (match: (name: Some("third")), pos: Some((500, 0))),
        ],
    )"#;
    let mut f = two_outputs(Config::parse(config).expect("config"));
    f.add_output("third", (1920, 1080));

    // "third" ends where "test" begins and shares no row with it
    focus_outputs(&mut f, &[(Direction::Right, "second")]);
}

#[test]
fn focus_output_goes_to_the_adjacent_output_and_not_to_a_smaller_one_further_away() {
    let config = r#"(
        seats: {"seat0": ()},
        outputs: [
            (match: (name: Some("test")), pos: Some((3000, 0))),
            (match: (name: Some("second")), pos: Some((1080, -500))),
            (match: (name: Some("third")), pos: Some((1500, 600))),
        ],
    )"#;
    let mut f = two_outputs(Config::parse(config).expect("config"));
    f.add_output("third", (500, 200));

    focus_outputs(&mut f, &[(Direction::Left, "second")]);
}

#[test]
fn focus_output_does_not_reach_an_output_that_is_only_diagonal() {
    let config = r#"(
        seats: {"seat0": ()},
        outputs: [
            (match: (name: Some("test")), pos: Some((0, 0))),
            (match: (name: Some("second")), pos: Some((1000, 800))),
        ],
    )"#;
    let mut f = two_outputs(Config::parse(config).expect("config"));

    focus_outputs(
        &mut f,
        &[(Direction::Right, "test"), (Direction::Down, "test")],
    );
}

#[test]
fn focus_output_moves_the_keyboard_to_the_focused_window_and_the_pointer_to_the_output() {
    let mut f = side_by_side();
    let c = client(&mut f);
    f.client_mut(c).bind_keyboard();
    f.roundtrip(c);
    let first = open_window(&mut f, c);
    let on_first = window_center(&f, c, first);
    f.absolute_motion((1500.0, 100.0).into());
    let second = open_window(&mut f, c);
    f.absolute_motion(on_first);
    f.roundtrip(c);
    assert_eq!(active_output(&f), "test");

    f.action(Action::FocusOutput(Direction::Right));
    f.roundtrip(c);

    assert_eq!(active_output(&f), "second");
    assert_eq!(
        f.client(c).keyboard_focus(),
        Some(&f.client(c).window(second).surface),
    );
    assert_eq!(pointer_location(&f), Point::new(1000.0 + 960.0, 540.0));
}

#[test]
fn focus_output_moves_the_pointer_to_the_centre_of_an_empty_output() {
    let mut f = side_by_side();

    f.action(Action::FocusOutput(Direction::Right));

    assert_eq!(pointer_location(&f), Point::new(1000.0 + 960.0, 540.0));
}

#[test]
fn focus_output_with_a_single_output_does_nothing() {
    let mut f = Fixture::new();
    f.absolute_motion((100.0, 50.0).into());

    f.action(Action::FocusOutput(Direction::Right));

    assert_eq!(active_output(&f), "test");
    assert_eq!(pointer_location(&f), Point::new(100.0, 50.0));
}

#[test]
fn focus_output_ends_a_pointer_lock() {
    let mut f = side_by_side();
    let c = client(&mut f);
    locked_window(&mut f, c, Lifetime::Persistent);

    f.action(Action::FocusOutput(Direction::Right));
    f.roundtrip(c);

    assert_eq!(
        f.client_mut(c).take_constraint_events(),
        vec![ConstraintEvent::Unlocked],
    );
}

#[test]
fn focus_output_is_ignored_while_a_window_is_dragged() {
    let config = r#"(seats: {"seat0": ()}, binds: [([], Mouse(Left), Move)])"#;
    let mut f = two_outputs(Config::parse(config).expect("config"));
    let c = client(&mut f);
    let (w, id) = floating_window(&mut f, c);
    let before = f.mt.state.windows[id].float_geo;
    f.absolute_motion(window_center(&f, c, w));
    f.left_button(ButtonState::Pressed);

    f.action(Action::FocusOutput(Direction::Right));

    assert_eq!(active_output(&f), "test");
    assert_eq!(f.mt.state.windows[id].float_geo, before);
}
