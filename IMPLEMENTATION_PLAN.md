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
- **Releases on the way:** the first ones installed only the teacher console with a
  practice class. Since 0.3.0 the student client is in the installer too, marked as
  still being tested until it has passed [its checks](STUDENT_PC_CHECKS.md) on a second
  PC.
- **Guide:** an illustrated user guide in [guide/](guide/README.md) that covers every
  feature: what it is for, how to use it, and a screenshot. Screenshots come from the
  real app with made-up students and simulated screens. The installer includes the
  guide, and the Help menu opens it. `tools/guide` makes the page and checks the
  chapters against the program.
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

## Milestones

| # | Build | Done when | State |
|---|---|---|---|
| 0 | Repository, documents, technical checks | Each check has a recorded result | Two checks need the second PC |
| 1 | Protocol, rules engine, storage, enrolment, encrypted links | 30 student processes connect here, an unenrolled console is refused, dropped links recover | Done: `cargo xtask e2e --students 30` |
| 2 | Capture, live seating plan, groups, filters, student notices | A 30-student wall runs within the performance targets | Done with made-up students: [TEST_REPORT.md](TEST_REPORT.md) |
| 3 | Full view, remote control, input lock, eyes up, clipboard, messages, questions | Works on the second PC, including automatic unlock | Built and tested with made-up students. The second PC is missing |
| 4 | Screen sharing; sending, collecting and deleting files | One share reaches many students; a broken transfer resumes | Done with made-up students |
| 5 | App and website rules, device limits, power, time limits, presets, schedules | Rules hold with the console closed and are gone after uninstall | Built and tested with made-up students. The uninstaller takes the rules back, tested with a made-up Windows |
| 6 | Recording, reports, exports | A scheduled recording plays back; exports match the data | Done with made-up students |
| 7 | Several teachers, roles, roster import and export, an alarm for missing hardware, system report, remote command line, Remote Desktop servers | One teacher holds control at a time; roles are enforced on the student PC | Roles, the command line, name lists, several teachers, their passwords and profiles, the hardware alarm and the system report are done |
| 8 | Voice, student-started cameras, cloud storage, shared database, event feed | Each works end to end with a test service | Voice and cameras are done with made-up voices and pictures. No real microphone or camera has been used yet. Storage and events are done with made-up servers on this PC, not with a real provider. The shared database is done, and was tried with a real PostgreSQL on this PC |
| 9 | Installer, illustrated guide, long runs, DPI checks, performance, final documents | Install, upgrade and uninstall pass on the second PC; the guide covers every built feature | The installer has both halves and the guide. The student half still needs its checks on a real PC. Pictures to compare with and long runs are missing |

## Releasing

1. Raise the version in `Cargo.toml`, and in `site/src/measured.ts` for the website.
2. `cargo xtask dist` builds `dist/RoomwrightSetup.exe` and its SHA-256 checksum.
3. `tools/check-setup.ps1` installs that very file, opens the practice class, updates,
   closes and uninstalls, and checks that nothing is left behind.
   `tools/check-student.ps1` does it for a student PC, on one that is for tests.
4. In `FEATURE_PARITY.md`, change `Next` to `Tested`.
5. Create a GitHub release with both files. The website's download button always
   leads to the newest release, so its file name has to stay `RoomwrightSetup.exe`.

The website is built from `site/` and `guide/`, and published by GitHub Actions whenever
one of them, or the feature list that it shows, changes on `main`.

## Technical checks

| Question | Result |
|---|---|
| Do Slint, `windows` and `snow` build without a C compiler? | **Yes**, with `tools/dlltool`. Checked 27 December 2026 |
| Does Slint cover context menus, several windows and off-screen rendering? | **Yes.** The interface tests drive the real windows off-screen |
| Does capture recover after a UAC or sign-in screen? | Needs the second PC |
| Do Edge and Chrome obey URL lists on PCs that aren't domain-joined? | Needs the second PC |
| Is Media Foundation H.264 available and fast enough? | **Yes.** At 1080p a picture takes about 9 ms to encode and 23 ms to decode here. Editions of Windows marked “N” don't have it, so JPEG stays as the fallback |

## Decisions made on the way

- **Finding PCs** uses a small question-and-answer protocol over UDP instead of
  mDNS. A PC only answers consoles it is enrolled with, so a scan reveals nothing.
- **The keyboard lock** is a pair of low-level hooks owned by the agent's process.
  Windows removes them when that process ends, so nothing can leave a PC locked.
  It doesn't hold while a program with administrator rights is in front.
- **The service and the agent** talk through two pipes that only the agent
  inherits, so there is no named endpoint that another program could open.

## Performance targets

- 30-student wall at 1 picture per second: under 15% CPU and 500 MB on the console.
- Full view: at least 15 pictures per second at 1080p.
- Idle student client: under 3% CPU.
