//! Rules of the Windows firewall that let others reach a program on this PC.

use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};

use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, VARIANT_TRUE},
        NetworkManagement::WindowsFirewall::{
            INetFwPolicy2, INetFwRule, INetFwRules, NET_FW_ACTION_ALLOW, NET_FW_IP_PROTOCOL_ANY,
            NET_FW_PROFILE2_ALL, NET_FW_RULE_DIR_IN, NetFwPolicy2, NetFwRule,
        },
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    },
    core::BSTR,
};

use crate::{Doing, WinError, dialogs::Com};

/// More rules of one name than anybody has.
const MOST: usize = 32;

/// Lets others on the network reach `program`, and nothing else on this PC. Replaces
/// all rules of the same name. Needs an administrator.
pub fn allow(name: &str, description: &str, program: &Path) -> Result<(), WinError> {
    forbid(name)?;
    let _com = Com::start()?;
    let allow = || {
        let rule = rule(name, description, program)?;
        // SAFETY: COM is running on this thread.
        unsafe { rules()?.Add(&rule) }
    };
    allow().doing("adding a rule to the firewall")
}

/// Removes all rules of this name. If there are none, that is no mistake.
pub fn forbid(name: &str) -> Result<(), WinError> {
    let _com = Com::start()?;
    let forbid = || {
        let rules = rules()?;
        for _ in 0..MOST {
            if find(&rules, name)?.is_none() {
                break;
            }
            // SAFETY: COM is running on this thread.
            unsafe { rules.Remove(&BSTR::from(name)) }?;
        }
        Ok(())
    };
    forbid().doing("removing a rule from the firewall")
}

/// The program that a rule of this name is for, if there is such a rule.
pub fn allowed(name: &str) -> Result<Option<PathBuf>, WinError> {
    let _com = Com::start()?;
    let look = || {
        let Some(rule) = find(&rules()?, name)? else { return Ok(None) };
        // SAFETY: COM is running on this thread.
        let program = unsafe { rule.ApplicationName() }?;
        Ok(Some(PathBuf::from(OsString::from_wide(&program))))
    };
    look().doing("reading the rules of the firewall")
}

fn rules() -> windows::core::Result<INetFwRules> {
    // SAFETY: whoever calls this has started COM on this thread.
    unsafe {
        let policy: INetFwPolicy2 = CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER)?;
        policy.Rules()
    }
}

fn find(rules: &INetFwRules, name: &str) -> windows::core::Result<Option<INetFwRule>> {
    // SAFETY: as above.
    match unsafe { rules.Item(&BSTR::from(name)) } {
        Ok(rule) => Ok(Some(rule)),
        Err(error) if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(None),
        Err(error) => Err(error),
    }
}

/// On every kind of network, because Windows takes a new one for a public place until
/// somebody says otherwise.
fn rule(name: &str, description: &str, program: &Path) -> windows::core::Result<INetFwRule> {
    // SAFETY: as above.
    unsafe {
        let rule: INetFwRule = CoCreateInstance(&NetFwRule, None, CLSCTX_INPROC_SERVER)?;
        rule.SetName(&BSTR::from(name))?;
        rule.SetDescription(&BSTR::from(description))?;
        rule.SetApplicationName(&BSTR::from(program.to_string_lossy().as_ref()))?;
        rule.SetProtocol(NET_FW_IP_PROTOCOL_ANY.0)?;
        rule.SetDirection(NET_FW_RULE_DIR_IN)?;
        rule.SetProfiles(NET_FW_PROFILE2_ALL.0)?;
        rule.SetAction(NET_FW_ACTION_ALLOW)?;
        rule.SetEnabled(VARIANT_TRUE)?;
        Ok(rule)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This makes the rule without handing it to the firewall of the PC that runs the
    /// tests.
    #[test]
    fn a_rule_is_for_one_program_only() {
        let _com = Com::start().unwrap();
        let program = Path::new(r"C:\Program Files\Thïng\thing.exe");
        let rule = rule("Thing", "Lets others in", program).unwrap();
        // SAFETY: COM is running on this thread.
        unsafe {
            assert_eq!(rule.Name().unwrap(), "Thing");
            assert_eq!(rule.ApplicationName().unwrap(), *program.to_string_lossy());
            assert_eq!(rule.Direction().unwrap(), NET_FW_RULE_DIR_IN);
            assert_eq!(rule.Action().unwrap(), NET_FW_ACTION_ALLOW);
            assert_eq!(rule.Enabled().unwrap(), VARIANT_TRUE);
        }
    }

    #[test]
    fn a_name_without_rules_is_no_mistake() {
        let name = "Roomwright has no such rule";
        // Where the firewall is switched off, nobody can ask it.
        if let Ok(found) = allowed(name) {
            assert_eq!(found, None);
            forbid(name).unwrap();
        }
    }
}
