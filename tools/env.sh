# Prepares this shell for building Roomwright. Usage: source tools/env.sh
#
# rustc needs a `dlltool`, and the one bundled with Rust's GNU toolchain needs an
# assembler that isn't bundled. This builds our small replacement and puts it
# first on PATH. Nothing outside the project folder changes.
_rw_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
_rw_bin="$_rw_root/target/tools/release"
(cd "$_rw_root/tools/dlltool" && cargo build --quiet --release --locked --target-dir "$_rw_root/target/tools") \
  && case ":$PATH:" in *":$_rw_bin:"*) ;; *) export PATH="$_rw_bin:$PATH" ;; esac
unset _rw_root _rw_bin
