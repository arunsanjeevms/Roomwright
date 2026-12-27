# Implementation plan

Read this first when picking the work up again. It records what was agreed, where
things stand, and what was learned on the way. Features and their status are in
[FEATURE_PARITY.md](FEATURE_PARITY.md).

## What was agreed

- **Product:** Roomwright, an original classroom-management suite for Windows. It
  covers the jobs comparable products do, with its own name, design, icons and
  wording. Nothing is copied from another product's interface, text or artwork.
- **Result:** one installer, `RoomwrightSetup.exe`, for both the teacher console
  and the student client, with a silent mode.
- **Guide:** an illustrated user guide that covers every feature: what it is for,
  how to use it, and a screenshot. Screenshots come from the real app with made-up
  students and simulated screens. The installer includes the guide, and the Help
  menu opens it.
- **Layout:** the console is built around a seating plan.
- **Reach:** one school's LAN, subnets and VPN. No internet relay.
- **Reference:** public documentation only. Other products' installers and archives
  are never opened, taken apart or committed.
- **Licence:** GPL-3.0-or-later. Anyone who passes on a changed version has to
  share its source, which also makes a hidden variant harder to keep hidden.

## Rules for working on this PC

- Disruptive actions (locking input, power, policies, services) run for real only
  on the second Windows PC, which the owner still has to name. Here they are
  always dry runs.
- Never save or view a capture of the real desktop. Use the test pattern.
- There is no C compiler, so every dependency must be pure Rust.
- Memory is short. Run at most two heavy builds at once, with a few jobs each.

## Building

```bash
source tools/env.sh        # Git Bash
. .\tools\env.ps1          # PowerShell
cargo test --workspace
```

The `env` script is needed because rustc's GNU target calls `dlltool`, and the
copy that ships with Rust needs an assembler that doesn't. `tools/dlltool` is a
small replacement that writes the import libraries itself.
