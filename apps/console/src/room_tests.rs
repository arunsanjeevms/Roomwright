use rw_proto::{HardwareAddress, MonitorInfo, PowerState};

use super::*;

fn key(id: u8) -> PublicKey {
    PublicKey([id; 32])
}

fn pc(id: u8, name: &str, group: &[&str], place: Option<(f32, f32)>) -> KnownPc {
    KnownPc {
        key: key(id),
        name: name.into(),
        nickname: None,
        address: None,
        cards: vec![HardwareAddress([2, 0, 0, 0, 0, id])],
        group: group.iter().map(|&part| part.into()).collect(),
        place: place.map(|(x, y)| Place { x, y }),
    }
}

/// Nine desks in three rows, named LAB-1 to LAB-9 from the front left.
fn room() -> Room {
    let pcs = (1..=9u8)
        .map(|id| {
            let at = (f32::from((id - 1) % 3), f32::from((id - 1) / 3));
            let group: &[&str] = if id <= 3 { &["Year 8", "Set 1"] } else { &["Year 8", "Set 2"] };
            pc(id, &format!("LAB-{id}"), group, Some(at))
        })
        .collect();
    let mut room = Room::default();
    room.sync(&ConsoleSettings { pcs, ..ConsoleSettings::default() });
    room
}

/// A board of 1000 by 700 with 200-pixel tiles.
fn metrics(grid: bool) -> Metrics {
    Metrics {
        grid,
        columns: 4,
        tile: 200.0,
        step_x: 214.0,
        step_y: 177.75,
        margin: 24.0,
        head: if grid { 0.0 } else { 44.0 },
        width: 1000.0,
        height: 700.0,
        scroll_x: 0.0,
        scroll_y: 0.0,
    }
}

fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

fn link(id: u8, state: LinkState) -> ConsoleEvent {
    ConsoleEvent::Link { pc: key(id), state, connection: 1 }
}

fn go_online(room: &mut Room, id: u8) {
    room.apply(&link(id, LinkState::Online), at("2026-12-27T10:00:00Z"));
}

fn report(room: &mut Room, id: u8, status: StudentStatus) {
    room.apply(&ConsoleEvent::Status { pc: key(id), status }, at("2026-12-27T10:00:00Z"));
}

fn selection(room: &Room) -> SelectionView {
    room.selection(at("2026-12-27T10:00:00Z"))
}

fn views(room: &Room) -> Vec<DeskView> {
    views_at(room, "2026-12-27T10:00:00Z")
}

fn views_at(room: &Room, time: &str) -> Vec<DeskView> {
    room.views(at(time), &TimeZone::UTC, |_| Image::default())
}

fn names(room: &Room) -> Vec<String> {
    views(room).iter().map(|view| view.name.to_string()).collect()
}

#[test]
fn clicking_chooses_one_control_adds_and_shift_covers_an_area() {
    let (mut room, at) = (room(), metrics(false));
    room.press(key(1), false, false, false, &at);
    assert_eq!(room.chosen(), [key(1)]);
    room.press(key(5), true, false, false, &at);
    assert_eq!(room.chosen(), [key(1), key(5)]);
    room.press(key(1), true, false, false, &at);
    assert_eq!(room.chosen(), [key(5)]);

    // From the front left to the middle covers four desks, not a run of five.
    room.press(key(1), false, false, false, &at);
    room.press(key(5), false, true, false, &at);
    assert_eq!(room.chosen(), [key(1), key(2), key(4), key(5)]);
}

#[test]
fn shift_covers_a_run_of_desks_in_the_grid() {
    let (mut room, at) = (room(), metrics(true));
    room.set_grid(true);
    room.press(key(6), false, false, false, &at);
    room.press(key(3), false, true, false, &at);
    assert_eq!(room.chosen(), [key(3), key(4), key(5), key(6)]);
}

#[test]
fn a_menu_keeps_the_choice_it_was_opened_on() {
    let mut room = room();
    room.choose_inside(
        Area { left: 0.0, top: 0.0, right: 440.0, bottom: 200.0 },
        false,
        &metrics(false),
    );
    assert_eq!(room.chosen(), [key(1), key(2)]);
    room.choose_for_menu(key(2));
    assert_eq!(room.chosen(), [key(1), key(2)]);
    room.choose_for_menu(key(9));
    assert_eq!(room.chosen(), [key(9)]);
}

#[test]
fn a_hidden_desk_is_never_left_chosen() {
    let mut room = room();
    room.choose_all();
    assert_eq!(room.chosen().len(), 9);
    room.set_filter(Filter { search: "lab-4".into(), ..Filter::default() });
    assert_eq!(room.chosen(), [key(4)]);
    room.set_filter(Filter::default());
    assert_eq!(room.chosen(), [key(4)]);
}

#[test]
fn filters_combine_and_a_group_includes_the_groups_inside_it() {
    let mut room = room();
    go_online(&mut room, 2);
    go_online(&mut room, 7);
    room.set_filter(Filter { group: Some(vec!["Year 8".into()]), ..Filter::default() });
    assert_eq!(names(&room).len(), 9);
    let set_1 = Some(vec!["Year 8".to_owned(), "Set 1".to_owned()]);
    room.set_filter(Filter { group: set_1.clone(), ..Filter::default() });
    assert_eq!(names(&room), ["LAB-1", "LAB-2", "LAB-3"]);
    room.set_filter(Filter { group: set_1, only_connected: true, ..Filter::default() });
    assert_eq!(names(&room), ["LAB-2"]);

    // Someone who drops out leaves an "only connected" view at once.
    let event = link(2, LinkState::Offline);
    assert!(room.apply(&event, at("2026-12-27T10:05:00Z")));
    assert!(names(&room).is_empty());
}

#[test]
fn search_finds_the_signed_in_user_too() {
    let mut room = room();
    go_online(&mut room, 5);
    report(&mut room, 5, StudentStatus { user: Some("p.nair".into()), ..StudentStatus::default() });
    room.set_filter(Filter { search: "  NAIR ".into(), ..Filter::default() });
    assert_eq!(names(&room), ["LAB-5"]);
}

#[test]
fn numbers_in_names_sort_as_numbers() {
    let mut names = ["LAB-10", "lab-2", "LAB-1", "LAB-02b", "Annex", "LAB-2"];
    names.sort_by(|a, b| natural(a, b));
    assert_eq!(names, ["Annex", "LAB-1", "LAB-2", "lab-2", "LAB-02b", "LAB-10"]);
}

#[test]
fn arrow_keys_follow_the_room() {
    let (mut room, at) = (room(), metrics(false));
    let go = |room: &mut Room, direction| {
        room.step(direction, false, &at);
        room.chosen()
    };
    assert_eq!(go(&mut room, Direction::Down), [key(1)], "the first press lands on the first desk");
    assert_eq!(go(&mut room, Direction::Right), [key(2)]);
    assert_eq!(go(&mut room, Direction::Down), [key(5)]);
    assert_eq!(go(&mut room, Direction::Left), [key(4)]);
    assert_eq!(go(&mut room, Direction::Left), [key(4)], "there is nothing further left");
    assert_eq!(go(&mut room, Direction::Last), [key(9)]);

    let shown = room.step(Direction::Up, false, &at).unwrap();
    assert_eq!(room.current(), Some(key(6)));
    assert_eq!((shown.left, shown.top), (24.0 + 2.0 * 214.0, 68.0 + 177.75));

    room.step(Direction::Up, true, &at);
    assert_eq!(room.chosen(), [key(3), key(6)], "holding shift extends the choice");
}

#[test]
fn arrow_keys_follow_the_grid() {
    let (mut room, at) = (room(), metrics(true));
    room.set_grid(true);
    room.step(Direction::First, false, &at);
    room.step(Direction::Down, false, &at);
    assert_eq!(room.current(), Some(key(5)), "four columns, so one row down is four further");
    room.step(Direction::Down, false, &at);
    assert_eq!(room.current(), Some(key(9)));
    room.step(Direction::Down, false, &at);
    assert_eq!(room.current(), Some(key(9)));
}

#[test]
fn dragging_moves_all_chosen_desks_and_keeps_the_plan_in_the_corner() {
    let (mut room, at) = (room(), metrics(false));
    room.press(key(1), false, false, false, &at);
    room.press(key(2), true, false, false, &at);
    room.press(key(1), false, false, true, &at);
    assert_eq!(room.chosen(), [key(1), key(2)], "pressing a chosen desk to drag it keeps the rest");

    let places: HashMap<_, _> = room.move_chosen(-0.4, 0.1).into_iter().collect();
    // -0.4 snaps to -0.5, then everything shifts right so nothing is cut off.
    assert_eq!(places[&key(1)], Place { x: 0.0, y: 0.0 });
    assert_eq!(places[&key(2)], Place { x: 1.0, y: 0.0 });
    assert_eq!(places[&key(3)], Place { x: 2.5, y: 0.0 });
    assert_eq!(places.len(), 9);
}

#[test]
fn a_new_pc_takes_a_free_place_without_moving_anyone() {
    let pcs = vec![pc(1, "A", &[], Some((0.5, 0.0))), pc(2, "B", &[], None)];
    let settings = ConsoleSettings { pcs, ..ConsoleSettings::default() };
    let mut room = Room::default();
    room.sync(&settings);
    let views = views(&room);
    assert_eq!((views[0].x, views[1].x), (0.5, 2.0), "the desk at 0.5 blocks places 0 and 1");
}

#[test]
fn lining_up_sorts_by_name_and_fills_rows() {
    let mut room = room();
    room.press(key(9), false, false, false, &metrics(false));
    room.move_chosen(4.0, 3.0);
    let places: HashMap<_, _> = room.tidy().into_iter().collect();
    assert_eq!(places[&key(1)], Place { x: 0.0, y: 0.0 });
    assert_eq!(places[&key(6)], Place { x: 5.0, y: 0.0 });
    assert_eq!(places[&key(7)], Place { x: 0.0, y: 1.0 });
    assert_eq!(places[&key(9)], Place { x: 2.0, y: 1.0 });
}

#[test]
fn only_desks_on_screen_are_in_view() {
    let room = room();
    let mut at = metrics(false);
    at.height = 200.0;
    assert_eq!(room.in_view(&at), [key(1), key(2), key(3)]);
    at.scroll_y = 440.0;
    assert_eq!(room.in_view(&at), [key(7), key(8), key(9)]);
}

#[test]
fn fitting_shows_everyone_without_scrolling() {
    for (width, height) in [(1000.0, 700.0), (1600.0, 500.0), (700.0, 900.0)] {
        for grid in [false, true] {
            let mut room = room();
            room.set_grid(grid);
            let mut at = metrics(grid);
            (at.width, at.height) = (width, height);
            at.tile = room.fit(&at);
            assert!((SMALLEST_TILE..=LARGEST_TILE).contains(&at.tile));
            // The same sums the board does in board.slint.
            at.step_x = at.tile + GAP;
            let picture =
                if at.tile < PICTURE_FROM { 36.0 } else { (at.tile - 10.0) * 0.625 + 45.0 };
            at.step_y = picture + GAP;
            at.columns = (((width - 2.0 * at.margin + GAP) / at.step_x).floor() as usize).max(1);
            assert_eq!(room.in_view(&at).len(), 9, "{width}×{height}, grid: {grid}");
            let last = (0..9).map(|index| at.area(index, room.shown().nth(index).unwrap().place));
            assert!(last.into_iter().all(|area| area.right <= width && area.bottom <= height));
        }
    }
}

#[test]
fn every_state_is_told_apart() {
    let mut room = room();
    let state = |room: &Room, id: u8| views(room)[usize::from(id) - 1].state;
    assert_eq!(state(&room, 1), DeskState::Offline);
    go_online(&mut room, 1);
    assert_eq!(state(&room, 1), DeskState::Waiting);
    room.set_has_picture(&key(1), true);
    assert_eq!(state(&room, 1), DeskState::Live);
    for (screen, expected) in [
        (ScreenState::Protected, DeskState::Protected),
        (ScreenState::NoUser, DeskState::Nobody),
        (ScreenState::Unavailable, DeskState::Unavailable),
        (ScreenState::Live, DeskState::Live),
    ] {
        report(&mut room, 1, StudentStatus { screen, ..StudentStatus::default() });
        assert_eq!(state(&room, 1), expected);
    }
    room.set_paused(true);
    assert_eq!(state(&room, 1), DeskState::Paused);
    let now = at("2026-12-27T10:42:00Z");
    room.apply(&link(1, LinkState::Incompatible), now);
    assert_eq!(state(&room, 1), DeskState::Outdated);
}

#[test]
fn notes_say_what_matters_most() {
    let mut room = room();
    go_online(&mut room, 1);
    let using = |idle_seconds| StudentStatus {
        active_app: Some("Writer".into()),
        idle_seconds,
        ..StudentStatus::default()
    };
    report(&mut room, 1, using(299));
    assert_eq!(views(&room)[0].note, "Writer");
    report(&mut room, 1, using(390));
    assert_eq!(views(&room)[0].note, "Idle for 6 minutes");
    let gone = link(1, LinkState::Offline);
    room.apply(&gone, at("2026-12-27T10:42:30Z"));
    assert_eq!(views(&room)[0].note, "Off since 10:42");
    assert_eq!(views(&room)[1].note, "", "a PC that was never here isn't “off since” anything");
}

#[test]
fn needs_list_puts_the_longest_wait_first() {
    let mut room = room();
    for id in 1..=4 {
        go_online(&mut room, id);
    }
    let hand = |pc: u8, raised| ConsoleEvent::Hand { pc: key(pc), raised };
    room.apply(&hand(3, true), at("2026-12-27T10:10:00Z"));
    room.apply(&hand(1, true), at("2026-12-27T10:11:30Z"));
    // Reporting the same hand again must not restart the wait.
    room.apply(&hand(3, true), at("2026-12-27T10:11:50Z"));
    room.apply(&link(2, LinkState::Offline), at("2026-12-27T10:09:00Z"));

    let needs = room.needs(at("2026-12-27T10:12:00Z"), &TimeZone::UTC);
    let lines: Vec<String> = needs.iter().map(|n| format!("{}: {}", n.title, n.note)).collect();
    assert_eq!(
        lines,
        ["LAB-3: Hand up for 2 minutes", "LAB-1: Hand up", "LAB-2: Lost connection at 10:09"]
    );
    room.apply(&hand(3, false), at("2026-12-27T10:13:00Z"));
    assert_eq!(room.needs(at("2026-12-27T10:13:00Z"), &TimeZone::UTC)[0].title, "LAB-1");
}

#[test]
fn details_leave_out_what_is_unknown() {
    let mut room = room();
    room.choose_only(key(4));
    let labels = |room: &Room| {
        use slint::Model;
        selection(room).facts.iter().map(|fact| fact.label.to_string()).collect::<Vec<_>>()
    };
    assert_eq!(labels(&room), ["PC", "Group"]);
    go_online(&mut room, 4);
    let monitor =
        MonitorInfo { name: "1".into(), left: 0, top: 0, width: 1920, height: 1080, primary: true };
    report(&mut room, 4, StudentStatus { monitors: vec![monitor], ..StudentStatus::default() });
    assert_eq!(labels(&room), ["PC", "Signed in", "Screens", "Group"]);
    assert_eq!(selection(&room).subtitle, "Connected");
    room.choose_all();
    assert_eq!(selection(&room).subtitle, "1 of 9 connected");
}

#[test]
fn groups_list_their_parents_once() {
    let groups: Vec<String> = room().groups().iter().map(|group| group.join(" / ")).collect();
    assert_eq!(groups, ["Year 8", "Year 8 / Set 1", "Year 8 / Set 2"]);
    assert_eq!(parse_group(" Year 8 /  / Set 2 "), ["Year 8", "Set 2"]);
    assert!(parse_group("  ").is_empty());
}

#[test]
fn a_countdown_shows_on_the_desk_and_explains_why_it_is_empty() {
    let mut room = room();
    (1..=3).for_each(|id| go_online(&mut room, id));
    let leaving = PowerState::Leaving { action: PowerAction::ShutDown, seconds: 60 };
    let countdown = ConsoleEvent::Power { pc: key(2), state: leaving };
    assert!(!room.is_counting());
    assert!(room.apply(&countdown, at("2026-12-27T10:00:00Z")));
    assert!(room.is_counting());
    let desk = &views_at(&room, "2026-12-27T10:00:15Z")[1];
    assert_eq!((desk.leaving.as_str(), desk.note.as_str()), ("0:45", "Shuts down in 0:45"));
    let leaving = room.leaving(at("2026-12-27T10:00:15Z"));
    assert_eq!(leaving, [(key(2), PowerAction::ShutDown, 45)]);

    // The first drops out by itself, the second as it was told.
    let end = at("2026-12-27T10:01:10Z");
    room.apply(&link(1, LinkState::Offline), end);
    room.apply(&link(2, LinkState::Offline), end);
    let desks = views_at(&room, "2026-12-27T10:02:00Z");
    assert_eq!((desks[1].leaving.as_str(), desks[1].note.as_str()), ("", "Shut down at 10:01"));
    assert_eq!(desks[0].note, "Off since 10:01");
    assert_eq!([desks[0].state, desks[1].state], [DeskState::Offline, DeskState::Off]);
    let needs = room.needs(at("2026-12-27T10:02:00Z"), &TimeZone::UTC);
    let titles: Vec<&str> = needs.iter().map(|need| need.title.as_str()).collect();
    assert_eq!(titles, ["LAB-1"], "nobody has to look after a PC that was switched off");
}

#[test]
fn pcs_that_are_off_can_be_woken() {
    let mut room = room();
    (1..=7).for_each(|id| go_online(&mut room, id));
    // Nobody knows the network card of the ninth yet.
    let mut pcs: Vec<KnownPc> = room.desks.iter().map(|desk| desk.pc.clone()).collect();
    pcs[8].cards.clear();
    room.sync(&ConsoleSettings { pcs, ..ConsoleSettings::default() });
    assert_eq!(room.sleepers(), [key(8)]);
    room.choose_only(key(1));
    assert!(room.sleepers().is_empty());
    assert_eq!(selection(&room).asleep, 0);
    room.choose_all();
    assert_eq!((selection(&room).count, selection(&room).asleep), (9, 1));

    room.woken(&key(8), at("2026-12-27T10:00:00Z"));
    assert_eq!(views(&room)[7].note, "Waking up");
    assert_eq!(views(&room)[7].state, DeskState::Starting);
    room.choose_only(key(8));
    assert_eq!(selection(&room).subtitle, "Starting");
    go_online(&mut room, 8);
    assert_eq!(views(&room)[7].note, "");
    assert!(room.sleepers().is_empty());
}
