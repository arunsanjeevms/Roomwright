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
