<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/logo-dark.svg">
    <img src="docs/images/logo.svg" width="340" alt="Roomwright">
  </picture>
</h1>

<p align="center">
  <b>Run a computer lab from one screen.</b><br>
  Free, open source, and every program in it is written in Rust.
</p>

<p align="center">
  <a href="https://github.com/arunsanjeevms/Roomwright/releases/latest/download/RoomwrightSetup.exe"><b>Download for Windows</b></a>
  · <a href="https://roomwright.arunsanjeev.dev">Website</a>
  · <a href="https://github.com/arunsanjeevms/Roomwright/releases">All releases</a>
  · <a href="FEATURE_PARITY.md">Feature list</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/room-dark.svg">
    <img src="docs/images/room.svg" width="860" alt="A drawing of a classroom with twelve student screens. A student raises a hand. Then every screen asks for attention, the keyboards are locked, and the class answers a question.">
  </picture>
</p>

Roomwright shows a teacher every student PC in the room, laid out like the room
itself, and lets them help, talk to the class and get everyone's attention. It runs
on your own network, without an account or a cloud service.

> **Status: in development.** You can install the teacher console and try it with a
> practice class. The student program isn't in the installer yet, because it still
> has to be tested on real student PCs, and nothing here has been through a security
> review. Don't use it with a real class yet. [What works today](#what-works-today)
> says exactly where it is.

![The console: a seating plan with a live picture on every desk](site/src/shots/room.webp)

## Try it

1. Download [RoomwrightSetup.exe](https://github.com/arunsanjeevms/Roomwright/releases/latest/download/RoomwrightSetup.exe)
   and start it. It needs 64-bit Windows 10 or 11, but no administrator, because it
   installs only for your own Windows account.
2. Choose **Open the practice class**. 24 made-up students take their seats on your
   PC. They write, draw and play in programs of their own, and they react: help one
   with your mouse and keyboard, ask everyone a question, or call for eyes up. No
   real PC is involved, and nothing leaves yours.

Windows warns about the installer, because it isn't signed yet. Every
[release](https://github.com/arunsanjeevms/Roomwright/releases) lists the file's
SHA-256 checksum, so you can compare it, or you can [build it yourself](#build-it).

| To | Do this |
|---|---|
| Install without a window | `RoomwrightSetup.exe --silent`, and `--desktop-shortcut` for a shortcut |
| Update | Close Roomwright and start the newer installer |
| Remove it | Windows settings, Installed apps, Roomwright teacher console |
| Delete your room, settings and log too | Delete the folder `%LOCALAPPDATA%\Roomwright` afterwards |

## Why it is different

- **Students can always see it.** A tray icon shows that Roomwright is running and
  who can see the PC. A banner appears while a teacher looks closely, takes the
  mouse or locks the keyboard. The console can't switch either of them off.
- **Only enrolled PCs.** An administrator installs an enrolment file on each PC.
  After that, both sides accept only each other's keys. There is no class password
  to leak, and every connection is encrypted.
- **A crash never locks anyone out.** Locks belong to the connection. If the
  console closes, crashes or loses the network, the keyboard comes back by itself.
- **Some things are left out on purpose:** no keystroke logging, no hidden
  installation, no collecting of passwords, and no switching on of cameras or
  microphones from the console.

## What works today

| Area | State |
|---|---|
| Encrypted links, enrolment, finding PCs, reconnecting | Working, and tested with 30 student processes at once |
| Seating plan and grid with live pictures, groups, filters, names | Working |
| Close-up view, saving pictures, action log, settings | Working |
| Remote control, keyboard lock, eyes up, clipboard, key sequences | Working with made-up students. Needs testing with a real keyboard, on a second PC |
| Messages, questions with collected answers, hand-up button | Working |
| Student service, tray icon, banner and panel | Built. Needs testing on a second PC |
| Screen sharing, files, programs, sound, power, command line, recording, reports, name lists, missing hardware, what each PC is and has, a password and profile for each teacher | Working with made-up students, in the source here. They come with the next version |
| Rules for programs, websites, the internet, USB drives, printing and time | The same. What they change in Windows needs testing on a second PC |
| Installer for the teacher console, with a practice class | Working. The student program joins it after its tests on a second PC |
| Cameras, voice | Planned |

[FEATURE_PARITY.md](FEATURE_PARITY.md) lists every planned feature and its state.
[IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md) has the milestones and the reasons
behind the larger decisions.

## Build it

You need Windows 10 or 11, [Rust](https://rustup.rs) with the
`x86_64-pc-windows-gnu` toolchain, and Git Bash or PowerShell. You don't need
Visual Studio or a C compiler.

```bash
git clone https://github.com/arunsanjeevms/Roomwright
cd Roomwright
source tools/env.sh          # in PowerShell: . .\tools\env.ps1
cargo build
```

The `env` script builds a small stand-in for `dlltool`, which Rust's GNU target
needs, and puts it on the path of that one shell.

`cargo xtask dist` makes the installer, `dist/RoomwrightSetup.exe`.

### Try it on one PC

`target/debug/roomwright-console.exe --practice` opens the practice class.

To try the real student program as well, start the console with a folder of its own,
so that nothing else is touched:

```bash
target/debug/roomwright-console.exe --folder try/console
```

Choose **Add PCs** and save an enrolment file. Then start a made-up student, who
has a test picture instead of a real screen:

```bash
target/debug/roomwright-student.exe try --folder try/lab-01 --simulate 1 \
    --name LAB-01 --enrol room.rwenrol --listen 127.0.0.1:47811
```

Back in the console, add `127.0.0.1:47811` as the address. Give each further
student its own folder, number, name and port.

## Test it

```bash
cargo test --workspace                # everything
cargo xtask e2e --students 30         # one console and 30 student processes
```

Some tests are ignored unless you ask for them. Two open windows of the real
console for a few seconds. Three change the PC itself: they lock its keyboard and
mouse, replace what is on the clipboard, and put a file into the Recycle Bin. Those
belong on a PC you can spare.

After `cargo xtask dist`, `tools/check-setup.ps1` installs, updates, closes and
removes Roomwright with the finished installer, and checks that nothing is left.

[TEST_REPORT.md](TEST_REPORT.md) has the latest results, and what isn't tested yet.

## How it is put together

| Folder | What it holds |
|---|---|
| `crates/rw-proto` | The messages both sides understand |
| `crates/rw-link` | Encrypted connections, enrolment and finding PCs |
| `crates/rw-media` | Screen capture, changed-tile JPEG and H.264 |
| `crates/rw-policy` | Rules for apps, websites, time limits and schedules |
| `crates/rw-terminal` | What a command line shows, worked out without a window |
| `crates/rw-store` | Settings and the action log |
| `crates/rw-win` | Everything asked of Windows, including most of the `unsafe` code |
| `crates/rw-console`, `crates/rw-student` | What each side does, without any windows |
| `crates/rw-ui`, `rw-console-ui`, `rw-student-ui` | The look, the icons and the windows |
| `apps/console`, `apps/student`, `apps/setup` | The programs and the installer |
| `site` | The website, made with React |
| `xtask` | Chores such as the 30-student test and packing the installer |

## Use it responsibly

Roomwright can show and control other people's PCs. Use it only on PCs that you or
your school own and have enrolled, tell the people who use them, and follow the
privacy rules where you are.

If you find a security problem, please don't describe it in public. Open an issue
that only asks for a private way to report one.

## Licence

Roomwright is free software under the
[GNU General Public License, version 3 or later](LICENSE). The windows are made with
[Slint](https://slint.dev). The lettering is
[Atkinson Hyperlegible Next](crates/rw-ui/ui/fonts/OFL.txt), under the SIL Open Font
License.
