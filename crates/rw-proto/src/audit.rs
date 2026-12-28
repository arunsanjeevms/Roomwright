//! What the action log says about a command.

use std::time::{Duration, Instant};

use crate::{
    Command, HelpCommand, LetterKind, LookCommand, PowerAction, RunCommand, ShareCommand,
    TalkCommand,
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
}

impl LogFilter {
    pub fn wants(&mut self, command: &Command, now: Instant) -> bool {
        match command {
            Command::Look(LookCommand::Refresh(_) | LookCommand::StopWall) => false,
            // Scrolling changes the wall all the time. Once per connection says it.
            Command::Look(LookCommand::WatchWall(_)) => !std::mem::replace(&mut self.wall, true),
            Command::Run(RunCommand::Programs) => {
                let before = self.programs.replace(now);
                before.is_none_or(|before| now.saturating_duration_since(before) > ONE_LOOK)
            }
            _ => true,
        }
    }
}

impl Command {
    /// The words a teacher sent, for the audit log. What was on a clipboard or
    /// typed with keys stays out of it: that may be anything, even a password.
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
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Launch, MonitorChoice, StreamId, WallOptions};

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
    fn the_log_says_what_was_opened_but_not_what_was_copied() {
        let launch = Launch { what: "notepad".into(), arguments: String::new() };
        let open = Command::Run(RunCommand::Open(launch));
        assert_eq!((open.audit_name(), open.audit_detail().as_str()), ("run.open", "notepad"));
        let copied = Command::Help(HelpCommand::SetClipboard("secret".into()));
        assert_eq!(copied.audit_detail(), "");
    }
}
