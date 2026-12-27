# Rebuilds and draws the console's windows. Use: tools/shots.sh <folder> [name filter]
source "$(dirname "$0")/env.sh"
CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-4} cargo build --offline -p roomwright-console --example shots 2>&1 |
    grep -vE '^\s+(Compiling|Downloaded|Checking)|^\s*\["E:|cargo:rerun|^Caused by|--- std|process didn' |
    sed '/^warning: unused workspace dependency/,/^help: consider removing/d' | head -80
./target/debug/examples/shots.exe "$@"
