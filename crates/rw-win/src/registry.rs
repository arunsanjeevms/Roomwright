//! Reading and writing the registry.

use serde::{Deserialize, Serialize};
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, WIN32_ERROR},
        System::Registry::{
            HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, HKEY_USERS, KEY_QUERY_VALUE, KEY_READ,
            KEY_SET_VALUE, REG_DWORD, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE, REG_SZ,
            REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW,
            RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW, RegQueryInfoKeyW, RegQueryValueExW,
            RegSetValueExW,
        },
    },
    core::{PCWSTR, PWSTR},
};

use crate::{Doing, WinError, wide};

/// The top of one of the trees in the registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Root {
    /// What belongs to whoever runs this program.
    ThisUser,
    /// What belongs to the PC. Only administrators and services can write there.
    Machine,
    /// One branch for each account that is signed in, under its number.
    Users,
}

impl Root {
    fn handle(self) -> HKEY {
        match self {
            Self::ThisUser => HKEY_CURRENT_USER,
            Self::Machine => HKEY_LOCAL_MACHINE,
            Self::Users => HKEY_USERS,
        }
    }
}

/// What stands under a name in a key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Value {
    Number(u32),
    Text(String),
    /// Any other kind, just as it was found.
    Other {
        kind: u32,
        bytes: Vec<u8>,
    },
}

impl From<u32> for Value {
    fn from(number: u32) -> Self {
        Self::Number(number)
    }
}

impl From<&str> for Value {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl Value {
    /// The text, also of the kind in which names stand for folders. Those are left as
    /// they are.
    pub fn into_text(self) -> Option<String> {
        match self {
            Self::Text(text) => Some(text),
            Self::Other { kind, bytes } if kind == REG_EXPAND_SZ.0 => {
                Self::read(REG_SZ, bytes).into_text()
            }
            Self::Number(_) | Self::Other { .. } => None,
        }
    }

    fn read(kind: REG_VALUE_TYPE, bytes: Vec<u8>) -> Self {
        let other = |bytes| Self::Other { kind: kind.0, bytes };
        match kind {
            REG_DWORD => match <[u8; 4]>::try_from(bytes) {
                Ok(number) => Self::Number(u32::from_le_bytes(number)),
                Err(bytes) => other(bytes),
            },
            REG_SZ => {
                let units: Vec<u16> =
                    bytes.as_chunks().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
                // The zero at the end is a custom that not every program keeps to.
                let text = units.split(|unit| *unit == 0).next().unwrap_or_default();
                match String::from_utf16(text) {
                    Ok(text) => Self::Text(text),
                    Err(_) => other(bytes),
                }
            }
            _ => other(bytes),
        }
    }

    fn write(&self) -> (REG_VALUE_TYPE, Vec<u8>) {
        match self {
            Self::Number(number) => (REG_DWORD, number.to_le_bytes().to_vec()),
            Self::Text(text) => {
                (REG_SZ, wide(text).into_iter().flat_map(u16::to_le_bytes).collect())
            }
            Self::Other { kind, bytes } => (REG_VALUE_TYPE(*kind), bytes.clone()),
        }
    }
}

/// An open key.
pub struct Key(HKEY);

impl Key {
    /// Opens a key to look at it. `None` if there is no such key.
    pub fn open(root: Root, path: &str) -> Result<Option<Self>, WinError> {
        Self::open_for(root, path, KEY_READ.0)
    }

    /// Opens a key to change its values. `None` if there is no such key.
    pub fn open_to_change(root: Root, path: &str) -> Result<Option<Self>, WinError> {
        Self::open_for(root, path, KEY_READ.0 | KEY_SET_VALUE.0)
    }

    fn open_for(root: Root, path: &str, rights: u32) -> Result<Option<Self>, WinError> {
        let path = wide(path);
        let mut key = HKEY::default();
        let rights = windows::Win32::System::Registry::REG_SAM_FLAGS(rights);
        // SAFETY: the path ends in a zero, and `key` is writable.
        let result = unsafe {
            RegOpenKeyExW(root.handle(), PCWSTR(path.as_ptr()), None, rights, &raw mut key)
        };
        match result {
            ERROR_FILE_NOT_FOUND => Ok(None),
            result => {
                result.ok().doing("opening the registry")?;
                Ok(Some(Self(key)))
            }
        }
    }

    /// Opens a key to read and write its values, and makes it first if necessary.
    pub fn create(root: Root, path: &str) -> Result<Self, WinError> {
        let path = wide(path);
        let mut key = HKEY::default();
        // SAFETY: the path ends in a zero, and `key` is writable.
        unsafe {
            RegCreateKeyExW(
                root.handle(),
                PCWSTR(path.as_ptr()),
                None,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_QUERY_VALUE | KEY_SET_VALUE,
                None,
                &mut key,
                None,
            )
        }
        .ok()
        .doing("opening the registry to write")?;
        Ok(Self(key))
    }

    /// `None` if nothing stands under this name.
    pub fn get(&self, name: &str) -> Result<Option<Value>, WinError> {
        let name = wide(name);
        let mut bytes = vec![0; 256];
        loop {
            let (mut kind, mut length) = (REG_VALUE_TYPE::default(), bytes.len() as u32);
            // SAFETY: the key is open, the name ends in a zero, and `length` says how
            // long the buffer is.
            let result = unsafe {
                RegQueryValueExW(
                    self.0,
                    PCWSTR(name.as_ptr()),
                    None,
                    Some(&mut kind),
                    Some(bytes.as_mut_ptr()),
                    Some(&mut length),
                )
            };
            match result {
                ERROR_FILE_NOT_FOUND => return Ok(None),
                // It may even grow while this looks.
                ERROR_MORE_DATA => bytes.resize(length as usize, 0),
                result => {
                    result.ok().doing("reading the registry")?;
                    bytes.truncate(length as usize);
                    return Ok(Some(Value::read(kind, bytes)));
                }
            }
        }
    }

    pub fn set(&self, name: &str, value: &Value) -> Result<(), WinError> {
        let name = wide(name);
        let (kind, bytes) = value.write();
        // SAFETY: the key is open, and the name ends in a zero.
        unsafe { RegSetValueExW(self.0, PCWSTR(name.as_ptr()), None, kind, Some(&bytes)) }
            .ok()
            .doing("writing to the registry")
    }

    /// Takes a value away. One that isn't there is no mistake.
    pub fn remove(&self, name: &str) -> Result<(), WinError> {
        let name = wide(name);
        // SAFETY: the key is open, and the name ends in a zero.
        match unsafe { RegDeleteValueW(self.0, PCWSTR(name.as_ptr())) } {
            ERROR_FILE_NOT_FOUND => Ok(()),
            result => result.ok().doing("deleting from the registry"),
        }
    }

    /// The names of all values in this key.
    pub fn names(&self) -> Result<Vec<String>, WinError> {
        let mut names = Vec::new();
        // The longest name that there can be, and its zero.
        let mut name = vec![0; 16_384];
        loop {
            let mut length = name.len() as u32;
            // SAFETY: the key is open, and `length` says how long the buffer is.
            let result: WIN32_ERROR = unsafe {
                RegEnumValueW(
                    self.0,
                    names.len() as u32,
                    Some(PWSTR(name.as_mut_ptr())),
                    &mut length,
                    None,
                    None,
                    None,
                    None,
                )
            };
            if result == ERROR_NO_MORE_ITEMS {
                return Ok(names);
            }
            result.ok().doing("reading the registry")?;
            names.push(String::from_utf16_lossy(&name[..length as usize]));
        }
    }

    /// The names of the keys inside this one.
    pub fn keys(&self) -> Result<Vec<String>, WinError> {
        let mut names = Vec::new();
        // The longest name that a key can have, and its zero.
        let mut name = [0; 256];
        loop {
            let mut length = name.len() as u32;
            // SAFETY: the key is open, and `length` says how long the buffer is.
            let result = unsafe {
                RegEnumKeyExW(
                    self.0,
                    names.len() as u32,
                    Some(PWSTR(name.as_mut_ptr())),
                    &mut length,
                    None,
                    None,
                    None,
                    None,
                )
            };
            if result == ERROR_NO_MORE_ITEMS {
                return Ok(names);
            }
            result.ok().doing("reading the registry")?;
            names.push(String::from_utf16_lossy(&name[..length as usize]));
        }
    }

    /// Whether there is nothing in this key, neither a value nor another key.
    fn is_empty(&self) -> Result<bool, WinError> {
        let (mut keys, mut values) = (0, 0);
        // SAFETY: the key is open, and both numbers outlive the call.
        unsafe {
            RegQueryInfoKeyW(
                self.0,
                None,
                None,
                None,
                Some(&mut keys),
                None,
                None,
                Some(&mut values),
                None,
                None,
                None,
                None,
            )
        }
        .ok()
        .doing("reading the registry")?;
        Ok(keys == 0 && values == 0)
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key is ours and open.
        unsafe { _ = RegCloseKey(self.0) };
    }
}

/// Deletes a key with everything in it. One that isn't there is no mistake.
pub fn delete_tree(root: Root, path: &str) -> Result<(), WinError> {
    let path = wide(path);
    // SAFETY: the path ends in a zero.
    match unsafe { RegDeleteTreeW(root.handle(), PCWSTR(path.as_ptr())) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        result => result.ok().doing("deleting from the registry"),
    }
}

/// Deletes a key if nothing is in it. Returns whether it is gone.
pub fn delete_if_empty(root: Root, path: &str) -> Result<bool, WinError> {
    match Key::open(root, path)? {
        Some(key) if !key.is_empty()? => return Ok(false),
        Some(_) => delete_tree(root, path)?,
        None => {}
    }
    Ok(true)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A place in the registry that Windows doesn't look at. It goes with this.
    pub(crate) struct TestKey(pub(crate) String);

    impl TestKey {
        pub(crate) fn new(name: &str) -> Self {
            Self(format!(r"Software\Roomwright tests {} {name}", std::process::id()))
        }
    }

    impl Drop for TestKey {
        fn drop(&mut self) {
            let _ = delete_tree(Root::ThisUser, &self.0);
        }
    }

    #[test]
    fn every_kind_of_value_comes_back_as_it_was() {
        let place = TestKey::new("values");
        assert!(Key::open(Root::ThisUser, &place.0).unwrap().is_none());
        let key = Key::create(Root::ThisUser, &place.0).unwrap();
        assert!(key.is_empty().unwrap());
        let long = "a long text ".repeat(200);
        let values = [
            ("number", Value::Number(0xdead_beef)),
            ("text", Value::from("Größe 语言")),
            ("nothing", Value::from("")),
            ("long", Value::from(long.as_str())),
            ("binary", Value::Other { kind: 3, bytes: vec![1, 2, 3] }),
            // A text that names a folder to fill in, and a number that is too long.
            ("expands", Value::Other { kind: 2, bytes: vec![b'%', 0, 0, 0] }),
            ("odd", Value::Other { kind: 4, bytes: vec![1, 2] }),
        ];
        for (name, value) in &values {
            key.set(name, value).unwrap();
        }
        let again = Key::open(Root::ThisUser, &place.0).unwrap().unwrap();
        for (name, value) in &values {
            assert_eq!(again.get(name).unwrap().as_ref(), Some(value), "{name}");
        }
        let mut names = again.names().unwrap();
        names.sort_unstable();
        assert_eq!(names, ["binary", "expands", "long", "nothing", "number", "odd", "text"]);

        let text = |name| again.get(name).unwrap().and_then(Value::into_text);
        assert_eq!(text("expands").as_deref(), Some("%"));
        assert_eq!((text("number"), text("binary")), (None, None));

        key.remove("text").unwrap();
        key.remove("text").unwrap();
        assert_eq!(again.get("text").unwrap(), None);
    }

    #[test]
    fn only_empty_keys_are_deleted_on_the_way() {
        let place = TestKey::new("empty");
        let inner = format!(r"{}\inner", place.0);
        let key = Key::create(Root::ThisUser, &inner).unwrap();
        key.set("something", &Value::Number(1)).unwrap();
        assert!(!delete_if_empty(Root::ThisUser, &inner).unwrap());
        assert!(!delete_if_empty(Root::ThisUser, &place.0).unwrap());
        key.remove("something").unwrap();
        assert!(delete_if_empty(Root::ThisUser, &inner).unwrap());
        assert!(delete_if_empty(Root::ThisUser, &place.0).unwrap());
        assert!(delete_if_empty(Root::ThisUser, &place.0).unwrap());
        assert!(Key::open(Root::ThisUser, &place.0).unwrap().is_none());
    }

    #[test]
    fn the_rest_of_the_pc_can_be_read() {
        let path = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        let key = Key::open(Root::Machine, path).unwrap().unwrap();
        let Some(Value::Text(name)) = key.get("ProductName").unwrap() else {
            panic!("Windows has no name");
        };
        assert!(name.contains("Windows"), "{name}");
        assert!(Key::open(Root::Users, "S-1-5-18").unwrap().is_some());
    }
}
