//! Two teachers who look after the same PC, each with a console of their own.

use std::sync::Arc;

use rw_console::{Console, ConsoleConfig, ConsoleHandle, RulesOrder};
use rw_link::Identity;
use rw_policy::ruleset::RuleSet;
use rw_proto::{Command, HelpCommand, Hold, MonitorChoice, PublicKey, Role};
use tempfile::TempDir;

use crate::teacher::{Student, Teacher};

/// Somebody else at another PC. Nobody looks at their window here.
struct Colleague {
    console: Console,
    _folder: TempDir,
}

impl Colleague {
    fn handle(&self) -> ConsoleHandle {
        self.console.handle()
    }
}

impl Teacher {
    /// One student whom both of them look after.
    fn with_colleague(name: &str) -> (Self, Colleague, Student, PublicKey) {
        let teacher = Self::new();
        let folder = TempDir::new().unwrap();
        let config = ConsoleConfig::new(folder.path().into());
        let starting =
            Console::start(config, Identity::generate().unwrap(), Arc::new(|_, _, _| ()));
        let (console, _) = teacher.runtime.block_on(starting).unwrap();
        let colleague = Colleague { console, _folder: folder };
        colleague.handle().change_settings(|settings| settings.display_name = name.into()).unwrap();
        let handles = [teacher.handle(), colleague.handle()];
        let file = |handle: &ConsoleHandle| handle.create_enrolment(Role::Teacher, 1, vec![]);
        let files = handles.iter().map(|handle| file(handle).unwrap()).collect();
        let student = teacher.start_shared_student(1, files);
        let key = student.node.public_key();
        for handle in handles {
            let address = student.node.address().to_string();
            teacher.runtime.block_on(handle.add_by_address(address)).unwrap();
        }
        teacher.until("the student is on the board", || teacher.names() == ["LAB-01"]);
        (teacher, colleague, student, key)
    }
}

#[test]
fn a_teacher_sees_what_a_colleague_does_with_the_same_pc() {
    let (teacher, colleague, student, key) = Teacher::with_colleague("Mr Lind");
    teacher.click("LAB-01");
    teacher.until("the colleague is there", || {
        teacher.fact("Colleagues").as_deref() == Some("Mr Lind")
    });
    assert_eq!(teacher.fact("Locked by"), None);
    let theirs = colleague.handle();
    theirs.set_hold(&key, Hold { lock_input: true, eyes_up: Some("Look at the board".into()) });
    teacher.until("who holds the PC", || teacher.fact("Locked by").as_deref() == Some("Mr Lind"));
    teacher
        .until("whose words they are", || teacher.fact("Eyes up by").as_deref() == Some("Mr Lind"));

    // Both lock it. Whoever stops first hears why it stays locked.
    teacher.click("Lock mouse and keyboard");
    teacher.click("Unlock mouse and keyboard");
    assert_eq!(teacher.toast(), "LAB-01 is still locked by Mr Lind");
    assert!(student.pc.is_locked());
    theirs.set_hold(&key, Hold::default());
    teacher.until("it is free again", || teacher.fact("Locked by").is_none());
    assert!(!student.pc.is_locked());

    // There is one mouse.
    let take = Command::Help(HelpCommand::TakeControl(MonitorChoice::Primary));
    teacher.runtime.block_on(theirs.request(&key, take)).unwrap();
    teacher.until("who has it", || teacher.fact("Helped by").as_deref() == Some("Mr Lind"));

    let exam = RuleSet { name: "Exam".into(), block_internet: true, ..RuleSet::default() };
    let id = theirs.save_rules(exam).unwrap();
    let order = theirs.order_rules(&key, RulesOrder::Use { set: id, until: None });
    teacher.runtime.block_on(order).unwrap();
    teacher
        .until("whose rules they are", || teacher.fact("Rules from").as_deref() == Some("Mr Lind"));
    drop(colleague);
    teacher.until("the colleague has gone", || teacher.fact("Colleagues").is_none());
    teacher.close();
}
