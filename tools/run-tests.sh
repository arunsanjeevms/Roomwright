# Builds the tests of some packages once, then runs the test programs side by
# side. Use: tools/run-tests.sh <package>... [-- <test program arguments>]
source "$(dirname "$0")/env.sh"
packages=()
while [ $# -gt 0 ] && [ "$1" != "--" ]; do packages+=(-p "$1"); shift; done
[ "$1" = "--" ] && shift
out=$(mktemp -d)
CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-5} cargo test --offline --no-run "${packages[@]}" --message-format=json 2>"$out/cargo" |
    python -I -c '
import sys, json
for line in sys.stdin:
    try: m = json.loads(line)
    except ValueError: continue
    if m.get("reason") == "compiler-message" and m["message"]["level"] in ("error", "warning"):
        print(m["message"]["rendered"], file=sys.stderr)
    if m.get("reason") == "compiler-artifact" and m.get("executable") and m["profile"]["test"]:
        print(m["target"]["name"], m["executable"])' >"$out/programs" 2>"$out/messages"
head -c 12000 "$out/messages"
if ! grep -q Finished "$out/cargo"; then grep -A 5 '^error' "$out/cargo" | head -30; echo "BUILD FAILED"; exit 1; fi
running=0; number=0
while read -r name program; do
    number=$((number + 1))
    (
        timeout "${TEST_LIMIT:-100}" "$(cygpath -u "${program%$'\r'}")" "$@" >"$out/$number" 2>&1
        echo "== $name: exit $?" >>"$out/$number"
    ) &
    running=$((running + 1))
    if [ $running -ge "${TEST_PROGRAMS:-4}" ]; then wait -n; running=$((running - 1)); fi
done <"$out/programs"
wait
for file in $(seq 1 $number); do grep -vE '\.\.\. ok$|^$|^running' "$out/$file" | tail -40; done
rm -r "$out"
