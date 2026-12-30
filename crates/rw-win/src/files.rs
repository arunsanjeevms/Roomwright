//! What Windows knows about files beyond what is in them: who may use them, and how to
//! get them back.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use windows::{
    Win32::{
        Foundation::{E_ABORT, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION},
        Security::{
            ACL, ACL_REVISION,
            Authorization::{SE_FILE_OBJECT, SetNamedSecurityInfoW},
            DACL_SECURITY_INFORMATION, InitializeAcl, UNPROTECTED_DACL_SECURITY_INFORMATION,
        },
        Storage::FileSystem::{GetDiskFreeSpaceExW, MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW},
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
        UI::Shell::{
            FOF_ALLOWUNDO, FOF_NO_UI, FOFX_RECYCLEONDELETE, FileOperation, IFileOperation,
            IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem,
            SHCreateItemFromParsingName, SIGDN_FILESYSPATH, TSF_DELETE_RECYCLE_IF_POSSIBLE,
        },
    },
    core::{HRESULT, PCWSTR, Ref, implement},
};

use crate::{Doing, WinError, dialogs::Com, wide};

/// How many bytes the current user can still put on the drive that a folder is on.
pub fn room(folder: &Path) -> Result<u64, WinError> {
    let (name, mut free) = (wide(folder), 0);
    // SAFETY: the name ends in a zero, and `free` outlives the call.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(name.as_ptr()), Some(&mut free), None, None) }
        .doing("finding out how much room is left")?;
    Ok(free)
}

/// Lets a file be used by whoever may use its folder. Without this, one that was moved
/// there keeps the rights that it had elsewhere.
pub fn inherit_permissions(file: &Path) -> Result<(), WinError> {
    let (name, mut nothing) = (wide(file), ACL::default());
    let what = DACL_SECURITY_INFORMATION | UNPROTECTED_DACL_SECURITY_INFORMATION;
    // SAFETY: the name ends in a zero. The list has room for no entry and gets none:
    // Windows adds what the folder hands down.
    unsafe {
        InitializeAcl(&mut nothing, size_of::<ACL>() as u32, ACL_REVISION)
            .and_then(|()| {
                let name = PCWSTR(name.as_ptr());
                SetNamedSecurityInfoW(name, SE_FILE_OBJECT, what, None, None, Some(&nothing), None)
                    .ok()
            })
            .doing("giving a file the rights of its folder")
    }
}

/// Has Windows delete a file when it starts the next time, such as a program that is
/// still running. Needs an administrator.
pub fn delete_at_next_start(file: &Path) -> Result<(), WinError> {
    let name = wide(file);
    // SAFETY: the name ends in a zero.
    unsafe { MoveFileExW(PCWSTR(name.as_ptr()), None, MOVEFILE_DELAY_UNTIL_REBOOT) }
        .doing("having Windows delete a file later")
}

/// Every message is the end of a sentence about this PC.
#[derive(Debug, thiserror::Error)]
pub enum RecycleError {
    #[error("{0} is open in a program here")]
    InUse(String),
    #[error("{0} would be gone for good, because there is no Recycle Bin for it")]
    NoBin(String),
    #[error(transparent)]
    Windows(#[from] WinError),
}

/// Puts files into the Recycle Bin, and says for each how it went. What doesn't fit in
/// there, or is on a drive without one, stays where it is.
pub fn recycle(files: &[PathBuf]) -> Result<Vec<Result<(), RecycleError>>, WinError> {
    let _com = Com::start()?;
    let mut results: Vec<Option<Result<(), RecycleError>>> = files.iter().map(|_| None).collect();
    // The first problem ends the whole operation, so another one takes care of the rest.
    loop {
        let open: Vec<usize> = (0..files.len()).filter(|&at| results[at].is_none()).collect();
        if open.is_empty() {
            break;
        }
        let mut problems = recycle_until_trouble(open.iter().map(|&at| &*files[at]))?;
        let mut is_stuck = true;
        for at in open.iter().copied() {
            let file = &files[at];
            results[at] = match problems.remove(&key(file)) {
                Some(problem) => Some(Err(problem)),
                None if !file.exists() => Some(Ok(())),
                None => continue,
            };
            is_stuck = false;
        }
        if is_stuck {
            for at in open {
                results[at] = Some(Err(RecycleError::NoBin(name_of(&files[at]))));
            }
        }
    }
    Ok(results.into_iter().flatten().collect())
}

fn name_of(file: &Path) -> String {
    file.file_name().unwrap_or(file.as_os_str()).to_string_lossy().into_owned()
}

/// Windows doesn't care about capitals in names.
fn key(file: &Path) -> String {
    file.to_string_lossy().to_lowercase()
}

/// By the file that they are about.
type Problems = Arc<Mutex<HashMap<String, RecycleError>>>;

fn recycle_until_trouble<'a>(
    files: impl Iterator<Item = &'a Path>,
) -> Result<HashMap<String, RecycleError>, WinError> {
    let problems = Problems::default();
    // SAFETY: COM is running on this thread, and every name ends in a zero and outlives
    // its call.
    unsafe {
        let operation: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)
                .doing("preparing to delete files")?;
        let sink: IFileOperationProgressSink = Watcher { problems: Arc::clone(&problems) }.into();
        operation
            .SetOperationFlags(FOF_NO_UI | FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE)
            .and_then(|()| operation.Advise(&sink).map(drop))
            .doing("preparing to delete files")?;
        for file in files {
            let name = wide(file);
            let item = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(name.as_ptr()), None);
            let added = item.and_then(|item| operation.DeleteItem(&item, None));
            if let Err(error) = added.doing("deleting a file") {
                note(&problems, file, error.into());
            }
        }
        // How it went shows in the files themselves. This also fails if nothing could
        // be added.
        if let Err(error) = operation.PerformOperations() {
            tracing::debug!(%error, "recycling ended early");
        }
    }
    let mut problems = problems.lock().unwrap_or_else(PoisonError::into_inner);
    Ok(std::mem::take(&mut *problems))
}

/// The first problem with a file says the most.
fn note(problems: &Problems, file: &Path, problem: RecycleError) {
    let mut problems = problems.lock().unwrap_or_else(PoisonError::into_inner);
    problems.entry(key(file)).or_insert(problem);
}

/// Hears about each file, and stops Windows from deleting one for good.
#[implement(IFileOperationProgressSink)]
struct Watcher {
    problems: Problems,
}

impl Watcher {
    fn note(&self, item: Ref<IShellItem>, problem: impl FnOnce(String) -> RecycleError) {
        let Some(item) = item.as_ref() else { return };
        // SAFETY: Windows hands out text that ends in a zero and that we must free.
        let file = unsafe {
            let Ok(name) = item.GetDisplayName(SIGDN_FILESYSPATH) else { return };
            let file = PathBuf::from(String::from_utf16_lossy(name.as_wide()));
            CoTaskMemFree(Some(name.as_ptr().cast()));
            file
        };
        note(&self.problems, &file, problem(name_of(&file)));
    }
}

impl IFileOperationProgressSink_Impl for Watcher_Impl {
    fn PreDeleteItem(&self, flags: u32, item: Ref<IShellItem>) -> windows::core::Result<()> {
        // It is missing whenever something can't be recycled.
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            self.note(item, RecycleError::NoBin);
            return Err(E_ABORT.into());
        }
        Ok(())
    }

    fn PostDeleteItem(
        &self,
        _flags: u32,
        item: Ref<IShellItem>,
        result: HRESULT,
        _in_bin: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        /// What the part of Windows that copies files calls it when one is in use.
        const IN_USE: HRESULT = HRESULT(0x8027_0024_u32 as i32);
        let in_use =
            [IN_USE, ERROR_SHARING_VIOLATION.to_hresult(), ERROR_LOCK_VIOLATION.to_hresult()];
        if in_use.contains(&result) {
            self.note(item, RecycleError::InUse);
        } else if result.is_err() {
            let error = WinError { doing: "deleting a file", source: result.into() };
            self.note(item, |_| error.into());
        }
        Ok(())
    }

    fn StartOperations(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn FinishOperations(&self, _: HRESULT) -> windows::core::Result<()> {
        Ok(())
    }

    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn PostRenameItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn PreMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn PostMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn PreCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn PostCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn UpdateProgress(&self, _: u32, _: u32) -> windows::core::Result<()> {
        Ok(())
    }

    fn ResetTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn PauseTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn ResumeTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use windows::Win32::Security::{
        Authorization::{
            ConvertSecurityDescriptorToStringSecurityDescriptorW,
            ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW,
            SDDL_REVISION_1,
        },
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, SetFileSecurityW,
    };
    use windows::core::{PWSTR, w};

    use super::*;

    #[test]
    fn there_is_room_somewhere() {
        assert!(room(&std::env::temp_dir()).unwrap() > 0);
        assert!(room(Path::new(r"C:\Roomwright test\nowhere")).is_err());
    }

    /// The rights to a file, as text.
    fn rights(file: &Path) -> String {
        let (name, mut descriptor) = (wide(file), PSECURITY_DESCRIPTOR::default());
        let mut text = PWSTR::null();
        // SAFETY: the memory from Windows isn't freed, which is fine in a test.
        unsafe {
            GetNamedSecurityInfoW(
                PCWSTR(name.as_ptr()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                None,
                None,
                &mut descriptor,
            )
            .ok()
            .unwrap();
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                None,
            )
            .unwrap();
            text.to_string().unwrap()
        }
    }

    #[test]
    fn a_moved_file_gets_the_rights_of_its_folder() {
        let folder = tempfile::tempdir().unwrap();
        let (usual, moved) = (folder.path().join("usual.txt"), folder.path().join("moved.txt"));
        fs::write(&usual, "").unwrap();
        fs::write(&moved, "").unwrap();
        let name = wide(&moved);
        // SAFETY: the texts end in a zero, and the memory may leak in a test.
        unsafe {
            let mut own = PSECURITY_DESCRIPTOR::default();
            // Only whoever made it may use it.
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                w!("D:P(A;;FA;;;OW)"),
                SDDL_REVISION_1,
                &mut own,
                None,
            )
            .unwrap();
            let what = DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION;
            SetFileSecurityW(PCWSTR(name.as_ptr()), what, own).ok().unwrap();
        }
        assert_ne!(rights(&moved), rights(&usual));
        inherit_permissions(&moved).unwrap();
        // The flags in front only say how the list came about.
        let entries = |file| rights(file).split_once('(').unwrap().1.to_owned();
        assert_eq!(entries(&moved), entries(&usual));
        assert!(inherit_permissions(&folder.path().join("none")).is_err());
    }

    #[test]
    fn what_is_not_there_can_not_be_recycled() {
        let folder = tempfile::tempdir().unwrap();
        let results = recycle(&[folder.path().join("none.txt")]).unwrap();
        assert!(matches!(results[..], [Err(RecycleError::Windows(_))]), "{results:?}");
        assert!(recycle(&[]).unwrap().is_empty());
    }

    /// Leaves two small files in the Recycle Bin of whoever runs it, so it only runs on
    /// PCs that are there for testing.
    #[test]
    #[ignore = "uses the real Recycle Bin"]
    fn files_go_to_the_recycle_bin() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        let names = ["Roomwright test 1.txt", "Roomwright test 2.txt", "Roomwright test 3.txt"];
        for name in names {
            fs::write(path(name), "This is a test. It can go.").unwrap();
        }
        let open = fs::OpenOptions::new();
        let open = {
            use std::os::windows::fs::OpenOptionsExt;
            let mut open = open;
            open.read(true).share_mode(1).open(path(names[1])).unwrap()
        };
        let files: Vec<PathBuf> = names.iter().map(|name| path(name)).collect();
        let results = recycle(&files).unwrap();
        assert!(matches!(results[..], [Ok(()), Err(_), Ok(())]), "{results:?}");
        assert!(!files[0].exists() && files[1].exists() && !files[2].exists());
        drop(open);
    }
}
