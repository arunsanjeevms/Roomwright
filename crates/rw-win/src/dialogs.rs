//! The standard Windows dialogs for picking files and folders.
//!
//! Each opens on a thread of its own, so live pictures keep moving behind it.

use std::{path::PathBuf, thread};

use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
            COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
        },
        UI::{
            Input::KeyboardAndMouse::GetActiveWindow,
            Shell::{
                Common::COMDLG_FILTERSPEC, FOS_ALLOWMULTISELECT, FOS_FORCEFILESYSTEM,
                FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog,
                IShellItem, SIGDN_FILESYSPATH,
            },
            WindowsAndMessaging::{
                IDYES, MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING, MB_OK,
                MB_SETFOREGROUND, MB_YESNO, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE, MessageBoxW,
            },
        },
    },
    core::{Interface, PCWSTR},
};

use crate::{Doing, WinError, wide};

#[derive(Clone, Debug)]
pub enum Pick {
    /// Where to save. The person confirms before a file is replaced.
    Save {
        suggested_name: String,
    },
    Open,
    Folder,
}

#[derive(Clone, Debug)]
pub struct FileDialog {
    pub pick: Pick,
    pub title: String,
    /// What kind of file, such as "Enrolment file", and how its names end, such as
    /// "rwenrol". New files get the first ending. Ignored for folders.
    pub kind: Option<(String, Vec<String>)>,
}

/// Shows a message in a plain Windows box and waits until it is closed. It works
/// even when the program's own windows can't open.
pub fn tell(title: &str, text: &str) {
    message(title, text, MB_OK | MB_ICONWARNING);
}

/// Like [`tell`], for something that went well.
pub fn say(title: &str, text: &str) {
    message(title, text, MB_OK | MB_ICONINFORMATION);
}

/// Asks a question that can be answered with yes or no.
pub fn ask(title: &str, text: &str) -> bool {
    message(title, text, MB_YESNO | MB_ICONQUESTION) == IDYES
}

fn message(title: &str, text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let (title, text) = (wide(title), wide(text));
    let (title, text) = (PCWSTR(title.as_ptr()), PCWSTR(text.as_ptr()));
    // SAFETY: both texts end with a zero and outlive the call.
    unsafe { MessageBoxW(None, text, title, style | MB_SETFOREGROUND) }
}

impl FileDialog {
    /// Opens the dialog in front of the calling thread's active window. `done`
    /// runs on the dialog's thread, with `None` if the person cancelled.
    pub fn show(self, done: impl FnOnce(Result<Option<PathBuf>, WinError>) + Send + 'static) {
        self.open(false, move |chosen| done(chosen.map(|chosen| chosen.into_iter().next())));
    }

    /// The same, but the person can choose several at once. The list is empty if they
    /// cancelled.
    pub fn show_several(self, done: impl FnOnce(Result<Vec<PathBuf>, WinError>) + Send + 'static) {
        self.open(true, done);
    }

    fn open(
        self,
        several: bool,
        done: impl FnOnce(Result<Vec<PathBuf>, WinError>) + Send + 'static,
    ) {
        // SAFETY: takes no arguments. The window is only passed back to Windows.
        let owner = unsafe { GetActiveWindow() }.0 as isize;
        thread::spawn(move || done(self.run(owner, several)));
    }

    fn run(self, owner: isize, several: bool) -> Result<Vec<PathBuf>, WinError> {
        let _com = Com::start()?;
        let class = match self.pick {
            Pick::Save { .. } => &FileSaveDialog,
            Pick::Open | Pick::Folder => &FileOpenDialog,
        };
        let title = wide(&self.title);
        let kind = self.kind.as_ref().map(|(label, endings)| {
            let patterns: Vec<String> =
                endings.iter().map(|ending| format!("*.{ending}")).collect();
            let first = endings.first().map(String::as_str).unwrap_or_default();
            (wide(label), wide(patterns.join(";")), wide(first))
        });
        // SAFETY: COM is running on this thread, and every string passed in
        // outlives the dialog.
        unsafe {
            let dialog: IFileDialog = CoCreateInstance(class, None, CLSCTX_INPROC_SERVER)
                .doing("opening a file dialog")?;
            let set_up = || -> windows::core::Result<()> {
                dialog.SetTitle(PCWSTR(title.as_ptr()))?;
                let mut options = dialog.GetOptions()? | FOS_FORCEFILESYSTEM;
                if several {
                    options |= FOS_ALLOWMULTISELECT;
                }
                if matches!(self.pick, Pick::Folder) {
                    options |= FOS_PICKFOLDERS;
                } else if let Some((label, pattern, extension)) = &kind {
                    let spec = COMDLG_FILTERSPEC {
                        pszName: PCWSTR(label.as_ptr()),
                        pszSpec: PCWSTR(pattern.as_ptr()),
                    };
                    dialog.SetFileTypes(&[spec])?;
                    dialog.SetDefaultExtension(PCWSTR(extension.as_ptr()))?;
                }
                dialog.SetOptions(options)?;
                if let Pick::Save { suggested_name } = &self.pick {
                    let name = wide(suggested_name);
                    dialog.SetFileName(PCWSTR(name.as_ptr()))?;
                }
                Ok(())
            };
            set_up().doing("preparing a file dialog")?;
            match dialog.Show(Some(HWND(owner as *mut _))) {
                Err(error) if error.code() == ERROR_CANCELLED.to_hresult() => {
                    return Ok(Vec::new());
                }
                shown => shown.doing("showing a file dialog")?,
            }
            let chosen = || -> windows::core::Result<Vec<PathBuf>> {
                if !several {
                    return Ok(vec![path_of(&dialog.GetResult()?)?]);
                }
                let items = dialog.cast::<IFileOpenDialog>()?.GetResults()?;
                (0..items.GetCount()?).map(|at| path_of(&items.GetItemAt(at)?)).collect()
            };
            chosen().doing("reading what was chosen")
        }
    }
}

fn path_of(item: &IShellItem) -> windows::core::Result<PathBuf> {
    // SAFETY: Windows returns text that ends in a zero and that we must free.
    unsafe {
        let name = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = PathBuf::from(String::from_utf16_lossy(name.as_wide()));
        CoTaskMemFree(Some(name.as_ptr().cast()));
        Ok(path)
    }
}

/// COM on this thread, for as long as this value lives.
pub(crate) struct Com;

impl Com {
    /// For whatever has windows or talks to the desktop.
    pub(crate) fn start() -> Result<Self, WinError> {
        Self::start_as(COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
    }

    /// For a thread that never looks at messages for windows.
    pub(crate) fn start_shared() -> Result<Self, WinError> {
        Self::start_as(COINIT_MULTITHREADED | COINIT_DISABLE_OLE1DDE)
    }

    fn start_as(kind: COINIT) -> Result<Self, WinError> {
        // SAFETY: balanced by CoUninitialize in `drop`, on the same thread.
        unsafe { CoInitializeEx(None, kind) }.ok().doing("starting COM")?;
        Ok(Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: only exists after a successful CoInitializeEx on this thread.
        unsafe { CoUninitialize() };
    }
}
