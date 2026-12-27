# Feature parity

What Roomwright does, measured against the classroom jobs that comparable
products cover. The reference behaviour comes from public documentation
(<https://classroomspy.com/help/index.html>, read 27 December 2026) and is
described here in our own words. Roomwright's design, icons and text are its own.

**Status:** `Planned` · `Built` (one part works, or nothing has tested it yet) ·
`Tested` (works with made-up students on one PC) · `Device` (works on a real student
PC) · `Not built`

A feature moves past `Built` only with a link to its evidence. A note that starts
with “Differs” means that Roomwright does the job in another way on purpose. The
[website](site) reads this list, so keep the tables in this shape.

## See the class

| ID | Feature | Milestone | Status | Evidence and notes |
|---|---|---|---|---|
| SEE-01 | Live screens of every connected PC in one window | 2 | Tested | `cargo xtask e2e --students 30`, [lesson tests](crates/rw-console/tests/lesson.rs) |
| SEE-02 | Seating plan matching the real room, plus a grid | 2 | Tested | [interface tests](apps/console/tests/interface.rs), [room tests](apps/console/src/room_tests.rs) |
| SEE-03 | Refresh interval, picture size and aspect ratio | 2 | Tested | [interface tests](apps/console/tests/interface.rs) |
| SEE-04 | Refresh now; pause updates | 2 | Tested | [interface tests](apps/console/tests/interface.rs), [lesson tests](crates/rw-console/tests/lesson.rs) |
| SEE-05 | Filter by group, or show connected PCs only | 2 | Tested | [interface tests](apps/console/tests/interface.rs), [room tests](apps/console/src/room_tests.rs) |
| SEE-06 | Choose one monitor or see all of them | 2 | Tested | [lesson tests](crates/rw-console/tests/lesson.rs) |
| SEE-07 | Full-screen wall | 2 | Built | F11. Nothing tests it yet |
| SEE-08 | Clear states: live, paused, offline, protected, nobody signed in | 2 | Tested | [room tests](apps/console/src/room_tests.rs) |
| SEE-09 | Save a screenshot | 2 | Tested | [interface tests](apps/console/tests/interface.rs), [lesson tests](crates/rw-console/tests/lesson.rs) |
| SEE-10 | Attention flags: hand up, off-list app, idle | 5 | Built | Raised hands show. Off-list apps and idling come with the rules |
| SEE-11 | Zoom one screen to its actual size | 3 | Built | In the close-up window. Nothing tests it yet |
| SEE-12 | PC name, signed-in user and connection state on every desk | 2 | Tested | [room tests](apps/console/src/room_tests.rs), [interface tests](apps/console/tests/interface.rs) |
| SEE-13 | Follow whoever is signed in when users switch | 2 | Tested | [agent tests](crates/rw-console/tests/agent.rs) |
| SEE-14 | Student cameras beside their screens | 8 | Planned | Differs: The student switches the camera on. The console can ask, never start it. Off unless allowed at install |
