//! A teacher asks to see students, over real connections. Their cameras show test
//! patterns, and no real camera is opened.

mod common;

use std::time::Duration;

use common::{Student, Teacher, eventually};
use jiff::Timestamp;
use rw_console::{CAMERA, CameraEnd, CameraStage, ConsoleEvent, LinkState};
use rw_media::{Applied, Canvas, Frame, Scaler, TestPattern, compare::difference};
use rw_proto::{
    Command, HelpCommand, Hold, MediaPacket, MediaPayload, MonitorChoice, PublicKey, Refusal, Role,
    ScreenState,
};
use rw_student::{CameraHere, CameraStage as Stage, Deed, StudentAction};

struct Class {
    teacher: Teacher,
    students: Vec<Student>,
    keys: Vec<PublicKey>,
}

impl Class {
    async fn start(count: u32) -> Self {
        Self::start_with(count, true).await
    }

    async fn start_with(count: u32, may_ask: bool) -> Self {
        let mut teacher = Teacher::start(None).await;
        let mut file = teacher.enrolment(Role::Teacher);
        file.may_ask_for_camera = may_ask;
        let (mut students, mut keys) = (Vec::new(), Vec::new());
        for seed in 1..=count {
            let student = Student::start(seed, vec![file.clone().into()]).await;
            keys.push(student.node.public_key());
            teacher.handle.add_by_address(student.address()).await.unwrap();
            students.push(student);
        }
        for key in &keys {
            teacher.wait_for_link(*key, LinkState::Online).await;
        }
        Self { teacher, students, keys }
    }

    fn ask(&self) {
        self.teacher.handle.ask_for_cameras(&self.keys);
    }

    fn here(&self, at: usize) -> Option<CameraHere> {
        self.students[at].pc.scene().camera
    }

    fn stage(&self, at: usize) -> Option<Stage> {
        self.here(at).map(|camera| camera.stage)
    }

    async fn is_asked(&self, at: usize) {
        eventually("the student is asked", || self.stage(at) == Some(Stage::Asked)).await;
    }

    /// The first student is asked and switches the camera on.
    async fn is_seen(&mut self) -> MediaPacket {
        self.ask();
        self.is_asked(0).await;
        self.students[0].desk.student(StudentAction::CameraOn);
        self.picture().await.1
    }

    async fn picture(&mut self) -> (PublicKey, MediaPacket) {
        self.teacher.next_picture(CAMERA).await
    }

    async fn ends(&mut self, why: CameraEnd) {
        let is_end = |event: &ConsoleEvent| matches!(event, ConsoleEvent::CameraEnded { .. });
        let end = self.teacher.wait_for("the end", is_end).await;
        let ConsoleEvent::CameraEnded { pc, why: reason } = end else { unreachable!() };
        assert_eq!((pc, reason), (self.keys[0], why));
        assert!(!self.teacher.handle.cameras().contains_key(&pc));
        let pc = &self.students[0].pc;
        eventually("the camera is off", || !pc.is_seen()).await;
        eventually("the student sees that", || self.here(0).is_none()).await;
    }
}

fn frame(packet: &MediaPacket) -> Frame {
    let mut canvas = Canvas::new(640 * 480);
    assert_eq!(canvas.apply(packet).unwrap(), Applied::Updated);
    canvas.frame().unwrap().clone()
}

/// How far apart a picture is from what this student's camera shows, and from what
/// another one would show.
fn distances(picture: &Frame, seed: u32) -> (f64, f64) {
    let (width, height) = picture.size();
    let far = |seed| {
        let pattern = TestPattern::new(seed + 1000, 640, 480).frame_at(1);
        let mut scaler = Scaler::default();
        difference(picture, scaler.fit(&pattern, width, height).unwrap()).unwrap().mean
    };
    (far(seed), far(seed + 7))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_camera_goes_on_only_when_the_student_wants_it() {
    let mut class = Class::start(2).await;
    class.ask();
    class.is_asked(0).await;
    class.is_asked(1).await;
    assert_eq!(class.here(0).unwrap().from, "Ms Okonkwo");
    let cameras = class.teacher.handle.cameras();
    assert!(cameras.len() == 2 && cameras.values().all(|it| it.stage == CameraStage::Asked));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!class.students[0].pc.is_seen() && !class.students[1].pc.is_seen());

    class.students[1].desk.student(StudentAction::CameraOn);
    let (pc, packet) = class.picture().await;
    assert_eq!(pc, class.keys[1]);
    let picture = frame(&packet);
    assert_eq!(picture.size(), (480, 360));
    let (same, other) = distances(&picture, 2);
    assert!(same * 2.0 < other, "{same} and {other}");
    let teacher = &class.teacher.handle;
    let is_on = |at: usize| {
        let camera = teacher.cameras().get(&class.keys[at]).cloned();
        camera.is_some_and(|it| matches!(it.stage, CameraStage::On { .. }) && it.trouble.is_none())
    };
    eventually("the teacher knows", || is_on(1)).await;
    assert!(!is_on(0) && !class.students[0].pc.is_seen());
    // The student sees what the teacher sees.
    let own = || class.students[1].pc.own_picture();
    eventually("there is a preview", || own().is_some()).await;
    assert!(class.stage(1) == Some(Stage::On) && class.stage(0) == Some(Stage::Asked));
    // Whoever has been asked isn't asked again.
    class.ask();
    assert!(is_on(1) && class.stage(1) == Some(Stage::On));

    teacher.stop_cameras(&class.keys);
    let (one, two) = (&class.students[0].pc, &class.students[1].pc);
    eventually("the camera is off", || !two.is_seen()).await;
    eventually("nobody is asked", || class.here(0).is_none() && class.here(1).is_none()).await;
    assert!(teacher.cameras().is_empty());
    // Only somebody who didn't answer hears about it.
    let was_told =
        |pc: &rw_student::SimulatedPc| pc.news().iter().any(|news| news.deed == Deed::WantedToSee);
    assert!(was_told(one) && !was_told(two));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_student_says_no_or_stops() {
    let mut class = Class::start(1).await;
    class.ask();
    class.is_asked(0).await;
    class.students[0].desk.student(StudentAction::CameraOff);
    class.ends(CameraEnd::Declined).await;

    class.is_seen().await;
    class.students[0].desk.student(StudentAction::CameraOff);
    class.ends(CameraEnd::SwitchedOff).await;
    // Nothing from before comes in late.
    while class.teacher.pictures.try_recv().is_ok() {}
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(class.teacher.pictures.try_recv().is_err());

    let logged = || {
        let log = class.teacher.handle.actions(Timestamp::MIN, Timestamp::MAX, 20).unwrap();
        log.into_iter().map(|action| action.record.action).collect::<Vec<_>>()
    };
    let expected =
        ["camera.switched-off", "camera.accepted", "camera.ask", "camera.declined", "camera.ask"];
    eventually("all of it is in the log", || logged() == expected).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nobody_can_agree_in_the_students_place() {
    let mut class = Class::start(1).await;
    let (teacher, key) = (class.teacher.handle.clone(), class.keys[0]);
    let hold = |on| Command::Help(HelpCommand::Hold(Hold { lock_input: on, eyes_up: None }));
    class.is_seen().await;
    teacher.request(&key, hold(true)).await.unwrap();
    class.ends(CameraEnd::NotFree).await;
    class.ask();
    let reason = "the keyboard and mouse are locked there, so nobody could accept";
    class.ends(CameraEnd::Refused(reason.into())).await;
    teacher.request(&key, hold(false)).await.unwrap();

    class.ask();
    class.is_asked(0).await;
    let control = Command::Help(HelpCommand::TakeControl(MonitorChoice::Primary));
    teacher.request(&key, control.clone()).await.unwrap();
    class.ends(CameraEnd::NotFree).await;
    class.ask();
    let reason = "a teacher is using the mouse and keyboard there, so the student couldn't accept \
                  by themselves";
    class.ends(CameraEnd::Refused(reason.into())).await;
    teacher.request(&key, Command::Help(HelpCommand::EndControl)).await.unwrap();

    // Somebody who is seen already can be helped.
    class.is_seen().await;
    teacher.request(&key, control).await.unwrap();
    class.picture().await;
    assert_eq!(class.stage(0), Some(Stage::On));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cameras_have_to_be_allowed_when_a_pc_is_added() {
    let mut class = Class::start_with(1, false).await;
    assert!(!class.teacher.handle.capabilities(&class.keys[0]).unwrap().camera);
    class.ask();
    let reason = "cameras weren't allowed when this PC was added".to_owned();
    class.ends(CameraEnd::Refused(reason)).await;
    let class = Class::start(1).await;
    assert!(class.teacher.handle.capabilities(&class.keys[0]).unwrap().camera);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pc_without_a_camera_asks_nobody() {
    let mut class = Class::start(1).await;
    class.students[0].pc.set_camera(None);
    class.ask();
    class.ends(CameraEnd::Refused("this PC has no camera".into())).await;
    assert!(!class.students[0].pc.has_shown(|scene| scene.camera.is_some()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unplugged_camera_is_no_secret() {
    let mut class = Class::start(1).await;
    class.ask();
    class.is_asked(0).await;
    let pc = class.students[0].pc.clone();
    pc.set_camera(None);
    class.students[0].desk.student(StudentAction::CameraOn);
    let (_, packet) = class.picture().await;
    assert_eq!(packet.payload, MediaPayload::State(ScreenState::Unavailable));
    let reason = Some("the camera was unplugged or switched off".to_owned());
    let trouble = || class.teacher.handle.cameras().get(&class.keys[0]).unwrap().trouble.clone();
    eventually("the teacher knows why", || trouble() == reason).await;
    eventually("so does the student", || class.here(0).unwrap().trouble == reason).await;

    pc.set_camera(Some(1001));
    eventually("it works again", || trouble().is_none() && pc.is_seen()).await;
    eventually("the student knows", || class.here(0).unwrap().trouble.is_none()).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_connection_begins_without_the_camera() {
    let mut class = Class::start(1).await;
    class.is_seen().await;
    class.teacher.handle.reconnect();
    class.ends(CameraEnd::Lost).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_one_teacher_at_a_time_sees_a_student() {
    let mut teacher = Teacher::start(None).await;
    let mut other = Teacher::start_as("Mr Lindqvist", None).await;
    let mut files = [teacher.enrolment(Role::Teacher), other.enrolment(Role::Teacher)];
    files.iter_mut().for_each(|file| file.may_ask_for_camera = true);
    let student = Student::start(1, files.map(Into::into).into()).await;
    let key = student.node.public_key();
    for teacher in [&mut teacher, &mut other] {
        teacher.handle.add_by_address(student.address()).await.unwrap();
        teacher.wait_for_link(key, LinkState::Online).await;
    }
    let mut class = Class { teacher, students: vec![student], keys: vec![key] };
    class.is_seen().await;
    other.handle.ask_for_cameras(&[key]);
    let is_end = |event: &ConsoleEvent| matches!(event, ConsoleEvent::CameraEnded { .. });
    let end = other.wait_for("the end", is_end).await;
    let reason = "Ms Okonkwo has asked for this camera already".to_owned();
    assert_eq!(end, ConsoleEvent::CameraEnded { pc: key, why: CameraEnd::Refused(reason) });
    class.picture().await;
    assert_eq!(class.here(0).unwrap().from, "Ms Okonkwo");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_viewer_may_not_ask() {
    let mut teacher = Teacher::start(None).await;
    let mut file = teacher.enrolment(Role::Viewer);
    file.may_ask_for_camera = true;
    let student = Student::start(1, vec![file.into()]).await;
    let key = student.node.public_key();
    teacher.handle.add_by_address(student.address()).await.unwrap();
    teacher.wait_for_link(key, LinkState::Online).await;
    teacher.handle.ask_for_cameras(&[key]);
    let is_end = |event: &ConsoleEvent| matches!(event, ConsoleEvent::CameraEnded { .. });
    let end = teacher.wait_for("the end", is_end).await;
    let reason = Refusal::NeedsRole(Role::Teacher).to_string();
    assert_eq!(end, ConsoleEvent::CameraEnded { pc: key, why: CameraEnd::Refused(reason) });
    assert!(!student.pc.has_shown(|scene| scene.camera.is_some()));
}
