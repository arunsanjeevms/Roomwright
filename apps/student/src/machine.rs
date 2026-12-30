//! The PC as a whole, in the hands of the service: switching it off, and whatever
//! rules change about Windows for everyone who uses it.

use std::{
    fmt::Display,
    net::Ipv4Addr,
    path::Path,
    sync::{Mutex, PoisonError},
};

use jiff::Timestamp;
use rw_proto::{HardwareAddress, PowerAction, SystemReport};
use rw_store::SettingsFile;
use rw_student::{Inventory, Machine, MachineRules, ProcessCost};
use rw_win::{
    WinError,
    accounts::{self, AwayAccount},
    hardware,
    internet::{self, Cut},
    network,
    policies::{Journal, Place, Wanted},
    power,
    registry::Root,
    report, services, session,
    usage::{Cost, CostWatcher},
};
use serde::{Deserialize, Serialize};

use crate::workplaces;

/// Holds what is different about Windows, beside the rules.
const FILE: &str = "windows.toml";

/// Where browsers made from Chromium read what the owner of the PC wants. Vivaldi and
/// the others that aren't here still have the agent, which closes blocked pages.
const CHROMIUM_BROWSERS: [&str; 5] = [
    r"SOFTWARE\Policies\Microsoft\Edge",
    r"SOFTWARE\Policies\Google\Chrome",
    r"SOFTWARE\Policies\Chromium",
    r"SOFTWARE\Policies\BraveSoftware\Brave",
    r"SOFTWARE\Policies\Vivaldi",
];
const FIREFOX: &str = r"SOFTWARE\Policies\Mozilla\Firefox\WebsiteFilter";
const REMOVABLE: &str = r"SOFTWARE\Policies\Microsoft\Windows\RemovableStorageDevices";
/// Sticks and disks, and what phones and cameras show themselves as.
const USB: [&str; 3] = [
    "{53f5630d-b6bf-11d0-94f2-00a0c91efb8b}",
    "{6AC27878-A6FA-4155-BA85-F98F491D4F33}",
    "{F33FDC04-D1AC-4E8E-9A30-19BBD4B108AE}",
];
const OPTICAL: [&str; 1] = ["{53f56308-b6bf-11d0-94f2-00a0c91efb8b}"];
/// Under both the PC and each account.
const SYSTEM: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\System";
const EXPLORER: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";

/// What is different about Windows because of rules. It is written down before
/// anything changes, so that it can also be taken back after a power cut.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Changed {
    /// Services that would be running otherwise, in the order in which they start.
    stopped: Vec<String>,
    settings: Journal,
}

/// Whose own settings follow the rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose {
    /// Those of whoever is signed in. Only a service can find out.
    SignedInUser,
    /// The same for a server, where others work over Remote Desktop.
    AtThePc,
    /// Those of one of these others, and nobody else's.
    Session(u32),
    /// Those of the person who started this program.
    ThisUser,
}

impl Whose {
    /// Where that person is right now.
    pub(crate) fn session(self) -> Option<u32> {
        match self {
            Self::SignedInUser => session::in_use(),
            Self::AtThePc => session::at_the_pc(),
            Self::Session(session) => session::is_active(session).then_some(session),
            Self::ThisUser => None,
        }
    }

    fn account(self) -> Option<String> {
        let account = match self {
            Self::ThisUser => accounts::own_account(),
            _ => self.session().and_then(session::user_of)?.account(),
        };
        account.inspect_err(|error| tracing::warn!(%error, "nobody's own settings change")).ok()
    }
}

pub struct RealMachine {
    whose: Whose,
    file: SettingsFile<Changed>,
    state: Mutex<State>,
    costs: Mutex<CostWatcher>,
}

#[derive(Default)]
struct State {
    /// `None` until it has been read.
    changed: Option<Changed>,
    /// While the internet is off, and which networks are still within reach then.
    cut: Option<(Vec<(Ipv4Addr, u8)>, Cut)>,
}

fn in_words(error: impl Display) -> String {
    tracing::warn!(%error, "Windows refused");
    error.to_string()
}

impl RealMachine {
    /// Keeps what it has changed in this folder.
    pub fn new(folder: &Path, whose: Whose) -> Self {
        let file = SettingsFile::new(folder.join(FILE));
        Self { whose, file, state: Mutex::default(), costs: Mutex::default() }
    }

    /// Whether this is only one of several places on a server.
    fn is_shared(&self) -> bool {
        matches!(self.whose, Whose::Session(_))
    }
}

impl State {
    /// What has been changed earlier. Without knowing that, nothing may be changed now.
    fn changed(&mut self, file: &SettingsFile<Changed>) -> Result<&mut Changed, String> {
        if self.changed.is_none() {
            let loaded = file.load().map_err(|error| {
                in_words(format!("What was changed about Windows before can't be read: {error}"))
            })?;
            self.changed = Some(loaded.value);
        }
        Ok(self.changed.get_or_insert_default())
    }

    fn internet(&mut self, block: bool) -> Result<(), String> {
        if !block {
            self.cut = None;
            return Ok(());
        }
        let networks = internet::within_reach(&network::local_addresses().map_err(in_words)?);
        if self.cut.as_ref().is_some_and(|(before, _)| *before == networks) {
            return Ok(());
        }
        // Windows doesn't take the new one as long as the old one is there.
        self.cut = None;
        let own = std::env::current_exe().map_err(in_words)?;
        self.cut = Some((networks.clone(), Cut::start(&networks, &own).map_err(in_words)?));
        Ok(())
    }
}

impl Changed {
    fn bring_in_line(&mut self, wanted: &[Wanted], file: &SettingsFile<Self>) -> Vec<String> {
        let stopped = self.stopped.clone();
        let save = |settings: &Journal| {
            file.save(&Self { stopped: stopped.clone(), settings: settings.clone() })
        };
        self.settings.bring_in_line(wanted, save)
    }

    fn printing(&mut self, block: bool, file: &SettingsFile<Self>) -> Result<(), String> {
        let before = self.stopped.len();
        let result = if block { self.stop_printing() } else { self.start_again() };
        if self.stopped.len() != before {
            // After a restart Windows starts them by itself, whatever is written here.
            file.save(self).map_err(in_words)?;
        }
        result.map_err(|error| in_words(format!("Printing can't be changed: {error}")))
    }

    fn stop_printing(&mut self) -> Result<(), WinError> {
        if services::is_running(services::PRINTING)? {
            for name in services::stop(services::PRINTING)? {
                if !self.stopped.contains(&name) {
                    self.stopped.push(name);
                }
            }
        }
        Ok(())
    }

    fn start_again(&mut self) -> Result<(), WinError> {
        while let Some(name) = self.stopped.first() {
            services::start(name)?;
            self.stopped.remove(0);
        }
        Ok(())
    }
}

impl Machine for RealMachine {
    fn can(&self, action: PowerAction) -> Result<(), String> {
        if self.is_shared() && !matches!(action, PowerAction::SignOut | PowerAction::Lock) {
            return Err("others may be working on the same server. Use the server's own desk \
                        for that"
                .into());
        }
        let abilities = || power::abilities().map_err(in_words);
        let missing = match action {
            PowerAction::Sleep if !abilities()?.sleep => power::PowerError::CantSleep,
            PowerAction::Hibernate if !abilities()?.hibernate => power::PowerError::CantHibernate,
            _ => return Ok(()),
        };
        Err(missing.to_string())
    }

    fn power(&self, action: PowerAction, force: bool) -> Result<(), String> {
        self.can(action)?;
        tracing::info!(?action, force, "leaving");
        match action {
            PowerAction::ShutDown => power::shut_down(false, force),
            PowerAction::Restart => power::shut_down(true, force),
            PowerAction::Sleep => power::rest(false),
            PowerAction::Hibernate => power::rest(true),
            PowerAction::SignOut | PowerAction::Lock => {
                return Err("only the user's own session can do this".into());
            }
        }
        .map_err(in_words)
    }

    fn cards(&self) -> Vec<HardwareAddress> {
        if self.is_shared() {
            return Vec::new();
        }
        let mut cards: Vec<_> = match network::local_addresses() {
            Ok(found) => found.into_iter().filter_map(|card| card.hardware).collect(),
            Err(error) => {
                tracing::warn!(%error, "the network cards can't be read");
                Vec::new()
            }
        };
        cards.sort_unstable();
        cards.dedup();
        cards.into_iter().map(HardwareAddress).collect()
    }

    fn enforce(&self, rules: &MachineRules) -> Vec<String> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut problems = Vec::new();
        let account = self.whose.account();
        let wanted = match (self.is_shared(), account.as_deref()) {
            (true, Some(account)) => settings_for_one(rules, account),
            (true, None) => Vec::new(),
            (false, account) => settings(rules, account),
        };
        match state.changed(&self.file) {
            Ok(changed) => {
                problems.extend(changed.bring_in_line(&wanted, &self.file));
                if !self.is_shared() {
                    let block = rules.devices.block_printing;
                    problems.extend(changed.printing(block, &self.file).err());
                }
            }
            Err(problem) => problems.push(problem),
        }
        if self.is_shared() {
            problems.extend(only_for_everybody(rules));
        } else {
            problems.extend(state.internet(rules.block_internet).err());
        }
        problems
    }

    fn processes(&self) -> Vec<ProcessCost> {
        let mut costs = self.costs.lock().unwrap_or_else(PoisonError::into_inner);
        let describe = |cost: Cost| ProcessCost {
            process: cost.process,
            started: Timestamp::try_from(cost.started).unwrap_or(Timestamp::UNIX_EPOCH),
            name: cost.name,
            file: cost.file,
            processor: cost.usage.processor,
            memory: cost.usage.memory,
        };
        let mut all = costs.look().map_err(in_words).unwrap_or_default();
        if let Whose::Session(own) = self.whose {
            all.retain(|cost| session::of_process(cost.process) == Some(own));
        }
        all.into_iter().map(describe).collect()
    }

    fn equipment(&self) -> Inventory {
        if self.is_shared() {
            return Inventory::default();
        }
        let (parts, unread) = hardware::list();
        Inventory { parts, unread }
    }

    fn report(&self) -> SystemReport {
        report::read()
    }
}

/// How these rules look in the registry. Without an account, nobody's own settings
/// are among them.
fn settings(rules: &MachineRules, account: Option<&str>) -> Vec<Wanted> {
    let mut wanted = policies(rules, &|path| Place::new(Root::Machine, path));
    if rules.screen.no_switch_user {
        let system = Place::new(Root::Machine, SYSTEM);
        wanted.push(Wanted::number(&system, "HideFastUserSwitching", 1));
    }
    wanted.extend(account.into_iter().flat_map(|account| own_settings(rules, account)));
    wanted
}

/// The same where others mustn't notice. Windows and browsers also look for their
/// policies among the settings of an account, and its owner can't change those.
fn settings_for_one(rules: &MachineRules, account: &str) -> Vec<Wanted> {
    let own = |path: String| Place::new(Root::Users, format!(r"{account}\{path}"));
    let mut wanted = policies(rules, &own);
    wanted.extend(own_settings(rules, account));
    wanted
}

/// What browsers and drives have to know, for the whole PC or for one account.
fn policies(rules: &MachineRules, place: &dyn Fn(String) -> Place) -> Vec<Wanted> {
    let MachineRules { devices, browsers, .. } = rules;
    // Browsers only notice changes in keys that were there when they started.
    let mut wanted: Vec<_> =
        CHROMIUM_BROWSERS.iter().map(|browser| Wanted::Key(place((*browser).to_owned()))).collect();
    if let Some(lists) = browsers {
        let list = |path: String, entries: &Vec<String>| {
            let place = place(path);
            (!entries.is_empty()).then(|| Wanted::List { place, entries: entries.clone() })
        };
        for browser in CHROMIUM_BROWSERS {
            wanted.extend(list(format!(r"{browser}\URLBlocklist"), &lists.block));
            wanted.extend(list(format!(r"{browser}\URLAllowlist"), &lists.allow));
        }
        let lists = lists.for_firefox();
        wanted.extend(list(format!(r"{FIREFOX}\Block"), &lists.block));
        wanted.extend(list(format!(r"{FIREFOX}\Exceptions"), &lists.allow));
    }

    let usb = USB.iter().filter(|_| devices.block_usb_storage);
    let optical = OPTICAL.iter().filter(|_| devices.block_optical);
    for kind in usb.chain(optical) {
        let place = place(format!(r"{REMOVABLE}\{kind}"));
        let denied = ["Deny_Read", "Deny_Write", "Deny_Execute"];
        wanted.extend(denied.map(|deny| Wanted::number(&place, deny, 1)));
    }
    wanted
}

/// What can't be done for one person alone.
fn only_for_everybody(rules: &MachineRules) -> Vec<String> {
    let all = [(rules.devices.block_printing, "printing"), (rules.block_internet, "the internet")];
    let asked = all.into_iter().filter(|(is_asked, _)| *is_asked);
    asked
        .map(|(_, what)| format!("On a server, {what} can only be switched off for everybody"))
        .collect()
}

fn own_settings(rules: &MachineRules, account: &str) -> Vec<Wanted> {
    let MachineRules { devices, screen, .. } = rules;
    let system = Place::new(Root::Users, format!(r"{account}\{SYSTEM}"));
    let explorer = Place::new(Root::Users, format!(r"{account}\{EXPLORER}"));
    let all = [
        (devices.block_task_manager, &system, "DisableTaskMgr"),
        (screen.no_lock, &system, "DisableLockWorkstation"),
        (screen.no_password_change, &system, "DisableChangePassword"),
        (screen.no_sign_out, &explorer, "NoLogoff"),
    ];
    let wanted = all.into_iter().filter(|(is_wanted, ..)| *is_wanted);
    wanted.map(|(_, place, name)| Wanted::number(place, name, 1)).collect()
}

/// Leaves Windows as it was before any rules, for all who have an account here. The
/// service must not be running. Returns what didn't work.
pub fn undo(folder: &Path) -> Vec<String> {
    let mut problems = undo_one(folder);
    for workplace in workplaces::folders(folder) {
        problems.extend(undo_one(&workplace));
    }
    problems
}

fn undo_one(folder: &Path) -> Vec<String> {
    let file = SettingsFile::new(folder.join(FILE));
    let mut state = State::default();
    let changed = match state.changed(&file) {
        Ok(changed) => changed,
        Err(problem) => return vec![problem],
    };
    let mut problems = Vec::new();
    // Held until everything has been put back.
    let mut open = Vec::new();
    for account in changed.settings.away() {
        match AwayAccount::load(&account) {
            Ok(Some(settings)) => open.push(settings),
            // It has gone, and its settings with it.
            Ok(None) => changed.settings.forget(&account),
            Err(error) => problems.push(in_words(error)),
        }
    }
    problems.extend(changed.bring_in_line(&[], &file));
    problems.extend(changed.printing(false, &file).err());
    problems
}

#[cfg(test)]
mod tests {
    use rw_policy::{
        ruleset::{DeviceRules, ScreenRules},
        sites::BrowserLists,
    };

    use super::*;

    /// Such as `Machine\SOFTWARE\...\Name = 1`, without what doesn't matter here.
    fn in_short(wanted: &[Wanted]) -> Vec<String> {
        let short = |place: &Place| format!(r"{:?}\{}", place.root, place.path);
        wanted
            .iter()
            .filter_map(|want| match want {
                Wanted::Key(_) => None,
                Wanted::Value { place, name, value } => {
                    Some(format!(r"{}\{name} = {value:?}", short(place)))
                }
                Wanted::List { place, entries } => {
                    Some(format!("{}: {}", short(place), entries.join(", ")))
                }
            })
            .collect()
    }

    #[test]
    fn without_rules_nothing_but_empty_keys_is_wanted() {
        let wanted = settings(&MachineRules::default(), Some("S-1-5-21-1"));
        assert_eq!(wanted.len(), CHROMIUM_BROWSERS.len());
        assert!(wanted.iter().all(|want| matches!(want, Wanted::Key(_))), "{wanted:?}");
    }

    #[test]
    fn each_browser_gets_its_lists() {
        let (block, allow) = (vec!["*".to_owned()], vec!["rivers.example".to_owned()]);
        let browsers = Some(BrowserLists { block, allow, dropped: 0 });
        let wanted = in_short(&settings(&MachineRules { browsers, ..Default::default() }, None));
        assert_eq!(wanted.len(), 2 * CHROMIUM_BROWSERS.len() + 2);
        for expected in [
            r"Machine\SOFTWARE\Policies\Microsoft\Edge\URLBlocklist: *",
            r"Machine\SOFTWARE\Policies\Google\Chrome\URLAllowlist: rivers.example",
            r"Machine\SOFTWARE\Policies\Mozilla\Firefox\WebsiteFilter\Block: <all_urls>",
            r"Machine\SOFTWARE\Policies\Mozilla\Firefox\WebsiteFilter\Exceptions: *://*.rivers.example/*",
        ] {
            assert!(wanted.iter().any(|entry| entry == expected), "{expected} in {wanted:#?}");
        }
        // There is nothing to allow, so nothing is said about it.
        let browsers = Some(BrowserLists { block: vec!["a.test".into()], ..Default::default() });
        let wanted = in_short(&settings(&MachineRules { browsers, ..Default::default() }, None));
        assert!(!wanted.iter().any(|entry| entry.contains("llowlist")), "{wanted:#?}");
    }

    #[test]
    fn drives_are_closed_by_their_kind() {
        let closed = |devices: DeviceRules| {
            in_short(&settings(&MachineRules { devices, ..Default::default() }, None))
        };
        let usb = closed(DeviceRules { block_usb_storage: true, ..Default::default() });
        assert_eq!(usb.len(), 9);
        let optical = closed(DeviceRules { block_optical: true, ..Default::default() });
        assert_eq!(optical.len(), 3);
        assert_eq!(
            optical[0],
            format!(r"Machine\{REMOVABLE}\{}\Deny_Read = Number(1)", OPTICAL[0])
        );
        assert!(usb.iter().all(|entry| !optical.contains(entry)));
        // That is no matter of the registry.
        assert!(closed(DeviceRules { block_printing: true, ..Default::default() }).is_empty());
    }

    #[test]
    fn whoever_is_signed_in_has_settings_of_their_own() {
        let devices = DeviceRules { block_task_manager: true, ..Default::default() };
        let screen = ScreenRules {
            no_lock: true,
            no_password_change: true,
            no_sign_out: true,
            no_switch_user: true,
        };
        let rules = MachineRules { devices, screen, ..Default::default() };
        let for_everyone = format!(r"Machine\{SYSTEM}\HideFastUserSwitching = Number(1)");
        assert_eq!(in_short(&settings(&rules, None)), std::slice::from_ref(&for_everyone));
        let own = |path: &str, name: &str| format!(r"Users\S-1-5-21-1\{path}\{name} = Number(1)");
        let wanted = in_short(&settings(&rules, Some("S-1-5-21-1")));
        assert_eq!(
            wanted,
            [
                for_everyone,
                own(SYSTEM, "DisableTaskMgr"),
                own(SYSTEM, "DisableLockWorkstation"),
                own(SYSTEM, "DisableChangePassword"),
                own(EXPLORER, "NoLogoff"),
            ],
        );
    }

    #[test]
    fn rules_for_one_person_on_a_server_touch_nobody_else() {
        let (block, allow) = (vec!["*".to_owned()], vec!["rivers.example".to_owned()]);
        let rules = MachineRules {
            browsers: Some(BrowserLists { block, allow, dropped: 0 }),
            block_internet: true,
            devices: DeviceRules {
                block_usb_storage: true,
                block_optical: true,
                block_printing: true,
                block_task_manager: true,
            },
            screen: ScreenRules { no_switch_user: true, ..Default::default() },
        };
        let wanted = in_short(&settings_for_one(&rules, "S-1-5-21-1"));
        assert!(wanted.iter().all(|entry| entry.starts_with(r"Users\S-1-5-21-1\")), "{wanted:#?}");
        let edge = r"Users\S-1-5-21-1\SOFTWARE\Policies\Microsoft\Edge\URLBlocklist: *";
        assert!(wanted.iter().any(|entry| entry == edge), "{wanted:#?}");
        // The same as for a whole PC, but for the choice to switch users.
        let for_all = in_short(&settings(&rules, Some("S-1-5-21-1")));
        assert_eq!(wanted.len() + 1, for_all.len());
        assert_eq!(only_for_everybody(&rules).len(), 2);
        assert!(only_for_everybody(&MachineRules::default()).is_empty());
    }

    #[test]
    fn nobody_switches_a_server_off_from_their_own_place() {
        let folder = tempfile::tempdir().unwrap();
        // Nobody has this session.
        let place = RealMachine::new(folder.path(), Whose::Session(u32::MAX - 1));
        for action in [PowerAction::ShutDown, PowerAction::Restart, PowerAction::Sleep] {
            assert!(place.can(action).unwrap_err().contains("server"));
            assert!(place.power(action, true).unwrap_err().contains("server"));
        }
        place.can(PowerAction::SignOut).unwrap();
        assert!(place.cards().is_empty() && place.processes().is_empty());
        assert_eq!(place.equipment(), Inventory::default());
    }

    #[test]
    fn what_was_changed_is_read_again_later() {
        let folder = tempfile::tempdir().unwrap();
        let file = SettingsFile::new(folder.path().join(FILE));
        let changed = Changed { stopped: vec!["Spooler".into()], ..Default::default() };
        file.save(&changed).unwrap();
        assert_eq!(*State::default().changed(&file).unwrap(), changed);
        // Something is in the way, so it isn't known what has been changed.
        let blocked = SettingsFile::<Changed>::new(folder.path());
        let problem = State::default().changed(&blocked).unwrap_err();
        assert!(problem.starts_with("What was changed about Windows"), "{problem}");
    }

    /// Nothing has been changed on the PC that runs this, so there is nothing to do.
    #[test]
    fn there_may_be_nothing_to_undo() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(undo(folder.path()), Vec::<String>::new());
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }

    #[test]
    fn whoever_worked_on_a_server_is_not_forgotten() {
        let folder = tempfile::tempdir().unwrap();
        let place = folder.path().join("workplaces").join("S-1-5-21-1");
        // Something is in the way, so it isn't known what has been changed.
        std::fs::create_dir_all(place.join(FILE)).unwrap();
        let problems = undo(folder.path());
        assert!(matches!(&problems[..], [one] if one.contains("can't be read")), "{problems:?}");
    }

    /// This only looks, except for what must not work anyway.
    #[test]
    fn the_real_pc_knows_what_it_can_do() {
        let folder = tempfile::tempdir().unwrap();
        let pc = RealMachine::new(folder.path(), Whose::ThisUser);
        for action in [PowerAction::ShutDown, PowerAction::Restart, PowerAction::Lock] {
            pc.can(action).unwrap();
        }
        let abilities = power::abilities().unwrap();
        assert_eq!(pc.can(PowerAction::Sleep).is_ok(), abilities.sleep);
        assert_eq!(pc.can(PowerAction::Hibernate).is_ok(), abilities.hibernate);
        pc.power(PowerAction::Lock, true).unwrap_err();
        let cards = pc.cards();
        assert!(cards.windows(2).all(|pair| pair[0] != pair[1]));
    }
}
