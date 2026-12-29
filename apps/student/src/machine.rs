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
    /// Those of the person who started this program.
    ThisUser,
}

impl Whose {
    fn account(self) -> Option<String> {
        let account = match self {
            Self::SignedInUser => session::in_use().and_then(session::user_of)?.account(),
            Self::ThisUser => accounts::own_account(),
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
        let abilities = || power::abilities().map_err(in_words);
        let missing = match action {
            PowerAction::Sleep if !abilities()?.sleep => power::PowerError::CantSleep,
            PowerAction::Hibernate if !abilities()?.hibernate => power::PowerError::CantHibernate,
            _ => return Ok(()),
        };
        Err(missing.to_string())
    }

    fn power(&self, action: PowerAction, force: bool) -> Result<(), String> {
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
        match state.changed(&self.file) {
            Ok(changed) => {
                let wanted = settings(rules, self.whose.account().as_deref());
                problems.extend(changed.bring_in_line(&wanted, &self.file));
                problems.extend(changed.printing(rules.devices.block_printing, &self.file).err());
            }
            Err(problem) => problems.push(problem),
        }
        problems.extend(state.internet(rules.block_internet).err());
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
        costs.look().map_err(in_words).unwrap_or_default().into_iter().map(describe).collect()
    }

    fn equipment(&self) -> Inventory {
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
    let MachineRules { devices, screen, browsers, .. } = rules;
    let on = |place: &Place, name: &str| Wanted::number(place, name, 1);
    // Browsers only notice changes in keys that were there when they started.
    let mut wanted: Vec<_> = CHROMIUM_BROWSERS
        .iter()
        .map(|browser| Wanted::Key(Place::new(Root::Machine, *browser)))
        .collect();
    if let Some(lists) = browsers {
        let list = |path: String, entries: &Vec<String>| {
            let place = Place::new(Root::Machine, path);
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
        let place = Place::new(Root::Machine, format!(r"{REMOVABLE}\{kind}"));
        wanted.extend(["Deny_Read", "Deny_Write", "Deny_Execute"].map(|deny| on(&place, deny)));
    }
    if screen.no_switch_user {
        wanted.push(on(&Place::new(Root::Machine, SYSTEM), "HideFastUserSwitching"));
    }
    if let Some(account) = account {
        let system = Place::new(Root::Users, format!(r"{account}\{SYSTEM}"));
        let explorer = Place::new(Root::Users, format!(r"{account}\{EXPLORER}"));
        for (is_wanted, place, name) in [
            (devices.block_task_manager, &system, "DisableTaskMgr"),
            (screen.no_lock, &system, "DisableLockWorkstation"),
            (screen.no_password_change, &system, "DisableChangePassword"),
            (screen.no_sign_out, &explorer, "NoLogoff"),
        ] {
            if is_wanted {
                wanted.push(on(place, name));
            }
        }
    }
    wanted
}

/// Leaves Windows as it was before any rules, for all who have an account here. The
/// service must not be running. Returns what didn't work.
pub fn undo(folder: &Path) -> Vec<String> {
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
