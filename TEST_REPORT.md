# Test report

What was tested, on what, and what came out. Failures and gaps are listed too.
Everything here ran on 28 December 2026 with version 0.1.0, on one PC: Windows 11 Pro
(build 26300), a processor with 8 threads and 15.6 GB of memory. **Nothing has been
tested on a second PC or by a real class yet.**

## Automated tests

`cargo test --workspace` runs them. All 423 passed.

| Part | Tests |
|---|---|
| Messages both sides understand (`rw-proto`) | 17 |
| Encrypted connections, enrolment, finding PCs (`rw-link`) | 28 |
| Pictures of the screen (`rw-media`) | 128, of which 6 capture this PC's real screen |
| Rules, schedules and time limits (`rw-policy`) | 119 |
| Settings and the action log (`rw-store`) | 10 |
| What is asked of Windows (`rw-win`) | 29, and 2 ignored |
| The student's side without windows (`rw-student`) | 5 |
| The console's side without windows (`rw-console`) | 25, most of them with a console and students connected to each other |
| The student's program and windows (`roomwright-student`) | 12 |
| The console and its windows (`roomwright-console`) | 46, and 1 ignored |
| The installer (`roomwright-setup`) | 4 |

Three tests are ignored unless you ask for them:

| Test | Result |
|---|---|
| Opens the real console and asks all its windows to close, as Task Manager does | Passed |
| Locks the real keyboard and mouse | Not run. It waits for a PC we can spare |
| Replaces what is on the clipboard | Not run, for the same reason |

`cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --check` found
nothing.

### Found and fixed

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
