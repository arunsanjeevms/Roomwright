//! The list of teachers who share this PC, and signing out.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

use rw_link::Identity;
use rw_record::SHORTEST_PASSWORD;
use tokio::task::spawn_blocking;

use crate::{
    app::{App, list, on},
    profiles::{FIRST, Profile, ProfileError, Profiles},
    ui::{SheetKind, TeacherRow},
};

/// Who is using this console right now.
#[derive(Clone)]
pub struct SignedIn {
    pub profiles: Profiles,
    pub id: u32,
    /// The key that all teachers here share.
    pub identity: Arc<Identity>,
}

#[derive(Default)]
pub struct TeacherWork {
    list: RefCell<Vec<Profile>>,
    signs_out: Cell<bool>,
}

/// The lines for a list of teachers. `you` is nobody before anyone has signed in.
pub fn rows(teachers: &[Profile], you: Option<u32>) -> Vec<TeacherRow> {
    let row = |teacher: &Profile| {
        let is_you = you == Some(teacher.id);
        let note = match (is_you, teacher.has_password) {
            (true, true) => "You, with a password",
            (true, false) => "You, without a password",
            (false, true) => "Opens with a password",
            (false, false) => "Opens without a password",
        };
        TeacherRow {
            name: teacher.name.as_str().into(),
            note: note.into(),
            you: is_you,
            has_password: teacher.has_password,
            can_go: !is_you && teacher.id != FIRST,
        }
    };
    teachers.iter().map(row).collect()
}

/// Everyone holds the same key, so one door without a lock is enough for a stranger.
fn unlocked(teachers: &[Profile]) -> String {
    let open: Vec<_> = teachers.iter().filter(|teacher| !teacher.has_password).collect();
    match open.as_slice() {
        [] => String::new(),
        _ if open.len() == teachers.len() => String::new(),
        [one] => format!(
            "{0} has no password, so anyone at this PC can still open Roomwright as {0}.",
            one.name
        ),
        many => format!(
            "{} teachers have no password, so anyone at this PC can still open Roomwright as one \
             of them.",
            many.len()
        ),
    }
}

/// What is wrong with a new password that was typed twice.
fn check(password: &str, again: &str) -> Result<(), String> {
    if password.chars().count() < SHORTEST_PASSWORD {
        return Err(format!("Use at least {SHORTEST_PASSWORD} characters for the password."));
    }
    if password != again {
        return Err("The two passwords aren't the same.".to_owned());
    }
    Ok(())
}

fn sentence(error: &ProfileError) -> String {
    match error {
        ProfileError::WrongPassword => "That isn't the password you have now.".to_owned(),
        other => format!("It didn't work: {other}."),
    }
}

impl App {
    pub(crate) fn connect_teachers(self: &Rc<Self>) {
        on!(self, on_teachers_touched() => |app| app.window.set_problem("".into()));
        on!(self, on_save_teacher_password(row, old, new, again) => |app| {
            app.save_teacher_password(row, &old, &new, &again);
        });
        on!(self, on_drop_teacher_password(row, old) => |app| {
            app.change_teacher_password(row, &old, None);
        });
        on!(self, on_remove_teacher(row) => |app| app.remove_teacher(row));
        on!(self, on_add_teacher(name, password, again, with_plan) => |app| {
            app.add_teacher(&name, &password, &again, with_plan);
        });
        on!(self, on_sign_out() => |app| app.sign_out());
        on!(self, on_stay() => |app| app.teachers.signs_out.set(false));
        self.window.set_has_teachers(self.around.teacher.is_some());
        self.show_teachers();
    }

    pub(crate) fn teachers_sheet_opening(&self) {
        self.window.set_teachers_editing(-1);
        self.window.set_teachers_removing(-1);
        self.window.set_teachers_adding(false);
        self.show_teachers();
    }

    fn show_teachers(&self) {
        let Some(own) = &self.around.teacher else { return };
        let mut teachers = own.profiles.list().unwrap_or_else(|error| {
            tracing::error!(%error, "the teachers can't be listed");
            Vec::new()
        });
        if let Some(you) = teachers.iter_mut().find(|teacher| teacher.id == own.id) {
            you.name = self.console.settings().display_name;
        }
        let window = &self.window;
        window.set_teachers(list(rows(&teachers, Some(own.id))));
        window.set_teachers_unlocked(unlocked(&teachers).into());
        window.set_can_sign_out(needs_sign_in(&teachers));
        self.teachers.list.replace(teachers);
    }

    fn teacher_in(&self, row: i32) -> Option<Profile> {
        self.teachers.list.borrow().get(usize::try_from(row).ok()?).cloned()
    }

    /// Does something that may take a moment, and then says what has changed.
    fn with_teachers(
        &self,
        work: impl FnOnce(SignedIn) -> Result<(), ProfileError> + Send + 'static,
        (action, target): (&'static str, String),
        done: String,
    ) {
        let Some(own) = self.around.teacher.clone() else { return };
        self.window.set_problem("".into());
        self.window.set_teachers_busy(true);
        let work = async move {
            let result = spawn_blocking(move || work(own)).await;
            result.map_err(|error| format!("It didn't work: {error}."))
        };
        self.run(work, move |app, result| {
            app.window.set_teachers_busy(false);
            match result.and_then(|result| result.map_err(|error| sentence(&error))) {
                Ok(()) => {
                    app.console.note(action, &target, "");
                    app.teachers_sheet_opening();
                    app.toast(&done);
                }
                Err(problem) if app.window.get_sheet() == SheetKind::Teachers => {
                    app.window.set_problem(problem.into());
                }
                Err(problem) => app.toast(&problem),
            }
        });
    }

    fn save_teacher_password(&self, row: i32, old: &str, new: &str, again: &str) {
        match check(new, again) {
            Ok(()) => self.change_teacher_password(row, old, Some(new)),
            Err(problem) => self.window.set_problem(problem.into()),
        }
    }

    fn change_teacher_password(&self, row: i32, old: &str, new: Option<&str>) {
        let Some(teacher) = self.teacher_in(row) else { return };
        let done = match (&new, teacher.has_password) {
            (None, _) => format!("{} has no password now", teacher.name),
            (Some(_), true) => format!("{} has a new password", teacher.name),
            (Some(_), false) => format!("{} has a password now", teacher.name),
        };
        let (old, new) = (old.to_owned(), new.map(str::to_owned));
        let id = teacher.id;
        let change = move |own: SignedIn| {
            // A colleague may have forgotten theirs, so only your own is asked for.
            if id == own.id && !own.profiles.is_password(id, &old)? {
                return Err(ProfileError::WrongPassword);
            }
            own.profiles.set_password(id, &own.identity, new.as_deref())
        };
        self.with_teachers(change, ("teachers.password", teacher.name), done);
    }

    fn remove_teacher(&self, row: i32) {
        let Some(teacher) = self.teacher_in(row) else { return };
        let done = format!("{} is no longer on this PC", teacher.name);
        let id = teacher.id;
        let remove = move |own: SignedIn| own.profiles.remove(id);
        self.with_teachers(remove, ("teachers.remove", teacher.name), done);
    }

    fn add_teacher(&self, name: &str, password: &str, again: &str, with_plan: bool) {
        let name = name.trim().to_owned();
        let is_there =
            |teacher: &Profile| teacher.name.trim().to_lowercase() == name.to_lowercase();
        let problem = if name.is_empty() {
            Some("Type a name, so students know who can see their screen.".to_owned())
        } else if self.teachers.list.borrow().iter().any(is_there) {
            Some(format!("There is a {name} already. Use another name to tell them apart."))
        } else if password.is_empty() {
            None
        } else {
            check(password, again).err()
        };
        if let Some(problem) = problem {
            self.window.set_problem(problem.into());
            return;
        }
        let password = (!password.is_empty()).then(|| password.to_owned());
        let settings = self.console.settings();
        let done = format!("{name} can sign in here now");
        let target = name.clone();
        let add = move |own: SignedIn| {
            // Their rules have the same numbers as others', so student PCs need another
            // way to tell them apart.
            let library = Identity::generate()?.public();
            let settings = settings.for_colleague(&name, library, with_plan);
            own.profiles.add(&own.identity, &settings, password.as_deref()).map(drop)
        };
        self.with_teachers(add, ("teachers.add", target), done);
    }

    /// Closes everything and asks again who is teaching.
    fn sign_out(&self) {
        self.teachers.signs_out.set(true);
        if self.may_close() {
            self.leave();
        }
    }

    /// Whether the program should start again after it has closed.
    pub fn signs_out(&self) -> bool {
        self.teachers.signs_out.get()
    }
}

/// Whether the program has to ask who is teaching.
pub fn needs_sign_in(teachers: &[Profile]) -> bool {
    teachers.len() > 1 || teachers.iter().any(|teacher| teacher.has_password)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn teacher(id: u32, name: &str, has_password: bool) -> Profile {
        Profile { id, name: name.into(), has_password }
    }

    #[test]
    fn one_open_door_is_worth_a_word() {
        let okonkwo = || teacher(1, "Ms Okonkwo", true);
        let lind = |has_password| teacher(2, "Mr Lind", has_password);
        assert_eq!(unlocked(&[okonkwo(), lind(true)]), "");
        assert_eq!(
            unlocked(&[okonkwo(), lind(false)]),
            "Mr Lind has no password, so anyone at this PC can still open Roomwright as Mr Lind."
        );
        let adler = teacher(3, "Dr Adler", false);
        assert!(unlocked(&[okonkwo(), lind(false), adler]).starts_with("2 teachers have"));
        // Whoever wants no passwords at all has nothing to be told.
        assert_eq!(unlocked(&[lind(false)]), "");
    }

    #[test]
    fn the_program_asks_only_if_there_is_a_choice_or_a_lock() {
        assert!(!needs_sign_in(&[]) && !needs_sign_in(&[teacher(1, "Ms Okonkwo", false)]));
        assert!(needs_sign_in(&[teacher(1, "Ms Okonkwo", true)]));
        assert!(needs_sign_in(&[teacher(1, "A", false), teacher(2, "B", false)]));
    }

    #[test]
    fn nobody_removes_themselves_or_the_first() {
        let teachers = [teacher(1, "A", false), teacher(2, "B", true), teacher(3, "C", false)];
        let can_go =
            |you| rows(&teachers, Some(you)).iter().map(|it| it.can_go).collect::<Vec<_>>();
        assert_eq!(can_go(1), [false, true, true]);
        assert_eq!(can_go(3), [false, true, false]);
        assert_eq!(rows(&teachers, None)[1].note, "Opens with a password");
    }

    #[test]
    fn a_new_password_is_long_enough_and_typed_twice() {
        assert_eq!(check("blue whale 7", "blue whale 7"), Ok(()));
        assert!(check("short", "short").unwrap_err().contains("8 characters"));
        assert!(check("blue whale 7", "blue whale 8").is_err());
    }
}
