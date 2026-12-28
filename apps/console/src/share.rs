//! Showing a screen to the class: the teacher's own, or a student's.

use std::{
    cell::{Cell, RefCell},
    io,
    rc::Rc,
};

use rw_console::{Seat, ShareLook, ShareSource, Sharing};
use rw_proto::{InputEvent, MonitorChoice, PublicKey};
use slint::{CloseRequestResponse, ComponentHandle, Model, PlatformError, SharedString};

use crate::{
    app::{App, capital, list, on},
    monitors,
    room::Room,
    ui::{ShareLookView, ShareStrip, ShareView},
};

const NOBODY: &str = "There is nobody to show it to";

/// What the windows remember about the screen that is on show.
#[derive(Default)]
pub(crate) struct OnShow {
    /// The student whose screen it is.
    student: Cell<Option<PublicKey>>,
    /// Which of this PC's own monitors it is.
    own: Cell<Option<MonitorChoice>>,
    /// The student who may use this PC's mouse and keyboard.
    guest: Cell<Option<PublicKey>>,
    /// Roomwright's windows are out of the picture.
    kept_out: Cell<bool>,
    /// Lies on the shared monitor. It is kept once it has been needed.
    strip: RefCell<Option<ShareStrip>>,
    /// The teacher has put the strip away.
    put_away: Cell<bool>,
}

impl App {
    pub(crate) fn connect_share(self: &Rc<Self>) {
        on!(self, on_share_screen(theirs, monitor, look) => |app| {
            app.share_from_dialog(theirs, monitor, &look);
        });
        on!(self, on_stop_sharing() => |app| app.console.stop_sharing());
        on!(self, on_share_here() => |app| {
            let chosen = app.room.borrow().chosen();
            chosen.iter().for_each(|pc| app.console.share_with(pc));
        });
        on!(self, on_let_use(on) => |app| app.let_use(on));
    }

    /// The student whose screen the class sees.
    pub(crate) fn student_on_show(&self) -> Option<PublicKey> {
        self.on_show.student.get()
    }

    // ---- Starting

    /// Fills the dialog before it opens, for the teacher's own screen or that of
    /// the student who is chosen.
    pub(crate) fn share_sheet_opening(&self, theirs: bool) {
        let room = self.room.borrow();
        let student = room.chosen().first().copied().filter(|_| theirs);
        let (whose, audience, monitors) = match student {
            Some(pc) => {
                let status = room.status(&pc);
                let monitors = status.map(|status| status.monitors.clone()).unwrap_or_default();
                (room.label(&pc), others_in_words(&room, &room.others(&pc)), monitors)
            }
            None => {
                let audience = self.in_words(&room, &room.viewers());
                (String::new(), audience, self.around.screen.monitors())
            }
        };
        let window = &self.window;
        window.set_share_whose(whose.into());
        window.set_share_audience(audience.into());
        let names = monitors::names(&monitors);
        window.set_share_monitors(list(names.iter().map(SharedString::from).collect()));
        window.set_share_monitor(monitors::main_one(&monitors));
        let ShareLook { full_screen, can_close, can_save, lock_input } =
            self.console.settings().lesson.share;
        window.set_share_look(ShareLookView { full_screen, can_close, can_save, lock_input });
    }

    fn share_from_dialog(&self, theirs: bool, monitor: i32, look: &ShareLookView) {
        let look = ShareLook {
            full_screen: look.full_screen,
            can_close: look.can_close,
            can_save: look.can_save,
            lock_input: look.lock_input,
        };
        let monitor = monitors::picked(monitor, self.window.get_share_monitors().row_count());
        let student = self.room.borrow().chosen().first().copied();
        let shown = match student.filter(|_| theirs) {
            Some(pc) => self.show_theirs(pc, monitor, look),
            None if theirs => return self.close_sheet(),
            None => self.show_own(monitor, look),
        };
        match shown {
            Ok(()) => {
                self.close_sheet();
                self.change_settings(|settings| settings.lesson.share = look);
            }
            Err(problem) => self.window.set_problem(format!("{problem}.").into()),
        }
    }

    fn show_own(&self, monitor: MonitorChoice, look: ShareLook) -> Result<(), String> {
        let to = self.room.borrow().viewers();
        if to.is_empty() {
            return Err(NOBODY.into());
        }
        // Before the first picture is taken.
        self.keep_windows_out(true);
        let source = ShareSource::Own { open: self.around.screen.open(), monitor };
        let begun = self.console.share(source, &to, look);
        self.begun(begun)
    }

    fn show_theirs(
        &self,
        pc: PublicKey,
        monitor: MonitorChoice,
        look: ShareLook,
    ) -> Result<(), String> {
        let (to, name) = {
            let room = self.room.borrow();
            (room.others(&pc), room.label(&pc))
        };
        if to.is_empty() {
            return Err(NOBODY.into());
        }
        let begun = self.console.share(ShareSource::Student { pc, monitor, name }, &to, look);
        self.begun(begun)
    }

    fn begun(&self, begun: io::Result<()>) -> Result<(), String> {
        self.on_show.put_away.set(false);
        self.share_changed();
        begun.map_err(|error| format!("The screen can't be shown: {error}"))
    }

    /// Shows this student's screen to everyone else at once, in the way a screen was
    /// shown last, or ends that.
    pub(crate) fn toggle_share_of(
        &self,
        pc: PublicKey,
        monitor: MonitorChoice,
    ) -> Result<(), String> {
        if self.student_on_show() == Some(pc) {
            self.console.stop_sharing();
            return Ok(());
        }
        self.show_theirs(pc, monitor, self.console.settings().lesson.share)
    }

    /// Ends a screen that keeps students from working.
    pub(crate) fn stop_sharing_if_it_holds(&self) {
        if self.console.sharing().is_some_and(|sharing| sharing.look.holds_students()) {
            self.console.stop_sharing();
        }
    }

    // ---- While it is on show

    /// Lets the student who is chosen use this PC, or nobody any more.
    fn let_use(&self, on: bool) {
        let student = match self.room.borrow().chosen().as_slice() {
            [only] if on => Some(*only),
            _ => None,
        };
        self.console.share_control(student);
        // The button to take it back must be in sight.
        self.on_show.put_away.set(false);
        self.share_changed();
    }

    /// What a student does with this PC's mouse and keyboard.
    pub(crate) fn guest_input(&self, pc: PublicKey, event: InputEvent) {
        if self.on_show.guest.get() == Some(pc)
            && let Some(monitor) = self.on_show.own.get()
        {
            self.around.screen.input(event, monitor);
        }
    }

    /// Someone has joined or left, or a screen has begun or ended.
    pub(crate) fn share_changed(&self) {
        let sharing = self.console.sharing();
        let own = sharing.as_ref().and_then(|sharing| match &sharing.source {
            ShareSource::Own { monitor, .. } => Some(*monitor),
            ShareSource::Student { .. } => None,
        });
        self.on_show.student.set(sharing.as_ref().and_then(|sharing| sharing.source.student()));
        self.on_show.own.set(own);
        let guest = sharing.and_then(|sharing| sharing.control);
        let before = self.on_show.guest.replace(guest);
        if before.is_some() && before != guest {
            // Nobody else would let go of the keys that they held down.
            self.around.screen.input(InputEvent::ReleaseAll, MonitorChoice::Primary);
        }
        self.redraw();
        self.keep_share_in_place();
        self.with_look(|look| look.describe(self));
    }

    /// Keeps Roomwright out of the picture and the strip above everything else. Call
    /// it whenever a window has opened, and now and then.
    pub(crate) fn keep_share_in_place(&self) {
        let own = self.on_show.own.get();
        if own.is_some() || self.on_show.kept_out.get() {
            self.keep_windows_out(own.is_some());
        }
        if let Err(error) = self.show_strip(own.filter(|_| !self.on_show.put_away.get())) {
            tracing::error!(%error, "the strip could not be shown");
        }
    }

    fn keep_windows_out(&self, out: bool) {
        self.on_show.kept_out.set(out);
        let screen = &self.around.screen;
        screen.keep_out(self.window.window(), out);
        if let Some(look) = self.any_look_window() {
            screen.keep_out(look.window(), out);
        }
        for command_line in self.command_lines.windows() {
            screen.keep_out(command_line.window(), out);
        }
        if let Some(strip) = &*self.on_show.strip.borrow() {
            screen.keep_out(strip.window(), out);
        }
    }

    fn show_strip(&self, monitor: Option<MonitorChoice>) -> Result<(), PlatformError> {
        let mut strip = self.on_show.strip.borrow_mut();
        let Some(monitor) = monitor else {
            return strip.as_ref().map_or(Ok(()), |strip| strip.hide());
        };
        if strip.is_none() {
            *strip = Some(self.new_strip()?);
        }
        let Some(strip) = &*strip else { return Ok(()) };
        strip.set_text(self.window.get_share().short);
        strip.set_taken(self.window.get_share().taken);
        if !strip.window().is_visible() {
            strip.show()?;
        }
        self.around.screen.keep_out(strip.window(), true);
        self.around.screen.place_strip(strip, monitor);
        Ok(())
    }

    fn new_strip(&self) -> Result<ShareStrip, PlatformError> {
        let strip = self.around.screen.strip()?;
        let later = |action: fn(&Rc<App>)| {
            let mailbox = self.mailbox.clone();
            move || mailbox.post(action)
        };
        strip.on_stop(later(|app| app.console.stop_sharing()));
        strip.on_take_back(later(|app| app.let_use(false)));
        strip.on_dismiss(later(|app| {
            app.on_show.put_away.set(true);
            app.keep_share_in_place();
        }));
        // Alt+F4 could reach it, too.
        strip.window().on_close_requested(|| CloseRequestResponse::KeepWindowShown);
        Ok(strip)
    }

    /// The strip on the shared monitor, once there has been one.
    pub fn strip(&self) -> Option<ShareStrip> {
        self.on_show.strip.borrow().as_ref().map(ComponentHandle::clone_strong)
    }

    /// Fills in what is on show, who sees it, and what that means for whoever is
    /// chosen.
    pub(crate) fn show_share(&self, room: &Room) {
        let Some(sharing) = self.console.sharing() else {
            return self.window.set_share(ShareView::default());
        };
        let source = sharing.source.student();
        let words = sharing_in_words(&sharing, room);
        let chosen = room.chosen();
        let only = match chosen.as_slice() {
            [only] => Some(*only),
            _ => None,
        };
        // It has never been meant for the one whose screen it is.
        let mut meant = chosen.iter().filter(|pc| Some(**pc) != source).peekable();
        let watching = meant.peek().is_some()
            && meant.all(|pc| sharing.seats.get(pc) == Some(&Seat::Watching));
        self.window.set_share(ShareView {
            on: true,
            own: source.is_none(),
            short: words.first().map(SharedString::from).unwrap_or_default(),
            text: words.join(" · ").into(),
            taken: sharing.control.is_some(),
            holds: sharing.look.holds_students(),
            theirs: only.is_some() && only == source,
            watching,
            helping: only.is_some() && only == sharing.control,
        });
    }
}

fn others_in_words(room: &Room, others: &[PublicKey]) -> String {
    match others {
        [only] => room.label(only),
        many => format!("everyone else ({})", many.len()),
    }
}

/// Everything there is to say about a screen on show, the most important first.
fn sharing_in_words(sharing: &Sharing, room: &Room) -> Vec<String> {
    let screen = match &sharing.source {
        ShareSource::Own { .. } => "your screen".to_owned(),
        ShareSource::Student { name, .. } => format!("{name}'s screen"),
    };
    let viewers = sharing.seats.iter().map(|(pc, seat)| Viewer {
        name: room.label(pc),
        seat: *seat,
        online: room.is_online(pc),
    });
    let mut words = viewers_in_words(&screen, &viewers.collect::<Vec<_>>());
    if let Some(guest) = &sharing.control {
        words.insert(0, format!("{} can use your mouse and keyboard", room.label(guest)));
    }
    if sharing.look.lock_input {
        words.push("Their own mouse and keyboard are locked".to_owned());
    }
    words
}

/// Someone who should see the screen.
struct Viewer {
    name: String,
    seat: Seat,
    online: bool,
}

/// How many see it, and why the others don't.
fn viewers_in_words(screen: &str, viewers: &[Viewer]) -> Vec<String> {
    let names = |wanted: fn(&Viewer) -> bool| -> Vec<&str> {
        viewers.iter().filter(|viewer| wanted(viewer)).map(|viewer| viewer.name.as_str()).collect()
    };
    let watching = names(|viewer| viewer.seat == Seat::Watching);
    let coming = names(|viewer| viewer.seat == Seat::Waiting && viewer.online);
    let away = names(|viewer| viewer.seat == Seat::Waiting && !viewer.online);
    let closed = names(|viewer| viewer.seat == Seat::Closed);
    let refused = names(|viewer| viewer.seat == Seat::Refused);

    let mut words = vec![match (watching.as_slice(), viewers.len()) {
        ([], _) if !coming.is_empty() => format!("{} is on its way", capital(screen)),
        ([], _) => format!("Nobody sees {screen}"),
        ([only], 1) => format!("{only} sees {screen}"),
        ([_], all) => format!("1 of {all} students sees {screen}"),
        (many, all) if many.len() == all => format!("{all} students see {screen}"),
        (many, all) => format!("{} of {all} students see {screen}", many.len()),
    }];
    let mut say = |who: &[&str], one: &str, several: &str| match who {
        [] => {}
        [only] => words.push(format!("{only}{one}")),
        many => words.push(format!("{}{several}", many.len())),
    };
    say(&closed, " has closed it", " have closed it");
    say(&away, " isn't connected", " aren't connected");
    say(&refused, "'s PC doesn't show it", " PCs don't show it");
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewers(seats: &[(Seat, bool)]) -> Vec<Viewer> {
        let names = ["Priya", "Dev", "Wren", "Zoe"];
        let viewers = seats.iter().zip(names);
        viewers.map(|(&(seat, online), name)| Viewer { name: name.into(), seat, online }).collect()
    }

    #[test]
    fn the_bar_says_who_sees_it_and_why_the_others_do_not() {
        let say =
            |seats: &[(Seat, bool)]| viewers_in_words("your screen", &viewers(seats)).join(" · ");
        let (here, coming, away) =
            ((Seat::Watching, true), (Seat::Waiting, true), (Seat::Waiting, false));
        let (closed, refused) = ((Seat::Closed, true), (Seat::Refused, true));

        assert_eq!(say(&[coming, coming]), "Your screen is on its way");
        assert_eq!(say(&[here]), "Priya sees your screen");
        assert_eq!(say(&[here, here, here]), "3 students see your screen");
        assert_eq!(say(&[here, coming]), "1 of 2 students sees your screen");
        assert_eq!(
            say(&[here, here, closed, away]),
            "2 of 4 students see your screen · Wren has closed it · Zoe isn't connected"
        );
        assert_eq!(say(&[closed, closed]), "Nobody sees your screen · 2 have closed it");
        assert_eq!(
            say(&[here, refused]),
            "1 of 2 students sees your screen · Dev's PC doesn't show it"
        );
        assert_eq!(say(&[]), "Nobody sees your screen");
    }

    #[test]
    fn a_name_can_start_the_sentence() {
        let words = viewers_in_words("Amira Khan's screen", &viewers(&[(Seat::Waiting, true)]));
        assert_eq!(words, ["Amira Khan's screen is on its way"]);
    }
}
