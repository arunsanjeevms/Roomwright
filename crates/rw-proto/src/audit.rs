//! What the action log says about a command.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crate::{
    CameraCommand, Command, EquipmentCommand, HelpCommand, LetterKind, LookCommand, PowerAction,
    Refusal, Reply, RulesCommand, RunCommand, ShareCommand, TalkCommand, TerminalCommand,
    UsageCommand, VoiceCommand,
    files::{FileCommand, first_of, summary},
    usage,
};

/// How long looking at the list of programs counts as one action. The console
/// asks for it again after closing something.
const ONE_LOOK: Duration = Duration::from_secs(60);

/// Decides which commands of one connection are logged. Some come again and again
/// without the teacher doing anything, and would only bury real actions.
#[derive(Debug, Default)]
pub struct LogFilter {
    wall: bool,
    programs: Option<Instant>,
    notes: Arc<NotesLogged>,
}

/// What the log already says about reading notes over one connection.
#[derive(Debug, Default)]
pub struct NotesLogged {
    read: AtomicBool,
    /// Kept apart, so that a failure never hides that notes were read later on.
    refused: AtomicBool,
}

/// Whether a command belongs into the log.
#[derive(Clone, Debug)]
pub enum Logged {
    Never,
    Always,
    /// Only once notes were handed over or refused, and each of these only once. The
    /// console asks every few minutes, and mostly there is nothing to hand over.
    WithNotes(Arc<NotesLogged>),
}

impl Logged {
    /// Decides it when the answer is there, or `None` if none came.
    pub fn after(&self, answer: Option<Result<&Reply, &Refusal>>) -> bool {
        match (self, answer) {
            (Self::Never, _) | (Self::WithNotes(_), None) => false,
            (Self::Always, _) => true,
            (Self::WithNotes(_), Some(Ok(Reply::Usage(page)))) if page.notes.is_empty() => false,
            (Self::WithNotes(before), Some(Ok(_))) => !before.read.swap(true, Ordering::Relaxed),
            (Self::WithNotes(before), Some(Err(_))) => {
                !before.refused.swap(true, Ordering::Relaxed)
            }
        }
    }
}

impl LogFilter {
    pub fn sort(&mut self, command: &Command, now: Instant) -> Logged {
        match command {
            Command::Usage(UsageCommand::Read { .. }) => Logged::WithNotes(Arc::clone(&self.notes)),
            command if self.wants(command, now) => Logged::Always,
            _ => Logged::Never,
        }
    }

    fn wants(&mut self, command: &Command, now: Instant) -> bool {
        match command {
            Command::Look(LookCommand::Refresh(_) | LookCommand::StopWall) => false,
            // Scrolling changes the wall all the time. Once per connection says it.
            Command::Look(LookCommand::WatchWall(_)) => !std::mem::replace(&mut self.wall, true),
            Command::Run(RunCommand::Programs) => {
                let before = self.programs.replace(now);
                before.is_none_or(|before| now.saturating_duration_since(before) > ONE_LOOK)
            }
            // Each of these names the files, and the many others belong to one.
            Command::Files(files) => matches!(
                files,
                FileCommand::Deliver(_)
                    | FileCommand::Find(_)
                    | FileCommand::Take { .. }
                    | FileCommand::Delete { .. }
            ),
            // What is typed is never logged: it may be a password.
            Command::Terminal(terminal) => {
                matches!(terminal, TerminalCommand::Open { .. } | TerminalCommand::Close(_))
            }
            // It looks by itself all the time.
            Command::Equipment(EquipmentCommand::Look) => false,
            _ => true,
        }
    }
}

impl Command {
    /// The words a teacher sent or the files it is about, for the audit log. What was
    /// on a clipboard or typed with keys stays out of it: that may be anything, even
    /// a password.
    pub fn audit_detail(&self) -> String {
        const LONGEST: usize = 200;
        let words = match self {
            Command::Help(HelpCommand::Hold(hold)) => hold.eyes_up.clone(),
            Command::Talk(TalkCommand::Send(letter)) => Some(letter.text.clone()),
            Command::Run(RunCommand::Open(launch)) => {
                Some(format!("{} {}", launch.what, launch.arguments))
            }
            Command::Run(RunCommand::Close { file, .. }) => Some(file.clone()),
            Command::Run(RunCommand::Volume(percent) | RunCommand::LimitVolume(Some(percent))) => {
                Some(format!("{percent}%"))
            }
            Command::Files(FileCommand::Deliver(delivery)) => {
                let (items, files) = (delivery.items as usize, delivery.files as usize);
                Some(format!("{} ({})", summary(&delivery.name, items, files), delivery.to))
            }
            Command::Files(FileCommand::Find(search)) if search.names.is_empty() => {
                Some(format!("everything ({})", search.at))
            }
            Command::Files(FileCommand::Find(search)) => {
                Some(format!("{} ({})", search.names.join("; "), search.at))
            }
            Command::Files(
                FileCommand::Take { from, files, .. } | FileCommand::Delete { from, files },
            ) => files.first().map(|first| format!("{} ({from})", first_of(first, files.len()))),
            Command::Terminal(TerminalCommand::Open { shell, .. }) => Some(shell.label().into()),
            Command::Rules(RulesCommand::Use(rules) | RulesCommand::Update(rules)) => {
                Some(rules.set.name.clone())
            }
            Command::Rules(RulesCommand::MoreTime(minutes)) => Some(format!("{minutes} minutes")),
            Command::Usage(UsageCommand::Configure(settings)) => Some(usage::in_words(settings)),
            Command::Equipment(equipment) => equipment.in_words(),
            _ => None,
        };
        let words = words.unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
        if words.chars().count() <= LONGEST {
            return words;
        }
        words.chars().take(LONGEST).chain(['…']).collect()
    }

    /// A short, stable name for the audit log.
    pub fn audit_name(&self) -> &'static str {
        match self {
            Command::Look(look) => match look {
                LookCommand::WatchWall(_) => "look.wall.start",
                LookCommand::StopWall => "look.wall.stop",
                LookCommand::OpenView(view) if view.for_class => "share.student-screen",
                LookCommand::OpenView(_) => "look.view.open",
                LookCommand::CloseView(_) => "look.view.close",
                LookCommand::Refresh(_) => "look.refresh",
                LookCommand::Snapshot(_) => "look.snapshot",
                LookCommand::Record(_) => "look.record.start",
                LookCommand::StopRecording => "look.record.stop",
            },
            Command::Help(help) => match help {
                HelpCommand::TakeControl(_) => "help.control.start",
                HelpCommand::EndControl => "help.control.end",
                HelpCommand::Hold(hold) => match (hold.lock_input, hold.eyes_up.is_some()) {
                    (_, true) => "help.eyes-up",
                    (true, false) => "help.lock",
                    (false, false) => "help.release",
                },
                HelpCommand::SetClipboard(_) => "help.clipboard.set",
                HelpCommand::GetClipboard => "help.clipboard.get",
                HelpCommand::PressKeys(_) => "help.keys",
            },
            Command::Talk(talk) => match talk {
                TalkCommand::Send(letter) => match letter.kind {
                    LetterKind::Message { .. } => "talk.message",
                    LetterKind::Question { .. } => "talk.question",
                },
                TalkCommand::Withdraw(_) => "talk.withdraw",
                TalkCommand::LowerHand => "talk.lower-hand",
            },
            Command::Share(share) => match share {
                ShareCommand::Show(_) => "share.show",
                ShareCommand::Stop => "share.stop",
            },
            Command::Run(run) => match run {
                RunCommand::Power(power) => match power.action {
                    PowerAction::ShutDown => "run.shut-down",
                    PowerAction::Restart => "run.restart",
                    PowerAction::Sleep => "run.sleep",
                    PowerAction::Hibernate => "run.hibernate",
                    PowerAction::SignOut => "run.sign-out",
                    PowerAction::Lock => "run.lock",
                },
                RunCommand::StayOn => "run.stay-on",
                RunCommand::Open(_) => "run.open",
                RunCommand::Programs => "run.programs",
                RunCommand::Close { force: false, .. } => "run.close",
                RunCommand::Close { force: true, .. } => "run.close.force",
                RunCommand::Volume(_) => "run.volume",
                RunCommand::LimitVolume(Some(_)) => "run.volume.limit",
                RunCommand::LimitVolume(None) => "run.volume.free",
                RunCommand::ShowDesktop => "run.desktop",
                RunCommand::Screensaver(true) => "run.screensaver.start",
                RunCommand::Screensaver(false) => "run.screensaver.stop",
            },
            Command::Files(files) => match files {
                FileCommand::Deliver(_) => "files.send",
                FileCommand::MakeFolder { .. } => "files.send.folder",
                FileCommand::Put { .. } => "files.send.file",
                FileCommand::Offer { .. } => "files.send.start",
                FileCommand::Part { .. } => "files.send.part",
                FileCommand::Finish { .. } => "files.send.finish",
                FileCommand::Complete(_) => "files.complete",
                FileCommand::Abandon(_) => "files.abandon",
                FileCommand::Find(_) => "files.find",
                FileCommand::FindMore(_) => "files.find.more",
                FileCommand::Take { .. } => "files.collect",
                FileCommand::Read { .. } => "files.collect.part",
                FileCommand::Delete { .. } => "files.delete",
            },
            Command::Terminal(terminal) => match terminal {
                TerminalCommand::Open { .. } => "terminal.open",
                TerminalCommand::Type { .. } => "terminal.type",
                TerminalCommand::Resize { .. } => "terminal.resize",
                TerminalCommand::Seen { .. } => "terminal.seen",
                TerminalCommand::Close(_) => "terminal.close",
            },
            Command::Rules(rules) => match rules {
                RulesCommand::Use(_) => "rules.use",
                RulesCommand::Update(_) => "rules.update",
                RulesCommand::TakeAway => "rules.take-away",
                RulesCommand::Pause(true) => "rules.pause",
                RulesCommand::Pause(false) => "rules.resume",
                RulesCommand::MoreTime(_) => "rules.more-time",
            },
            Command::Usage(usage) => match usage {
                UsageCommand::Configure(_) => "usage.configure",
                UsageCommand::Read { .. } => "usage.read",
                UsageCommand::Forget => "usage.forget",
            },
            Command::Equipment(equipment) => match equipment {
                EquipmentCommand::Look => "equipment.look",
                EquipmentCommand::Add(_) => "equipment.add",
                EquipmentCommand::Remove(_) => "equipment.remove",
                EquipmentCommand::AsItIs => "equipment.as-it-is",
            },
            Command::System => "system.report",
            Command::Voice(voice) => match voice {
                VoiceCommand::Speak(_) => "voice.speak",
                VoiceCommand::Call(_) => "voice.call",
                VoiceCommand::Record { on: true, .. } => "voice.record.start",
                VoiceCommand::Record { on: false, .. } => "voice.record.stop",
                VoiceCommand::End(_) => "voice.end",
            },
            Command::Camera(CameraCommand::Ask(_)) => "camera.ask",
            Command::Camera(CameraCommand::End(_)) => "camera.end",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Launch, MonitorChoice, Shell, StreamId, TerminalId, TerminalSize, TransferId, UsageNote,
        UsagePage, Used, WallOptions,
        files::{Afterwards, Delivery, FileStamp, Folder, IfThere, Location, Search},
    };

    #[test]
    fn what_comes_again_and_again_is_logged_once() {
        let wall = WallOptions {
            stream: StreamId(1),
            monitor: MonitorChoice::Primary,
            interval_ms: 1000,
            max_width: 320,
            max_height: 200,
            quality: 70,
        };
        let (watch, stop) = (LookCommand::WatchWall(wall), LookCommand::StopWall);
        let (watch, stop) = (Command::Look(watch), Command::Look(stop));
        let now = Instant::now();
        let mut filter = LogFilter::default();
        assert!(filter.wants(&watch, now));
        assert!(!filter.wants(&stop, now) && !filter.wants(&watch, now));

        let programs = Command::Run(RunCommand::Programs);
        assert!(filter.wants(&programs, now));
        // Looking on and on is still the same look.
        assert!(!filter.wants(&programs, now + Duration::from_secs(50)));
        assert!(!filter.wants(&programs, now + Duration::from_secs(100)));
        assert!(filter.wants(&programs, now + Duration::from_secs(300)));

        let desktop = Command::Run(RunCommand::ShowDesktop);
        assert!(filter.wants(&desktop, now) && filter.wants(&desktop, now));
    }

    #[test]
    fn reading_notes_is_logged_when_some_are_handed_over() {
        let (now, mut filter) = (Instant::now(), LogFilter::default());
        let mut read =
            || filter.sort(&Command::Usage(UsageCommand::Read { log: 1, after: 0 }), now);
        let used = Used::Pc { arrived: true, active: 0 };
        let note = UsageNote { user: "amira".into(), began: 1, ended: 2, used };
        let page = |notes| Reply::Usage(UsagePage { log: 1, last: 1, notes, has_more: false });
        let (nothing, some) = (page(Vec::new()), page(vec![note]));
        let refusal = Refusal::NeedsRole(crate::Role::Teacher);

        assert!(!read().after(Some(Ok(&nothing))) && !read().after(None));
        assert!(read().after(Some(Err(&refusal))) && !read().after(Some(Err(&refusal))));
        // Neither of these hides that notes were read in the end.
        assert!(read().after(Some(Ok(&some))));
        assert!(!read().after(Some(Ok(&some))) && !read().after(Some(Ok(&nothing))));

        let desktop = Command::Run(RunCommand::ShowDesktop);
        assert!(filter.sort(&desktop, now).after(None));
        let look = Command::Look(LookCommand::StopWall);
        assert!(!filter.sort(&look, now).after(Some(Ok(&Reply::Done))));
    }

    #[test]
    fn the_log_says_what_was_opened_but_not_what_was_copied() {
        let launch = Launch { what: "notepad".into(), arguments: String::new() };
        let open = Command::Run(RunCommand::Open(launch));
        assert_eq!((open.audit_name(), open.audit_detail().as_str()), ("run.open", "notepad"));
        let copied = Command::Help(HelpCommand::SetClipboard("secret".into()));
        assert_eq!(copied.audit_detail(), "");
    }

    #[test]
    fn a_command_line_is_logged_but_not_what_is_typed() {
        let (id, size) = (TerminalId(1), TerminalSize::new(80, 25));
        let open = TerminalCommand::Open { id, shell: Shell::PowerShell, size };
        let open = Command::Terminal(open);
        assert_eq!(open.audit_name(), "terminal.open");
        assert_eq!(open.audit_detail(), "PowerShell");
        let typed = Command::Terminal(TerminalCommand::Type { id, keys: "secret".into() });
        assert_eq!(typed.audit_detail(), "");
        let seen = Command::Terminal(TerminalCommand::Seen { id, pieces: 1 });
        let close = Command::Terminal(TerminalCommand::Close(id));
        let (now, mut filter) = (Instant::now(), LogFilter::default());
        let logged = [&open, &typed, &seen, &close].map(|command| filter.wants(command, now));
        assert_eq!(logged, [true, false, false, true]);
    }

    #[test]
    fn whatever_happens_to_files_is_logged_with_their_names() {
        let id = TransferId(5);
        let at = Location { folder: Folder::Documents, below: "Homework".into() };
        let files = vec!["Plan.docx".to_owned(), "Notes.txt".to_owned(), "Map.png".to_owned()];
        let search = |names: Vec<String>| {
            FileCommand::Find(Search { id, at: at.clone(), names, deep: true })
        };
        let delivery = Delivery {
            id,
            to: at.clone(),
            if_there: IfThere::KeepBoth,
            then: Afterwards::Nothing,
            name: "Project".into(),
            items: 1,
            files: 12,
            bytes: 12,
        };
        let logged = [
            (
                FileCommand::Deliver(delivery),
                "files.send",
                r"Project, 12 files (Documents\Homework)",
            ),
            (
                search(vec!["*.docx".into(), "rain".into()]),
                "files.find",
                r"*.docx; rain (Documents\Homework)",
            ),
            (search(vec![]), "files.find", r"everything (Documents\Homework)"),
            (
                FileCommand::Take { id, from: at.clone(), files: files.clone() },
                "files.collect",
                r"Plan.docx and 2 more (Documents\Homework)",
            ),
            (
                FileCommand::Delete { from: at.clone(), files },
                "files.delete",
                r"Plan.docx and 2 more (Documents\Homework)",
            ),
        ];
        let (now, mut filter) = (Instant::now(), LogFilter::default());
        for (command, name, detail) in logged {
            let command = Command::Files(command);
            assert!(filter.wants(&command, now));
            assert_eq!((command.audit_name(), command.audit_detail().as_str()), (name, detail));
        }
        let stamp = FileStamp { size: 3, modified: 0 };
        let read = Command::Files(FileCommand::Read { id, file: 0, offset: 0, stamp });
        assert!(!filter.wants(&read, now));
    }
}
