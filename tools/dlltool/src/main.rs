//! A stand-in for binutils' `dlltool`, covering only the way rustc calls it.
//!
//! The copy bundled with Rust's GNU toolchain runs an assembler that isn't
//! bundled, so it fails unless MinGW is installed. This one writes the import
//! library itself, which keeps the workspace buildable with Rust alone.
//!
//! rustc treats anything on stderr as a failure, so stay silent on success.

use std::{
    env,
    ffi::OsString,
    fs::File,
    io::{BufWriter, Write},
    path::PathBuf,
    process::ExitCode,
};

use implib::{Flavor, ImportLibrary, MachineType, def::ModuleDef};

struct Args {
    def: PathBuf,
    dll: String,
    out: PathBuf,
    machine: MachineType,
}

fn parse_args(mut args: impl Iterator<Item = OsString>) -> Result<Args, String> {
    let (mut def, mut dll, mut out, mut machine) = (None, None, None, None);
    while let Some(flag) = args.next() {
        let flag = flag.to_string_lossy().into_owned();
        let mut value = || args.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "-d" => def = Some(PathBuf::from(value()?)),
            "-l" => out = Some(PathBuf::from(value()?)),
            "-D" => {
                let name = value()?.into_string().map_err(|_| "the DLL name is not Unicode")?;
                dll = Some(name);
            }
            "-m" => {
                machine = Some(match value()?.to_str() {
                    Some("i386:x86-64") => MachineType::AMD64,
                    Some("arm64") => MachineType::ARM64,
                    other => return Err(format!("unsupported machine {other:?}")),
                });
            }
            // The assembler's flags and temporary file names. Neither applies.
            "-f" | "--temp-prefix" => {
                value()?;
            }
            "--no-leading-underscore" => {}
            other => return Err(format!("unsupported option {other}")),
        }
    }
    Ok(Args {
        def: def.ok_or("missing -d")?,
        dll: dll.ok_or("missing -D")?,
        out: out.ok_or("missing -l")?,
        machine: machine.ok_or("missing -m")?,
    })
}

/// FNV-1a. It only has to tell import libraries apart, and to give the same
/// answer for the same input so that builds are repeatable.
fn content_id(parts: [&[u8]; 2]) -> u128 {
    let mut hash = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128;
    for part in parts {
        for &byte in part.iter().chain(&[0]) {
            hash = (hash ^ u128::from(byte)).wrapping_mul(0x0100_0000_0000_0000_0000_013b);
        }
    }
    hash
}

fn run() -> Result<(), String> {
    let args = parse_args(env::args_os().skip(1))?;
    let text = std::fs::read_to_string(&args.def)
        .map_err(|e| format!("cannot read {}: {e}", args.def.display()))?;

    let source = format!("LIBRARY \"{}\"\n{text}", args.dll);
    let mut def = ModuleDef::parse(&source, args.machine)
        .map_err(|e| format!("cannot parse {}: {e}", args.def.display()))?;
    // Use the name exactly as given, without the parser's default extension.
    def.import_name = args.dll.clone();

    let id = content_id([args.dll.as_bytes(), text.as_bytes()]);
    let file = File::create(&args.out)
        .map_err(|e| format!("cannot create {}: {e}", args.out.display()))?;
    let mut writer = BufWriter::new(file);
    ImportLibrary::from_def(def, args.machine, Flavor::Gnu)
        .with_gnu_import_id(id)
        .write_to(&mut writer)
        .and_then(|()| writer.flush())
        .map_err(|e| format!("cannot write {}: {e}", args.out.display()))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("dlltool: {message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Args, String> {
        parse_args(args.iter().map(OsString::from))
    }

    #[test]
    fn accepts_the_command_line_rustc_uses() {
        let args = parse(&[
            "-d", "a b.def", "-D", "kernel32.dll", "-l", "out.lib", "-m", "i386:x86-64", "-f",
            "--64", "--no-leading-underscore", "--temp-prefix", "kernel32.dll",
        ])
        .unwrap();
        assert_eq!(args.dll, "kernel32.dll");
        assert_eq!(args.def, PathBuf::from("a b.def"));
        assert_eq!(args.machine, MachineType::AMD64);
    }

    #[test]
    fn refuses_what_it_does_not_understand() {
        assert!(parse(&["--kill-at"]).is_err());
        assert!(parse(&["-d", "x.def"]).is_err());
        assert!(parse(&["-m", "i386"]).is_err());
        assert!(parse(&["-d"]).is_err());
    }

    #[test]
    fn ids_depend_on_both_the_dll_and_its_exports() {
        let id = content_id([b"a.dll", b"f"]);
        assert_eq!(id, content_id([b"a.dll", b"f"]));
        assert_ne!(id, content_id([b"b.dll", b"f"]));
        assert_ne!(id, content_id([b"a.dllf", b""]));
    }
}
