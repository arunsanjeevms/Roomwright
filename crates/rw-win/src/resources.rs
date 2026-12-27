//! Puts an icon, a version and a manifest into a finished program. Usually a
//! compiler from the Windows SDK does that, and we do without the SDK.

use std::path::Path;

use windows::{
    Win32::{
        Foundation::HANDLE,
        System::LibraryLoader::{BeginUpdateResourceW, EndUpdateResourceW, UpdateResourceW},
    },
    core::PCWSTR,
};

use crate::{Doing, WinError, wide};

/// American English in UTF-16, which every version of Windows finds.
const LANGUAGE: u16 = 0x0409;
const ICON: usize = 3;
const ICON_GROUP: usize = 14;
const VERSION: usize = 16;
const MANIFEST: usize = 24;

/// Runs as whoever started it, and lets Windows leave the scaling to us.
const MANIFEST_TEXT: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
    <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
  </requestedPrivileges></security></trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
    <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
  </application></compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    <activeCodePage xmlns="http://schemas.microsoft.com/SMI/2019/WindowsSettings">UTF-8</activeCodePage>
  </windowsSettings></application>
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
</assembly>
"#;

/// What Windows shows in a program's properties.
pub struct About<'a> {
    pub product: &'a str,
    pub description: &'a str,
    pub company: &'a str,
    pub copyright: &'a str,
    pub file_name: &'a str,
    pub version: [u16; 3],
}

/// `icon` is the content of an .ico file.
pub fn stamp(program: &Path, icon: &[u8], about: &About) -> Result<(), WinError> {
    let name = wide(program);
    // SAFETY: the name ends in a zero.
    let update = unsafe { BeginUpdateResourceW(PCWSTR(name.as_ptr()), false) }
        .doing("opening a program to add its icon")?;
    let written = write(update, icon, about);
    // SAFETY: the handle is open, and this closes it either way.
    let ended = unsafe { EndUpdateResourceW(update, written.is_err()) };
    written.and(ended).doing("adding an icon to a program")
}

fn write(update: HANDLE, icon: &[u8], about: &About) -> windows::core::Result<()> {
    let put = |kind: usize, id: usize, bytes: &[u8]| {
        let (kind, id) = (PCWSTR(kind as *const u16), PCWSTR(id as *const u16));
        let length = bytes.len() as u32;
        // SAFETY: small numbers in place of names are what Windows calls integer
        // resources. The bytes are as long as stated.
        unsafe { UpdateResourceW(update, kind, id, LANGUAGE, Some(bytes.as_ptr().cast()), length) }
    };
    let (group, pictures) = icon_parts(icon);
    for (index, picture) in pictures.into_iter().enumerate() {
        put(ICON, index + 1, picture)?;
    }
    put(ICON_GROUP, 1, &group)?;
    put(VERSION, 1, &version_info(about))?;
    put(MANIFEST, 1, MANIFEST_TEXT.as_bytes())
}

/// An .ico file as a program holds it: the list of sizes, and each picture.
fn icon_parts(file: &[u8]) -> (Vec<u8>, Vec<&[u8]>) {
    const HEAD: usize = 6;
    const ENTRY: usize = 16;
    let count = usize::from(u16::from_le_bytes([file[4], file[5]]));
    let mut group = file[..HEAD].to_vec();
    let mut pictures = Vec::new();
    for (index, entry) in file[HEAD..].chunks_exact(ENTRY).take(count).enumerate() {
        let number = |at: usize| {
            u32::from_le_bytes([entry[at], entry[at + 1], entry[at + 2], entry[at + 3]]) as usize
        };
        let (length, start) = (number(8), number(12));
        pictures.push(&file[start..start + length]);
        // The same as in the file, but with the picture's number for its place.
        group.extend(&entry[..12]);
        group.extend((index as u16 + 1).to_le_bytes());
    }
    (group, pictures)
}

fn version_info(about: &About) -> Vec<u8> {
    let [major, minor, patch] = about.version;
    let high = u32::from(major) << 16 | u32::from(minor);
    let low = u32::from(patch) << 16;
    let fixed: Vec<u8> = [
        0xfeef_04bd, // the mark of this structure
        0x0001_0000, // its version
        high,
        low,
        high,
        low,
        0x3f,        // which flags count
        0,           // none is set
        0x0004_0004, // for Windows
        1,           // a program
        0,
        0,
        0,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect();

    let version = format!("{major}.{minor}.{patch}");
    let texts = [
        ("CompanyName", about.company),
        ("FileDescription", about.description),
        ("FileVersion", &version),
        ("InternalName", about.file_name),
        ("LegalCopyright", about.copyright),
        ("OriginalFilename", about.file_name),
        ("ProductName", about.product),
        ("ProductVersion", &version),
    ];
    let texts = texts.map(|(name, value)| {
        let value = wide(value);
        let bytes: Vec<u8> = value.iter().copied().flat_map(u16::to_le_bytes).collect();
        node(name, value.len(), true, &bytes, &[])
    });
    let table = node("040904b0", 0, true, &[], &texts);
    let strings = node("StringFileInfo", 0, true, &[], &[table]);
    let language: Vec<u8> = [LANGUAGE, 0x04b0].into_iter().flat_map(u16::to_le_bytes).collect();
    let translation = node("Translation", language.len(), false, &language, &[]);
    let files = node("VarFileInfo", 0, true, &[], &[translation]);
    node("VS_VERSION_INFO", fixed.len(), false, &fixed, &[strings, files])
}

/// A piece of version information: its length, a name, a value and what is in
/// it, each starting at a multiple of four bytes.
fn node(
    name: &str,
    value_length: usize,
    is_text: bool,
    value: &[u8],
    inside: &[Vec<u8>],
) -> Vec<u8> {
    let mut bytes = vec![0, 0];
    bytes.extend((value_length as u16).to_le_bytes());
    bytes.extend(u16::from(is_text).to_le_bytes());
    bytes.extend(wide(name).into_iter().flat_map(u16::to_le_bytes));
    for part in std::iter::once(value).chain(inside.iter().map(Vec::as_slice)) {
        bytes.resize(bytes.len().next_multiple_of(4), 0);
        bytes.extend(part);
    }
    let length = (bytes.len() as u16).to_le_bytes();
    bytes[..2].copy_from_slice(&length);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_is_taken_apart_and_its_pictures_numbered() {
        let entry = |size: u8, length: u32, start: u32| {
            let mut entry = vec![size, size, 0, 0, 1, 0, 32, 0];
            entry.extend(length.to_le_bytes());
            entry.extend(start.to_le_bytes());
            entry
        };
        let mut file = vec![0, 0, 1, 0, 2, 0];
        file.extend(entry(16, 3, 38));
        file.extend(entry(32, 2, 41));
        file.extend(b"abcde");
        let (group, pictures) = icon_parts(&file);
        assert_eq!(pictures, [b"abc".as_slice(), b"de"]);
        assert_eq!(group.len(), 6 + 2 * 14);
        assert_eq!(group[6 + 12..6 + 14], [1, 0]);
        assert_eq!(group[6 + 14 + 12..], [2, 0]);
    }

    #[test]
    fn version_information_nests_and_lines_up() {
        let about = About {
            product: "Thing",
            description: "Does things",
            company: "Nobody",
            copyright: "© Nobody",
            file_name: "thing.exe",
            version: [1, 2, 3],
        };
        let info = version_info(&about);
        assert_eq!(usize::from(u16::from_le_bytes([info[0], info[1]])), info.len());
        // The fixed part starts at the first multiple of four after the name.
        assert_eq!(info[40..44], 0xfeef_04bd_u32.to_le_bytes());
        let text: Vec<u16> =
            info.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
        assert!(String::from_utf16_lossy(&text).contains("Does things"));
    }
}
