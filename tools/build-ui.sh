# Compiles an app's screens and prints only what matters.
# Use: tools/build-ui.sh roomwright-console
source "$(dirname "$0")/env.sh"
CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-4} cargo build --offline -p "$1" 2>&1 |
    grep -vE '^\s+(Compiling|Downloaded|Checking)|^\s*\["E:|cargo:rerun|^Caused by|--- std|process didn' |
    sed '/^warning: unused workspace dependency/,/^help: consider removing/d' | head -"${LINES_WANTED:-120}"
