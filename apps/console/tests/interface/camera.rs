//! Students who switch their camera on. The cameras are test pattern; none is opened.

use roomwright_console::ui::CameraLook;
use rw_proto::Role;
use rw_student::{CameraStage, StudentAction};

use crate::teacher::{Student, Teacher, centre};

impl Student {
    fn camera(&self) -> Option<CameraStage> {
        self.pc.scene().camera.map(|camera| camera.stage)
    }
}

impl Teacher {
    fn with_cameras(size: u32) -> (Self, Vec<Student>) {
        Self::with_class_from(Role::Teacher, size, |file| file.may_ask_for_camera = true)
    }

    /// What the bar above the board says about cameras.
    fn cameras(&self) -> String {
        self.app.window().get_cameras().text.into()
    }

    fn looks(&self) -> Vec<CameraLook> {
        self.desks().iter().map(|desk| desk.camera).collect()
    }

    /// How wide the picture is that this student's camera gives.
    fn face(&self, seat: usize) -> u32 {
        self.desks()[seat].face.size().width
    }
}

#[test]
fn the_teacher_sees_those_who_switch_their_camera_on() {
    let (teacher, students) = Teacher::with_cameras(3);
    let window = teacher.app.window();
    students[2].pc.set_camera(None);
    teacher.click("Ask for their cameras");
    let refused = "You can't see LAB-03: this PC has no camera";
    teacher.until("one has none", || teacher.toast() == refused);
    let asked = "2 students have been asked to switch their cameras on";
    teacher.until("the others are asked", || teacher.cameras() == asked);
    assert_eq!(teacher.looks(), [CameraLook::Asked, CameraLook::Asked, CameraLook::None]);
    assert!(students.iter().all(|student| !student.pc.is_seen()), "nobody has agreed yet");
    assert!(teacher.sees("Never mind") && !teacher.sees("Show faces large"));

    students[0].desk.student(StudentAction::CameraOn);
    let seen = "You see LAB-01 · LAB-02 hasn't answered yet";
    teacher.until("the bar says so", || teacher.cameras() == seen);
    teacher.until("the desk shows them", || teacher.face(0) > 0);
    students[1].desk.student(StudentAction::CameraOff);
    teacher.until("the teacher is told", || teacher.toast() == "LAB-02 left the camera off");
    assert_eq!(teacher.looks(), [CameraLook::Seen, CameraLook::None, CameraLook::None]);
    assert_eq!((teacher.face(1), teacher.face(2)), (0, 0));

    teacher.click("Show faces large");
    assert!(window.get_faces_first() && teacher.sees("Show screens large"));
    teacher.click("Stop the cameras");
    teacher.until("it is off", || students[0].camera().is_none() && !students[0].pc.is_seen());
    teacher.until("the bar is gone", || !window.get_cameras().on);
    assert_eq!(teacher.looks(), [CameraLook::None; 3]);
    assert_eq!(teacher.face(0), 0, "the last picture doesn't stay");
    assert!(!window.get_faces_first(), "the next time begins as usual");

    // Whoever is chosen is asked alone, and may change their mind.
    teacher.click("LAB-02");
    teacher.with_control_and_shift("d");
    teacher.until("one is asked", || students[1].camera() == Some(CameraStage::Asked));
    assert!(students[0].camera().is_none());
    students[1].desk.student(StudentAction::CameraOn);
    teacher.until("they are seen", || teacher.face(1) > 0);
    students[1].desk.student(StudentAction::CameraOff);
    let off = "LAB-02 has switched the camera off";
    teacher.until("the teacher is told", || teacher.toast() == off && teacher.face(1) == 0);
    teacher.close();
}

#[test]
fn a_student_can_be_seen_next_to_their_screen() {
    let (teacher, students) = Teacher::with_cameras(1);
    let first = &students[0];
    let look = teacher.look_at("LAB-01");
    let press = |name: &str| {
        let (x, y) = centre(&look, name);
        teacher.stage.on(&look).click(x, y);
        teacher.breathe();
    };
    press("Ask for the student's camera");
    teacher.until("they are asked", || first.camera() == Some(CameraStage::Asked));
    teacher.until("the window says so", || look.get_camera() == CameraLook::Asked);
    first.desk.student(StudentAction::CameraOn);
    teacher.until("they are seen", || look.get_face().size().width > 0);
    let face = "The student's camera. Move it to the other side";
    let (before, _) = centre(&look, face);
    press(face);
    let (after, _) = centre(&look, face);
    assert!(look.get_face_left() && after + 200.0 < before, "{before} {after}");
    press("Stop the camera");
    teacher.until("it is off", || first.camera().is_none() && !first.pc.is_seen());
    teacher.until("the picture is gone", || look.get_face().size().width == 0);

    // Whoever has the student's mouse could switch it on in their place.
    press("Help with mouse and keyboard");
    teacher.until("the teacher has them", || first.watching().control.is_some());
    press("Ask for the student's camera");
    let first_give_back = "Give the mouse and keyboard back first, so that the student can answer";
    assert_eq!(look.get_toast(), first_give_back);
    assert!(first.camera().is_none());
    teacher.close();
}

#[test]
fn without_permission_nothing_is_said_about_cameras() {
    let (teacher, _students) = Teacher::with_class(1);
    assert!(!teacher.app.window().get_has_cameras());
    assert!(!teacher.sees("Ask for their cameras") && teacher.sees("Show my screen…"));
    teacher.with_control_and_shift("d");
    assert!(teacher.handle().cameras().is_empty());
    assert!(!teacher.look_at("LAB-01").get_has_camera());
    teacher.close();
}
