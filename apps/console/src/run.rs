//! Looking after the PCs: opening things, programs, sound and power.
//!
//! Like everything for the class, it reaches whoever is chosen and connected, or
//! everyone who is shown while nobody is chosen.

use std::{
    net::{IpAddr, SocketAddr},
    rc::Rc,
    time::Duration,
};

use jiff::Timestamp;
use rw_console::OpenedThing;
use rw_proto::{
    Command, Launch, Power, PowerAction, PowerState, PublicKey, Reply, RunCommand, RunningProgram,
};
use slint::{SharedString, Timer};

use crate::{
    app::{App, list, not_done, on},
    leaving,
    lesson::{NOBODY, put_first},
    programs::ProgramList,
    room::Room,
    ui::{LeavingView, SheetKind},
    workplaces,
};

/// In the order of the dialog.
const ACTIONS: [PowerAction; 6] = [
    PowerAction::ShutDown,
    PowerAction::Restart,
    PowerAction::Sleep,
    PowerAction::Hibernate,
    PowerAction::SignOut,
    PowerAction::Lock,
];
/// How many seconds students get to save, in the order of the dialog.
const WAITS: [u16; 6] = [0, 30, 60, 120, 300, 600];
/// How long a student may think about whether to save before we look again.
const THINKING: Duration = Duration::from_secs(4);

impl App {
    pub(crate) fn connect_run(self: &Rc<Self>) {
        self.window.on_describe_opening(|what| describe_opening(&what).into());
        on!(self, on_open_for_them(what, options) => |app| app.open_for_them(&what, &options));
        on!(self, on_list_programs() => |app| app.list_programs());
        on!(self, on_programs_filtered() => |app| app.show_programs());
        on!(self, on_close_program(file, force) => |app| app.close_program(&file, force));
        on!(self, on_set_volume(percent) => |app| {
            let percent = as_percent(percent).unwrap_or(0);
            let done = |who: &str| format!("Set the sound of {who} to {percent}%");
            app.ask_audience(RunCommand::Volume(percent), done);
        });
        on!(self, on_limit_volume(percent) => |app| app.limit_volume(as_percent(percent)));
        on!(self, on_show_desktop() => |app| {
            app.ask_audience(RunCommand::ShowDesktop, |who| format!("Minimised the windows of {who}"));
        });
        on!(self, on_screensaver(on) => |app| {
            app.ask_audience(RunCommand::Screensaver(on), |who| match on {
                true => format!("Started the screensaver of {who}"),
                false => format!("Ended the screensaver of {who}"),
            });
        });
        on!(self, on_power(action, wait, force) => |app| app.power(action, wait, force));
        on!(self, on_stay_on() => |app| app.stay_on());
        on!(self, on_wake() => |app| app.wake());
    }

    /// Fills a dialog before it opens.
    pub(crate) fn run_sheet_opening(self: &Rc<Self>, kind: SheetKind) {
        let run = self.console.settings().run;
        let window = &self.window;
        match kind {
            SheetKind::Open => {
                let texts = |text: fn(&OpenedThing) -> &str| {
                    list(run.opened.iter().map(|thing| SharedString::from(text(thing))).collect())
                };
                window.set_opened_before(texts(|thing| &thing.what));
                window.set_options_before(texts(|thing| &thing.options));
            }
            SheetKind::Programs => {
                let room = self.room.borrow();
                let asked = room.audience().into_iter().map(|pc| (pc, room.label(&pc)));
                *self.programs.borrow_mut() = ProgramList::new(asked.collect());
                drop(room);
                self.list_programs();
            }
            SheetKind::Power => {
                let wait = WAITS.iter().position(|seconds| *seconds == run.countdown);
                window.set_power_wait(wait.unwrap_or(2) as i32);
            }
            _ => {}
        }
    }

    /// Asks everyone the action reaches and says how it went. `done` puts success
    /// into words, about whoever was asked.
    fn ask_audience(&self, command: RunCommand, done: impl Fn(&str) -> String) {
        self.ask_these(&self.audience(), command, done);
    }

    fn ask_these(&self, these: &[PublicKey], command: RunCommand, done: impl Fn(&str) -> String) {
        if these.is_empty() {
            return self.toast(NOBODY);
        }
        let done = done(&self.in_words(&self.room.borrow(), these));
        self.ask_each(these, &Command::Run(command), move |app, failed| {
            app.toast(&if failed.is_empty() { done } else { not_done(&failed) });
        });
    }

    // ---- Opening

    fn open_for_them(&self, what: &str, options: &str) {
        let (what, options) = (what.trim(), options.trim());
        let launch = Launch {
            what: address(what).unwrap_or_else(|| what.to_owned()),
            arguments: options.into(),
        };
        let command = RunCommand::Open(launch);
        let problem = if what.is_empty() {
            "Type what to open first."
        } else if !command.is_valid() {
            "That is too long. Make it shorter."
        } else if self.audience().is_empty() {
            NOBODY
        } else {
            ""
        };
        if !problem.is_empty() {
            return self.window.set_problem(problem.into());
        }
        self.close_sheet();
        self.ask_audience(command, |who| format!("Opened {what} for {who}"));
        // Last, because it may have to say that something is wrong.
        let thing = OpenedThing { what: what.into(), options: options.into() };
        self.change_settings(|settings| put_first(&mut settings.run.opened, thing));
    }

    // ---- Programs

    /// Asks everyone in the list what is running, for the first time or again.
    fn list_programs(self: &Rc<Self>) {
        let pcs = self.programs.borrow().pcs();
        self.look_at_programs(&pcs);
        self.show_programs();
    }

    fn look_at_programs(self: &Rc<Self>, pcs: &[PublicKey]) {
        for pc in pcs.iter().copied() {
            let answer = self.console.request(&pc, Command::Run(RunCommand::Programs));
            self.run(answer, move |app, answer| {
                let programs = match answer {
                    Ok(Reply::Programs(programs)) => Ok(sensible(programs)),
                    Ok(_) => Err("it sent something else".to_owned()),
                    Err(error) => Err(error.to_string()),
                };
                app.programs.borrow_mut().answered(pc, programs);
                app.show_programs();
            });
        }
    }

    fn show_programs(&self) {
        let programs = self.programs.borrow();
        let window = &self.window;
        window.set_programs(list(programs.rows(window.get_all_programs())));
        let (note, warns) = programs.note();
        window.set_programs_note(note.into());
        window.set_programs_warn(warns);
    }

    fn close_program(self: &Rc<Self>, file: &str, force: bool) {
        let pcs = self.programs.borrow().who_has(file);
        let command = RunCommand::Close { file: file.into(), force };
        let file = file.to_owned();
        self.gather(&pcs, &Command::Run(command), move |app, answers| {
            let results = answers.into_iter().map(|(pc, answer)| match answer {
                Ok(Reply::Closed { left, .. }) => (pc, Ok(left)),
                Ok(_) => (pc, Err("it sent something else".to_owned())),
                Err(reason) => (pc, Err(reason)),
            });
            let results: Vec<_> = results.collect();
            let is_open = |(pc, result): &(PublicKey, Result<u32, String>)| {
                matches!(result, Ok(1..)).then_some(*pc)
            };
            let still_open: Vec<PublicKey> = results.iter().filter_map(is_open).collect();
            app.programs.borrow_mut().closed(&file, results);
            app.show_programs();
            if !still_open.is_empty() {
                app.look_again_later(still_open);
            }
        });
    }

    /// The students are being asked whether to save, which takes them a moment.
    fn look_again_later(&self, pcs: Vec<PublicKey>) {
        let mailbox = self.mailbox.clone();
        Timer::single_shot(THINKING, move || {
            mailbox.post(move |app| {
                if app.window.get_sheet() == SheetKind::Programs {
                    app.look_at_programs(&pcs);
                }
            });
        });
    }

    // ---- Sound

    fn limit_volume(&self, loudest: Option<u8>) {
        for pc in self.audience() {
            self.console.set_loudest(&pc, loudest);
        }
        self.redraw();
    }

    /// How loud all of these may be, if something holds each of them back.
    pub(crate) fn loudest_of(&self, audience: &[PublicKey]) -> i32 {
        let limits: Option<Vec<u8>> = audience.iter().map(|pc| self.console.loudest(pc)).collect();
        limits.and_then(|limits| limits.into_iter().max()).map_or(-1, i32::from)
    }

    // ---- Power

    fn power(&self, action: i32, wait: i32, force: bool) {
        let action = usize::try_from(action).ok().and_then(|index| ACTIONS.get(index));
        let seconds = usize::try_from(wait).ok().and_then(|index| WAITS.get(index));
        let (Some(action), Some(seconds)) = (action.copied(), seconds.copied()) else { return };
        let mut audience = self.audience();
        if !audience.is_empty() && !matches!(action, PowerAction::SignOut | PowerAction::Lock) {
            // Nobody switches off a server on which others are working.
            let settings = self.console.settings();
            audience.retain(|pc| settings.pc(pc).is_none_or(|pc| pc.server.is_none()));
            if audience.is_empty() {
                return self.toast(workplaces::ASK_THE_SERVER);
            }
        }
        let pcs = pcs_in_words(&self.room.borrow(), &audience);
        let command = RunCommand::Power(Power { action, seconds, force });
        self.ask_these(&audience, command, |who| match action {
            _ if seconds > 0 => format!("The countdown has started for {who}"),
            PowerAction::ShutDown => format!("Shutting down {pcs}"),
            PowerAction::Restart => format!("Restarting {pcs}"),
            PowerAction::Sleep => format!("Sending {pcs} to sleep"),
            PowerAction::Hibernate => format!("Sending {pcs} into hibernation"),
            PowerAction::SignOut => format!("Signing out {who}"),
            PowerAction::Lock => format!("Locking {pcs}"),
        });
        self.change_settings(|settings| settings.run.countdown = seconds);
    }

    /// Calls off every countdown in the room, whoever is chosen.
    fn stay_on(&self) {
        let leaving = self.room.borrow().leaving(Timestamp::now());
        let pcs: Vec<PublicKey> =
            leaving.into_iter().filter(|(.., seconds)| *seconds > 0).map(|(pc, ..)| pc).collect();
        self.ask_each(&pcs, &Command::Run(RunCommand::StayOn), |app, failed| {
            app.toast(&if failed.is_empty() {
                "Called off. Everything stays as it is".into()
            } else {
                not_done(&failed)
            });
        });
    }

    /// Fills the bar above the board.
    pub(crate) fn show_leaving(&self, room: &Room, now: Timestamp) {
        let leaving = room.leaving(now);
        let named: Vec<_> = leaving
            .into_iter()
            .map(|(pc, action, seconds)| (room.name_of_pc(&pc), action, seconds))
            .collect();
        let (text, can_stop) = leaving::in_words(&named);
        self.window.set_leaving(LeavingView { text: text.into(), can_stop });
        self.window.set_asleep(room.sleepers().len() as i32);
    }

    pub(crate) fn power_changed(&self, pc: PublicKey, state: &PowerState) {
        if let PowerState::Stuck { reason, .. } = state {
            self.note_failure(pc, reason);
        }
    }

    /// Wakes whoever is chosen and off, or everyone who is shown and off.
    fn wake(&self) {
        let pcs = self.room.borrow().sleepers();
        if pcs.is_empty() {
            return;
        }
        let who = pcs_in_words(&self.room.borrow(), &pcs);
        // The made-up PCs of the practice class can't be reached through a network.
        let is_practice = self.around.open_practice.is_none();
        let targets = if is_practice { Vec::new() } else { (self.around.search_targets)() };
        let nearby: Vec<IpAddr> = targets.iter().map(SocketAddr::ip).collect();
        let console = self.console.clone();
        let asked = pcs.clone();
        let work = async move { console.wake(&asked, &nearby).await };
        self.run(work, move |app, failed| {
            let named = {
                let mut room = app.room.borrow_mut();
                let is_called = |pc: &&PublicKey| !failed.iter().any(|(other, _)| other == *pc);
                for pc in pcs.iter().filter(is_called) {
                    room.woken(pc, Timestamp::now());
                }
                let named = failed.iter().map(|(pc, reason)| (room.label(pc), reason.clone()));
                named.collect::<Vec<_>>()
            };
            app.redraw();
            app.toast(&if named.is_empty() {
                format!("Waking {who}. It can take a minute or two")
            } else {
                not_done(&named)
            });
        });
    }
}

/// "Priya's PC", "LAB-07" or "24 PCs".
pub(crate) fn pcs_in_words(room: &Room, pcs: &[PublicKey]) -> String {
    match pcs {
        [only] => room.name_of_pc(only),
        many => format!("{} PCs", many.len()),
    }
}

fn as_percent(value: i32) -> Option<u8> {
    u8::try_from(value).ok().filter(|percent| *percent <= 100)
}

/// Without programs that a PC lists with neither a name nor a file.
pub(crate) fn sensible(programs: Vec<RunningProgram>) -> Vec<RunningProgram> {
    programs.into_iter().filter(|program| !program.file.trim().is_empty()).collect()
}

/// Endings that belong to files, although some are also used by websites.
const FILES: [&str; 37] = [
    "exe", "lnk", "msc", "cpl", "bat", "cmd", "ps1", "vbs", "msi", "txt", "pdf", "rtf", "csv",
    "doc", "docx", "docm", "odt", "xls", "xlsx", "xlsm", "ods", "ppt", "pptx", "pps", "odp", "png",
    "jpg", "jpeg", "gif", "bmp", "svg", "mp3", "mp4", "wav", "avi", "zip", "html",
];

/// The whole address if someone typed a website the usual, short way.
fn address(typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.contains("://") || typed.contains(char::is_whitespace) || typed.contains('\\') {
        return None;
    }
    let host = typed.split(['/', '?', '#']).next()?;
    let (name, port) = match host.rsplit_once(':') {
        Some((name, port)) => (name, Some(port.parse::<u16>().ok()?)),
        None => (host, None),
    };
    // Devices in the school's own network rarely have a certificate.
    if name.parse::<std::net::Ipv4Addr>().is_ok() || (port.is_some() && !name.contains('.')) {
        return (!name.is_empty() && name.is_ascii()).then(|| format!("http://{typed}"));
    }
    let (front, ending) = name.rsplit_once('.')?;
    let is_site = ending.len() >= 2
        && ending.chars().all(char::is_alphabetic)
        && !front.is_empty()
        && !front.starts_with(['.', '%', '-'])
        && !FILES.contains(&ending.to_lowercase().as_str());
    is_site.then(|| format!("https://{typed}"))
}

/// What the dialog says about what is typed so far.
fn describe_opening(typed: &str) -> String {
    let typed = typed.trim();
    let is_website = typed.starts_with("http://") || typed.starts_with("https://");
    match address(typed) {
        Some(address) => format!("Opens {address} in the browser they usually use."),
        None if is_website => "Opens in the browser they usually use.".into(),
        None if typed.is_empty() => {
            "It opens in front of whatever the students are doing, and they see who opened it."
                .into()
        }
        None => {
            "Opens the way the Start menu would. A file has to be in the same place on each PC."
                .into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn websites_can_be_typed_the_short_way() {
        for (typed, whole) in [
            ("example.org", "https://example.org"),
            (" www.example.org/maps?x=1.5 ", "https://www.example.org/maps?x=1.5"),
            ("bücher.example", "https://bücher.example"),
            ("intranet:8080/timetable", "http://intranet:8080/timetable"),
            ("10.0.0.5", "http://10.0.0.5"),
            ("10.0.0.5:631/jobs", "http://10.0.0.5:631/jobs"),
            ("example.org:8443", "https://example.org:8443"),
        ] {
            assert_eq!(address(typed).as_deref(), Some(whole), "{typed}");
            assert!(describe_opening(typed).contains(whole), "{typed}");
        }
        for typed in [
            "",
            "notepad",
            "notepad.exe",
            "Plan.DOCX",
            r"C:\Lessons\rivers.pdf",
            r"%USERPROFILE%\Desktop",
            r"\\server\lessons.old",
            "https://example.org",
            "ms-settings:sound",
            "Star Hopper",
            ".gitignore",
            "3.14",
            "C:",
        ] {
            assert_eq!(address(typed), None, "{typed}");
        }
        assert!(describe_opening("https://example.org").contains("browser"));
        assert!(describe_opening("notepad").contains("Start menu"));
    }

    #[test]
    fn a_percentage_is_never_more_than_a_hundred() {
        assert_eq!([-1, 0, 100, 101, 300].map(as_percent), [None, Some(0), Some(100), None, None]);
    }
}
