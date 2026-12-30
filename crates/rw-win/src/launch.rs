//! Opens websites, documents, folders and programs, as the Start menu does.

use std::path::Path;

use windows::{
    Win32::{
        Foundation::{
            ERROR_ACCESS_DENIED, ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, ERROR_NO_ASSOCIATION,
            ERROR_PATH_NOT_FOUND, WIN32_ERROR,
        },
        UI::{
            Shell::{
                ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR_COMMAND, ASSOCSTR_DELEGATEEXECUTE,
                ASSOCSTR_FRIENDLYAPPNAME, AssocQueryStringW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC,
                SHELLEXECUTEINFOW, ShellExecuteExW,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{PCWSTR, w},
};

use crate::{WinError, dialogs::Com, folders::filled_in, wide};

/// Every message is the end of a sentence about this PC.
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error("{0} can't be found here")]
    NotFound(String),
    #[error("no program here can open {0}")]
    NoProgram(String),
    #[error("this user isn't allowed to open {0}")]
    NotAllowed(String),
    #[error("{0} needs administrator rights, and nobody agreed to that")]
    Declined(String),
    #[error(transparent)]
    Windows(#[from] WinError),
}

/// Opens something with the rights of whoever runs this program. `arguments` only
/// mean something to programs. Apart from websites, names such as `%USERPROFILE%`
/// are filled in.
pub fn open(what: &str, arguments: &str) -> Result<(), OpenError> {
    let filled = if is_address(what) { what.to_owned() } else { filled_in(what) };
    launch(what, &filled, arguments, Rights::Own)
}

/// Opens a file or folder that is known to be there, as a double click does.
pub fn open_file(file: &Path) -> Result<(), OpenError> {
    let name = file.file_name().unwrap_or(file.as_os_str()).to_string_lossy();
    launch(&name, &file.to_string_lossy(), "", Rights::Own)
}

/// Starts a program with the rights of an administrator. Windows asks for one first,
/// and this waits for the answer.
pub fn open_as_administrator(program: &Path, arguments: &str) -> Result<(), OpenError> {
    let name = program.file_name().unwrap_or(program.as_os_str()).to_string_lossy();
    launch(&name, &program.to_string_lossy(), arguments, Rights::Administrator)
}

#[derive(Clone, Copy)]
enum Rights {
    Own,
    Administrator,
}

fn launch(named: &str, what: &str, arguments: &str, rights: Rights) -> Result<(), OpenError> {
    let _com = Com::start()?;
    let named = named.to_owned();
    // Windows would ask the person at this PC to find a program for it.
    if kind(what).is_some_and(|kind| !has_program(&kind)) {
        return Err(OpenError::NoProgram(named));
    }
    let (file, parameters) = (wide(what), wide(arguments));
    // Where programs start that care about it. Otherwise it would be our folder.
    let home = wide(std::env::var_os("USERPROFILE").unwrap_or_default());
    let mut order = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // Nobody is there to see an error message, and this thread ends soon.
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpVerb: match rights {
            Rights::Own => PCWSTR::null(),
            Rights::Administrator => w!("runas"),
        },
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        lpDirectory: PCWSTR(home.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: COM is running on this thread, and every text ends in a zero and
    // outlives the call.
    let opened = unsafe { ShellExecuteExW(&mut order) };
    opened.map_err(|error| match WIN32_ERROR::from_error(&error) {
        Some(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) => OpenError::NotFound(named),
        Some(ERROR_NO_ASSOCIATION) => OpenError::NoProgram(named),
        Some(ERROR_ACCESS_DENIED) => OpenError::NotAllowed(named),
        Some(ERROR_CANCELLED) => OpenError::Declined(named),
        _ => WinError { doing: "opening something", source: error }.into(),
    })
}

fn is_address(what: &str) -> bool {
    what.contains("://")
}

/// How Windows tells which program is for this: by the end of a file's name, or the
/// start of an address. `None` if that isn't how it finds out.
fn kind(what: &str) -> Option<String> {
    if let Some((scheme, _)) = what.split_once("://") {
        return Some(scheme.to_owned());
    }
    let path = Path::new(what);
    let ending = path.extension()?.to_string_lossy();
    path.is_file().then(|| format!(".{ending}"))
}

fn has_program(kind: &str) -> bool {
    // A shortcut stands for something else.
    if kind.eq_ignore_ascii_case(".lnk") {
        return true;
    }
    let kind = wide(kind);
    // Store apps have no command, and programs such as batch files no name.
    let signs = [ASSOCSTR_COMMAND, ASSOCSTR_FRIENDLYAPPNAME, ASSOCSTR_DELEGATEEXECUTE];
    signs.into_iter().any(|sign| {
        let mut length = 0;
        let kind = PCWSTR(kind.as_ptr());
        let how = ASSOCF_INIT_IGNOREUNKNOWN;
        // SAFETY: both texts end in a zero. Without a place for the answer, Windows
        // only says how long it is.
        unsafe { AssocQueryStringW(how, sign, kind, w!("open"), None, &mut length) }.is_ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nothing here gets as far as opening anything. If it did, Windows would ask
    /// whoever sits at this PC to find a program for it.
    #[test]
    fn what_cant_be_opened_is_explained() {
        let missing = open(r"%SystemRoot%\Roomwright test\nothing.exe", "").unwrap_err();
        assert!(matches!(missing, OpenError::NotFound(_)), "{missing}");
        assert!(missing.to_string().ends_with(r"nothing.exe can't be found here"));

        let folder = tempfile::tempdir().unwrap();
        let odd = folder.path().join("letter.rw-unknown-kind");
        std::fs::write(&odd, "hello").unwrap();
        let refused = open_file(&odd).unwrap_err();
        assert_eq!(refused.to_string(), "no program here can open letter.rw-unknown-kind");
        for odd in [&*odd.to_string_lossy(), "rw-unknown-kind://lesson/3"] {
            assert!(!has_program(&kind(odd).unwrap()), "{odd}");
            let refused = open(odd, "").unwrap_err();
            assert!(matches!(refused, OpenError::NoProgram(_)), "{refused:?}");
        }
    }

    #[test]
    fn programs_are_known_by_the_kind_of_thing() {
        for known in [".txt", ".exe", ".lnk", ".bat", "https", "ms-settings"] {
            assert!(has_program(known), "{known}");
        }
        // Windows itself loads these. Nobody can open one.
        assert!(!has_program(".dll"));
        assert_eq!(kind("https://example.org/a.b").as_deref(), Some("https"));
        let own = std::env::current_exe().unwrap();
        assert_eq!(kind(&own.to_string_lossy()).as_deref(), Some(".exe"));
        // Windows looks for these in its own way.
        assert_eq!((kind("notepad"), kind("notepad.exe")), (None, None));
    }

    /// The program that is started here has no window and leaves a file behind.
    #[test]
    fn programs_get_their_arguments_and_names_are_filled_in() {
        let folder = tempfile::tempdir().unwrap();
        let script = folder.path().join("note it.js");
        let note = folder.path().join("note.txt");
        std::fs::write(
            &script,
            "var files = new ActiveXObject('Scripting.FileSystemObject');\
             var note = files.CreateTextFile(WScript.Arguments(0) + '.part', true);\
             note.Write(WScript.Arguments(1)); note.Close();\
             files.MoveFile(WScript.Arguments(0) + '.part', WScript.Arguments(0));",
        )
        .unwrap();
        let quoted = |path: &std::path::Path| format!("\"{}\"", path.display());
        let arguments = format!("//B {} {} \"two words\"", quoted(&script), quoted(&note));
        open(r"%SystemRoot%\System32\wscript.exe", &arguments).unwrap();
        for _ in 0..200 {
            if let Ok(text) = std::fs::read_to_string(&note) {
                assert_eq!(text, "two words");
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("the program didn't run");
    }

    #[test]
    fn only_addresses_keep_their_percent_signs() {
        assert!(is_address("https://example.org/a%20b") && is_address("ms-settings://sound"));
        assert!(!is_address(r"C:\Lesson\Plan.docx") && !is_address("notepad"));
    }
}
