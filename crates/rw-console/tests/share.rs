//! Showing one screen to many students, between real consoles and real student PCs
//! on this computer. The screens are made up.

mod common;

use std::{
    f32::consts::TAU,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use common::{Student, Teacher, eventually};
use rw_console::{ConsoleEvent, LinkState, OpenScreen, Seat, ShareLook, ShareSource};
use rw_media::{
    CaptureError, Frame, Grab, H264Support, ScreenSource, TestPattern, compare::difference, h264,
};
use rw_proto::{Capabilities, InputEvent, MonitorChoice, MonitorInfo, PublicKey, Role};
use rw_student::{SimulatedPc, StudentAction};

const TEACHERS: u32 = 77;
const SIZE: (u32, u32) = (1280, 720);

/// The teacher's screen, on which nothing moves.
fn still() -> OpenScreen {
    Arc::new(|| Ok(Box::new(TestPattern::new(TEACHERS, SIZE.0, SIZE.1).paused())))
}

fn own(open: OpenScreen) -> ShareSource {
    ShareSource::Own { open, monitor: MonitorChoice::Primary }
}

fn screen_of(pc: PublicKey) -> ShareSource {
    ShareSource::Student { pc, monitor: MonitorChoice::Primary, name: "Amira".into() }
}

fn window() -> ShareLook {
    ShareLook { full_screen: false, can_close: true, can_save: true, lock_input: false }
}

/// Whether a student sees the screen of the PC with this seed. Nothing moves on any
/// of them, so a complete picture has to come even though nothing changes.
fn sees(student: &Student, seed: u32) -> bool {
    let there = TestPattern::new(seed, SIZE.0, SIZE.1).frame_at(0);
    let is_it = |picture: Frame| difference(&picture, &there).unwrap().worst_block < 25.0;
    student.pc.shared_picture().is_some_and(is_it)
}

async fn class(count: u32) -> (Teacher, Vec<Student>, Vec<PublicKey>) {
    class_with(count, Capabilities::default()).await
}

async fn class_with(count: u32, can: Capabilities) -> (Teacher, Vec<Student>, Vec<PublicKey>) {
    let mut teacher = Teacher::start(None).await;
    let file = teacher.enrolment(Role::Teacher);
    let (mut students, mut keys) = (Vec::new(), Vec::new());
    for seed in 1..=count {
        let consoles = vec![file.clone().into()];
        let student = Student::start_as(SimulatedPc::still(seed), seed, consoles, can).await;
        teacher.handle.add_by_address(student.address()).await.unwrap();
        let key = student.node.public_key();
        teacher.wait_for_link(key, LinkState::Online).await;
        students.push(student);
        keys.push(key);
    }
    (teacher, students, keys)
}

async fn has_seat(teacher: &Teacher, pc: PublicKey, wanted: Seat) {
    let seat = || teacher.handle.sharing().and_then(|sharing| sharing.seats.get(&pc).copied());
    eventually(&format!("the seat is {wanted:?}"), || seat() == Some(wanted)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn everyone_sees_the_teachers_screen_until_it_ends() {
    let (teacher, students, keys) = class(3).await;
    let screen = still();
    teacher.handle.share(own(Arc::clone(&screen)), &keys[..2], ShareLook::default()).unwrap();
    for student in &students[..2] {
        eventually("the picture is there", || sees(student, TEACHERS)).await;
        let shared = student.pc.scene().shared.unwrap();
        assert_eq!((shared.from.as_str(), &shared.options.whose), ("Ms Okonkwo", &None));
        assert!(shared.options.full_screen && !shared.options.can_close);
        assert!(!student.pc.is_locked());
    }
    assert_eq!(students[2].pc.scene().shared, None, "it wasn't meant for everyone");

    teacher.handle.stop_sharing();
    for student in &students[..2] {
        eventually("it is gone", || student.pc.scene().shared.is_none()).await;
    }
    assert!(teacher.handle.sharing().is_none());
    eventually("nothing is captured any more", || Arc::strong_count(&screen) == 1).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn closing_the_console_ends_the_capture_and_the_windows() {
    let (teacher, students, keys) = class(1).await;
    let screen = still();
    teacher.handle.share(own(Arc::clone(&screen)), &keys, ShareLook::default()).unwrap();
    eventually("the picture is there", || sees(&students[0], TEACHERS)).await;
    drop(teacher);
    eventually("it is gone", || students[0].pc.scene().shared.is_none()).await;
    eventually("nothing is captured any more", || Arc::strong_count(&screen) == 1).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whoever_comes_later_still_gets_a_complete_picture() {
    let (mut teacher, students, mut keys) = class(1).await;
    let file = teacher.enrolment(Role::Teacher);
    let late = Student::start(2, vec![file.into()]).await;
    keys.push(late.node.public_key());
    // Nothing on this screen ever changes, so only a complete picture can help.
    teacher.handle.share(own(still()), &keys, window()).unwrap();
    eventually("the picture is there", || sees(&students[0], TEACHERS)).await;
    has_seat(&teacher, keys[1], Seat::Waiting).await;

    teacher.handle.add_by_address(late.address()).await.unwrap();
    teacher.wait_for_link(keys[1], LinkState::Online).await;
    eventually("the late one sees it too", || sees(&late, TEACHERS)).await;
    has_seat(&teacher, keys[1], Seat::Watching).await;

    // After a dropout as well.
    late.pc.forget_shown();
    let was_gone = || late.pc.has_shown(|scene| scene.shared.is_none());
    teacher.break_links_until("it is gone meanwhile", was_gone).await;
    for student in [&students[0], &late] {
        eventually("it is back", || sees(student, TEACHERS)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_student_may_close_it_only_if_the_teacher_says_so() {
    let (mut teacher, students, keys) = class(1).await;
    let (student, pc) = (&students[0], keys[0]);
    let look = ShareLook { can_close: false, ..window() };
    teacher.handle.share(own(still()), &keys, look).unwrap();
    eventually("the picture is there", || sees(student, TEACHERS)).await;
    student.desk.student(StudentAction::CloseShared);
    student.desk.student(StudentAction::RaiseHand(true));
    teacher
        .wait_for("the hand", |event| matches!(event, ConsoleEvent::Hand { raised: true, .. }))
        .await;
    assert!(student.pc.scene().shared.is_some());

    teacher.handle.share(own(still()), &keys, window()).unwrap();
    let is_closable = || student.pc.scene().shared.is_some_and(|shared| shared.options.can_close);
    eventually("it can be closed now", is_closable).await;
    has_seat(&teacher, pc, Seat::Watching).await;
    student.desk.student(StudentAction::CloseShared);
    has_seat(&teacher, pc, Seat::Closed).await;
    assert_eq!(student.pc.scene().shared, None);

    // It stays closed after a dropout, until the teacher shows it again.
    teacher.reconnect(pc).await;
    student.sees("the console is back", |w| w.connected.len() == 1).await;
    assert_eq!(student.pc.scene().shared, None);
    teacher.handle.share_with(&pc);
    eventually("the picture is back", || sees(student, TEACHERS)).await;
}

/// Their PC says "it's open" and "it's closed" almost in one breath, while the teacher's
/// PC is busy with something else.
#[test]
fn closing_it_at_once_is_not_overtaken_by_opening_it() {
    let elsewhere = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let here = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let mut teacher = here.block_on(Teacher::start(None));
    let consoles = vec![teacher.enrolment(Role::Teacher).into()];
    let student = SimulatedPc::still(1);
    let student =
        elsewhere.block_on(Student::start_as(student, 1, consoles, Capabilities::default()));
    let pc = student.node.public_key();
    here.block_on(async {
        teacher.handle.add_by_address(student.address()).await.unwrap();
        teacher.wait_for_link(pc, LinkState::Online).await;
        // It takes a few tries to hit the right moment.
        for round in 0..20 {
            teacher.handle.share(own(still()), &[pc], window()).unwrap();
            while student.pc.scene().shared.is_none() {
                tokio::task::yield_now().await;
            }
            student.desk.student(StudentAction::CloseShared);
            // Nothing of the console runs until both have arrived.
            std::thread::sleep(Duration::from_millis(20));
            has_seat(&teacher, pc, Seat::Closed).await;
            tokio::time::sleep(Duration::from_millis(20)).await;
            let seat = teacher.handle.sharing().unwrap().seats[&pc];
            assert_eq!(seat, Seat::Closed, "round {round}");
        }
        drop(teacher);
    });
    elsewhere.shutdown_background();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_students_screen_reaches_the_others_and_they_are_told() {
    let (mut teacher, students, keys) = class(3).await;
    teacher.handle.share(screen_of(keys[0]), &keys, window()).unwrap();
    for student in &students[1..] {
        eventually("the first one's screen is there", || sees(student, 1)).await;
        let shared = student.pc.scene().shared.unwrap();
        assert_eq!(shared.options.whose.as_deref(), Some("Amira"));
    }
    let first = &students[0];
    let told = first.pc.watching();
    assert_eq!(
        (told.for_class.as_slice(), told.close_up.len()),
        (["Ms Okonkwo".into()].as_slice(), 0)
    );
    assert_eq!(first.pc.scene().shared, None, "their own screen would show itself without end");
    // The teacher's own pictures are something else.
    assert!(teacher.pictures.try_recv().is_err());

    // Someone who joins later catches up.
    teacher.handle.stop_sharing();
    eventually("the first one is told", || first.pc.watching().for_class.is_empty()).await;
    eventually("it is gone", || students[1].pc.scene().shared.is_none()).await;
    teacher.handle.share(screen_of(keys[0]), &keys[1..2], window()).unwrap();
    eventually("the second one sees it", || sees(&students[1], 1)).await;
    teacher.handle.share_with(&keys[2]);
    eventually("the third one does too", || sees(&students[2], 1)).await;
    teacher.wait_for("the list changed", |event| *event == ConsoleEvent::ShareChanged).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_shared_student_who_drops_off_is_not_shown_as_if_live() {
    let (mut teacher, students, keys) = class(2).await;
    teacher.handle.share(screen_of(keys[0]), &keys, window()).unwrap();
    eventually("the first one's screen is there", || sees(&students[1], 1)).await;

    let mut students = students.into_iter();
    let (first, second) = (students.next().unwrap(), students.next().unwrap());
    let address = first.address();
    let common::Student { node, folder, .. } = first;
    node.stop().await;
    teacher.wait_for_link(keys[0], LinkState::Offline).await;
    eventually("the picture is gone", || second.pc.shared_picture().is_none()).await;
    assert!(second.pc.scene().shared.is_some(), "the window waits");
    drop((folder, address));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn keyboards_rest_except_for_whoever_takes_over() {
    let (mut teacher, students, keys) = class(2).await;
    let look = ShareLook { lock_input: true, ..ShareLook::default() };
    teacher.handle.share(own(still()), &keys, look).unwrap();
    for (student, pc) in students.iter().zip(&keys) {
        eventually("the keyboard is locked", || student.pc.is_locked()).await;
        assert_eq!(student.pc.scene().locked_by.as_deref(), Some("Ms Okonkwo"));
        has_seat(&teacher, *pc, Seat::Watching).await;
    }

    teacher.handle.share_control(Some(keys[0]));
    eventually("the first one can type", || !students[0].pc.is_locked()).await;
    assert!(students[1].pc.is_locked());
    let click = InputEvent::Move { x: 7, y: 9 };
    students[1].desk.student(StudentAction::UseShared(InputEvent::Move { x: 1, y: 1 }));
    students[0].desk.student(StudentAction::UseShared(click));
    let arrived = teacher
        .wait_for("the pointer", |event| matches!(event, ConsoleEvent::SharedInput { .. }))
        .await;
    assert_eq!(arrived, ConsoleEvent::SharedInput { pc: keys[0], event: click });

    teacher.handle.share_control(None);
    eventually("the first one is locked again", || students[0].pc.is_locked()).await;
    students[0].desk.student(StudentAction::UseShared(click));
    students[0].desk.student(StudentAction::RaiseHand(true));
    let next = teacher
        .wait_for("the hand", |event| {
            matches!(event, ConsoleEvent::Hand { .. } | ConsoleEvent::SharedInput { .. })
        })
        .await;
    assert!(matches!(next, ConsoleEvent::Hand { .. }));

    teacher.handle.stop_sharing();
    for student in &students {
        eventually("the keyboard works again", || !student.pc.is_locked()).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_teachers_cannot_show_something_at_once() {
    let first = Teacher::start_as("Ms Okonkwo", None).await;
    let mut second = Teacher::start_as("Mr Lind", None).await;
    let files = [&first, &second].map(|teacher| teacher.enrolment(Role::Teacher).into());
    let student = Student::start(3, files.to_vec()).await;
    let key = student.node.public_key();
    for teacher in [&first, &second] {
        teacher.handle.add_by_address(student.address()).await.unwrap();
    }
    first.handle.share(own(still()), &[key], window()).unwrap();
    eventually("the picture is there", || sees(&student, TEACHERS)).await;
    second.handle.share(own(still()), &[key], window()).unwrap();
    has_seat(&second, key, Seat::Refused).await;
    let failed =
        second.wait_for("the reason", |event| matches!(event, ConsoleEvent::Failed { .. })).await;
    let ConsoleEvent::Failed { action, reason, .. } = failed else { unreachable!() };
    assert_eq!(action, "share.show");
    assert_eq!(reason, "Ms Okonkwo is already showing a screen on this PC");
    assert_eq!(student.pc.scene().shared.unwrap().from, "Ms Okonkwo");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn someone_who_may_only_look_can_show_nothing() {
    let (teacher, student, key) = common::connected(Role::Viewer).await;
    teacher.handle.share(own(still()), &[key], window()).unwrap();
    has_seat(&teacher, key, Seat::Refused).await;
    assert_eq!(student.pc.scene().shared, None);
}

/// Everything moves until someone stops it. It is drawn before it begins, because
/// drawing it takes longer than anything that is tested here.
#[derive(Clone)]
struct Film {
    pictures: Arc<Vec<Frame>>,
    /// The last one shown.
    step: Arc<AtomicUsize>,
    ended: Arc<AtomicBool>,
}

impl Film {
    fn new() -> Self {
        let pictures = Arc::new((0..8).map(waves).collect());
        Self { pictures, step: Arc::default(), ended: Arc::default() }
    }

    fn last(&self) -> &Frame {
        &self.pictures[self.step.load(Ordering::Relaxed) % self.pictures.len()]
    }
}

/// Every pixel changes from one step to the next.
fn waves(step: u32) -> Frame {
    let height = |place: u16| (f32::from(place) / 256.0 * TAU).sin() * 100.0 + 128.0;
    let wave: Vec<u8> = (0..256).map(|place| height(place) as u8).collect();
    let at = |place: u32| wave[(place % 256) as usize];
    let mut frame = Frame::filled(SIZE.0, SIZE.1, [0, 0, 0, 255]).unwrap();
    for (index, pixel) in frame.pixels.chunks_exact_mut(4).enumerate() {
        let (x, y) = (index as u32 % SIZE.0, index as u32 / SIZE.0);
        pixel[0] = at(x * 15 + y * 11 + step * 13);
        pixel[1] = at(x * 9 + y * 13 + step * 9);
        pixel[2] = at(x * 6 + y * 7 + step * 21);
    }
    frame
}

impl ScreenSource for Film {
    fn monitors(&mut self) -> Result<Vec<MonitorInfo>, CaptureError> {
        Ok(Vec::new())
    }

    fn next_frame(&mut self, _: MonitorChoice, timeout: Duration) -> Result<Grab, CaptureError> {
        if self.ended.load(Ordering::Relaxed) {
            std::thread::sleep(timeout);
            return Ok(Grab::Unchanged);
        }
        self.step.fetch_add(1, Ordering::Relaxed);
        Ok(Grab::Frame(self.last().clone()))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_film_is_sent_as_video_and_rests_sharp() {
    if h264::probe() != (H264Support { encode: true, decode: true }) {
        println!("skipped, because this PC has no H.264");
        return;
    }
    let can = Capabilities { h264_encode: true, h264_decode: true, ..Capabilities::default() };
    let (teacher, students, keys) = class_with(2, can).await;
    let film = Film::new();
    let open: OpenScreen = Arc::new({
        let film = film.clone();
        move || Ok(Box::new(film.clone()))
    });
    teacher.handle.share(own(open), &keys, ShareLook::default()).unwrap();
    for student in &students {
        eventually("the film is a video", || student.pc.has_played_video()).await;
    }
    film.ended.store(true, Ordering::Relaxed);
    // As a video it is about 10 away from the original, and as a picture 5.
    for student in &students {
        let blur = |picture: Frame| difference(&picture, film.last()).unwrap().mean;
        let is_sharp = || student.pc.shared_picture().is_some_and(|picture| blur(picture) < 7.0);
        eventually("the last picture is sharp", is_sharp).await;
    }
}
