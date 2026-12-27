# Test report

What was tested, on what, and what came out. Failures and gaps are listed too.
Everything here ran on 28 December 2026 with version 0.2.0, on one PC: Windows 11 Pro
(build 26300), a processor with 8 threads and 15.6 GB of memory. **Nothing has been
tested on a second PC or by a real class yet.**

## Automated tests

`cargo test --workspace` runs them. All 459 passed.

| Part | Tests |
|---|---|
| Messages both sides understand (`rw-proto`) | 17 |
| Encrypted connections, enrolment, finding PCs (`rw-link`) | 28 |
| Pictures of the screen (`rw-media`) | 128, of which 6 capture this PC's real screen |
| Rules, schedules and time limits (`rw-policy`) | 119 |
| Settings and the action log (`rw-store`) | 10 |
| What is asked of Windows (`rw-win`) | 29, and 2 ignored |
| The student's side without windows (`rw-student`) | 5 |
| The console's side without windows (`rw-console`) | 29, most of them with a console and students connected to each other |
| The student's program and windows (`roomwright-student`) | 13 |
| The console and its windows (`roomwright-console`) | 77, and 1 ignored |
| The installer (`roomwright-setup`) | 4 |

The interface tests also ran 15 times more, three copies at once beside two other test
programs, to find what goes wrong only on a busy PC. That is how the first point below
was found.

Three tests are ignored unless you ask for them:

| Test | Result |
|---|---|
| Opens the real console and asks all its windows to close, as Task Manager does | Passed |
| Locks the real keyboard and mouse | Not run. It waits for a PC we can spare |
| Replaces what is on the clipboard | Not run, for the same reason |

`cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --check` found
nothing.

### Found and fixed in 0.2.0

- **A student PC that had dropped off could show its last picture as live.** A picture
  still being decoded could arrive after the news that the connection had ended. Every
  connection now has a number, and pictures from an ended one are thrown away. A test
  replays such a late picture.
- **A message that stays open could become impossible to take away** when the console
  was restarted in the meantime. It now belongs to the connection: without its teacher,
  the student can close it.
- **A half-finished answer was lost** when a message that has to stay went in front of
  the question. It now waits.
- **The zoom buttons covered the last desk** in a full room. They moved to the bottom bar.
- **The practice class took 2.4 seconds to fill.** Its students now arrive side by side,
  in about 0.6 seconds.

### Found and fixed in 0.1.0

- **The console could run on without a window.** Ending it from outside, for example
  with `taskkill`, closed a hidden window that its event loop depends on. The program
  then stayed in memory, and Roomwright could neither be opened again nor updated. The
  same was possible for the installer and the student's banner. All three now protect
  that window.
- **The practice class opened with desks too small for pictures**, because their size
  was worked out before the window had its own. The desks now follow the window.
- **Windows could open the console partly below the edge of the screen.** It now opens
  in the middle, or maximised where there is too little room, and later comes back
  where it was.

### Known to fail now and then

`rw-media`: `a_resting_pointer_is_drawn_around_its_tip` failed once in a full run and
then passed 29 times in a row, alone and beside the other tests. It draws one of
Windows' own mouse pointers and counts the pixels that changed. The cause isn't known.
The test now says which pointer it was, so that the next failure tells more.

## Thirty students

`cargo run --release -p xtask -- e2e --students 30 --release` starts one console core
and 30 student programs, each a process of its own with a made-up screen, all on this
PC and connected through its own network address.

| What | Result |
|---|---|
| All 30 programs started | 6.0 s |
| Everyone enrolled and connected | 0.30 s |
| First picture from everyone | 73 ms |
| Pictures from each PC, with one a second wanted | 0.98 a second |
| Console core: processor | 0.2% of this PC |
| Console core: most memory | 21 MB |
| One student: processor | 0.08% of this PC |
| One student: most memory | 8 MB |
| Everyone locked, with eyes up | 2.5 ms, the middle one of 21 times |
| Everyone released | 2.1 ms, the middle one of 21 times |
| A question delivered to everyone | 1.9 ms, the middle one of 21 times |
| 3 students killed and started again | Back after 0.14 s |
| A console that isn't enrolled | Refused |
| A PC that isn't enrolled | Refused |
| Everyone closed cleanly | 0.18 s |

The laptop ran on its battery, where Windows held the processor at about three
quarters of its speed. Version 0.1.0, probably measured on mains power, needed about
half as long for most of this: 0.14 s until everyone was connected, 39 ms for the
first pictures, 1.4 ms for the lock.

What this does not measure: a real network, real screen capture on 30 PCs, a real
keyboard lock, and drawing the console's windows.

## Performance targets

| Target | Result |
|---|---|
| A wall of 30 students at one picture a second takes the console less than 15% of the processor and 500 MB | The core takes 0.2% and 21 MB. The whole practice class, which also draws the windows and 24 made-up screens, took 2.8% and 338 MB |
| A close-up at 1080p shows at least 15 pictures a second | Not measured from end to end yet |
| An idle student PC spends less than 3% of its processor | 0.08% with a made-up screen. Not measured with a real one |

## The installer

`tools/check-setup.ps1` runs the finished `RoomwrightSetup.exe` on this PC. All 25
checks passed:

| Step | What was checked |
|---|---|
| Install without a window | It succeeds. Exactly three files, two shortcuts and one entry under "Installed apps" appear. Nothing appears on the desktop unless asked for. An unknown option is refused |
| Practice class | It opens from the installed copy with its whole window in view, and ends when all its windows are asked to close. Its temporary folders disappear with it |
| Update while it is open | Refused, without changing or leaving anything |
| Update in the installer's window | The desktop shortcut can be refused, the update runs, and the window closes. Asking it to close from outside works too |
| Remove | Files, shortcuts and the entry are gone. The data folder is exactly as it was |

It isn't signed, so Windows warns about it. It has only been tried on Windows 11.

## Not tested yet

| What | Why |
|---|---|
| Keyboard lock, remote mouse and keyboard, and clipboard on a real PC | They would disturb whoever uses this one. They need the second PC |
| The student service installed as a real Windows service | It needs an administrator, on the second PC |
| Screen capture after an administrator prompt, a sign-in screen or a user switch | Tested only with a made-up capture that fails in the same ways |
| Windows 10 | There is no PC with it here |
| Screens at 100, 125 and 200% scaling, compared with approved pictures | The comparison isn't built yet |
| Several hours without a pause | Planned for milestone 8 |
| An independent security review | Recommended before any use with a class |
