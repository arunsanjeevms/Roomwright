# Feature parity

What Roomwright does, measured against the classroom jobs that comparable
products cover. The reference behaviour comes from public documentation
(<https://classroomspy.com/help/index.html>, read 27 December 2026) and is
described here in our own words. Roomwright's design, icons and text are its own.

**Status:** `Planned` · `Built` (one part works, or nothing has tested it yet) ·
`Next` (like `Tested`, but newer than the version you can download) · `Tested` (works
with made-up students on one PC) · `Device` (also works after installing it on a real
Windows 11 and Windows Server) · `Not built`

What is seen on real Windows PCs is seen by `cargo xtask real`. The PCs are virtual ones
that GitHub lends out, with one screen, no loudspeakers and nobody in front of them.

A feature moves past `Built` only with a link to its evidence. A note that starts
with “Differs” means that Roomwright does the job in another way on purpose. The
[website](site) reads this list, so keep the tables in this shape.

## See the class

| ID | Feature | Milestone | Status | Evidence and notes |
|---|---|---|---|---|
| SEE-01 | Live screens of every connected PC in one window | 2 | Device | `cargo xtask e2e --students 30`, [lesson tests](crates/rw-console/tests/lesson.rs). Seen on [real Windows PCs](xtask/src/real.rs) |
| SEE-02 | Seating plan matching the real room, plus a grid | 2 | Tested | [interface tests](apps/console/tests/interface.rs), [room tests](apps/console/src/room_tests.rs) |
| SEE-03 | Refresh interval, picture size and aspect ratio | 2 | Tested | [interface tests](apps/console/tests/interface.rs) |
| SEE-04 | Refresh now; pause updates | 2 | Tested | [interface tests](apps/console/tests/interface.rs), [lesson tests](crates/rw-console/tests/lesson.rs) |
| SEE-05 | Filter by group, or show connected PCs only | 2 | Tested | [interface tests](apps/console/tests/interface.rs), [room tests](apps/console/src/room_tests.rs) |
| SEE-06 | Choose one monitor or see all of them | 2 | Tested | [lesson tests](crates/rw-console/tests/lesson.rs) |
| SEE-07 | Full-screen wall | 2 | Tested | F11. [interface tests](apps/console/tests/interface.rs) |
| SEE-08 | Clear states: live, paused, offline, protected, nobody signed in | 2 | Tested | [room tests](apps/console/src/room_tests.rs) |
| SEE-09 | Save a screenshot | 2 | Tested | [interface tests](apps/console/tests/interface.rs), [lesson tests](crates/rw-console/tests/lesson.rs) |
| SEE-10 | Attention flags: hand up, off-list app, idle | 5 | Tested | Raised hands, idling and whatever the rules stopped, longest wait first. [interface tests](apps/console/tests/interface/rules.rs), [room tests](apps/console/src/room_tests.rs) |
| SEE-11 | Zoom one screen to its actual size | 3 | Tested | In the close-up window. [interface tests](apps/console/tests/interface.rs) |
| SEE-12 | PC name, signed-in user and connection state on every desk | 2 | Tested | [room tests](apps/console/src/room_tests.rs), [interface tests](apps/console/tests/interface.rs) |
| SEE-13 | Follow whoever is signed in when users switch | 2 | Tested | [agent tests](crates/rw-console/tests/agent.rs) |
| SEE-14 | Student cameras beside their screens | 8 | Tested | Differs: The student switches the camera on. The console can ask, never start it. Off unless allowed at install. The student sees the same picture, which is left out of recordings and shared screens. [camera tests](crates/rw-console/tests/camera.rs), [interface tests](apps/console/tests/interface/camera.rs). Only made-up cameras so far, no real one |

## Help a student

| ID | Feature | Milestone | Status | Evidence and notes |
|---|---|---|---|---|
| HLP-01 | Full view with quality and scaling options | 3 | Tested | [interface tests](apps/console/tests/interface.rs) |
| HLP-02 | Remote keyboard and mouse | 3 | Device | [interface tests](apps/console/tests/interface.rs), [help tests](crates/rw-console/tests/help.rs). Seen on [real Windows PCs](xtask/src/real.rs) |
| HLP-03 | Lock the student's own keyboard and mouse | 3 | Device | The lock ends with the connection. [interface tests](apps/console/tests/interface.rs), [help tests](crates/rw-console/tests/help.rs). Seen on [real Windows PCs](xtask/src/real.rs), but not with a keyboard that somebody touches |
| HLP-04 | Blank the student's screen ("eyes up"), with your own text | 3 | Device | [interface tests](apps/console/tests/interface.rs), [help tests](crates/rw-console/tests/help.rs), [student window tests](apps/student/tests/windows.rs). Seen on [real Windows PCs](xtask/src/real.rs), also above an open Start menu |
| HLP-05 | Shared clipboard | 3 | Device | Differs: off until the teacher turns it on for that session. [interface tests](apps/console/tests/interface.rs), [help tests](crates/rw-console/tests/help.rs). Seen on [real Windows PCs](xtask/src/real.rs) |
| HLP-06 | Send key combinations and saved key sequences | 3 | Device | Ctrl+Alt+Del only where Windows policy already allows it. [interface tests](apps/console/tests/interface.rs), [help tests](crates/rw-console/tests/help.rs). Seen on [real Windows PCs](xtask/src/real.rs) |

## Talk

| ID | Feature | Milestone | Status | Evidence and notes |
|---|---|---|---|---|
| TLK-01 | Message one, several or all students | 3 | Device | [interface tests](apps/console/tests/interface.rs), [help tests](crates/rw-console/tests/help.rs), [student window tests](apps/student/tests/windows.rs). Seen on [real Windows PCs](xtask/src/real.rs) |
| TLK-02 | Ask a question and collect answers | 3 | Tested | [interface tests](apps/console/tests/interface.rs), [help tests](crates/rw-console/tests/help.rs), [student window tests](apps/student/tests/windows.rs) |
| TLK-03 | Reusable messages and history | 3 | Tested | The list of what was sent lasts for the lesson. The words stay in the action log. [interface tests](apps/console/tests/interface.rs) |
| TLK-04 | Keep a message open, lock input meanwhile, withdraw it | 3 | Tested | [interface tests](apps/console/tests/interface.rs), [help tests](crates/rw-console/tests/help.rs), [student window tests](apps/student/tests/windows.rs) |
| TLK-05 | Hand-up button for students | 3 | Tested | [student window tests](apps/student/tests/windows.rs), [room tests](apps/console/src/room_tests.rs) |
| TLK-06 | Teacher's voice to the class | 8 | Tested | The console shows who hears it and whose sound is off. [voice tests](crates/rw-console/tests/voice.rs), [interface tests](apps/console/tests/interface/voice.rs). Only made-up voices so far, no real microphone |
| TLK-07 | Voice with one student | 8 | Tested | Differs: The student must accept, and a banner stays up while it is live. [voice tests](crates/rw-console/tests/voice.rs), [interface tests](apps/console/tests/interface/voice.rs), [student window tests](apps/student/tests/windows.rs). Only made-up voices so far |
| TLK-08 | Record a voice conversation | 8 | Tested | Differs: Only while a call the student accepted is live. A WAV file with the teacher left and the student right, or encrypted. [voice tests](crates/rw-console/tests/voice.rs), [interface tests](apps/console/tests/interface/voice.rs), [sound file tests](crates/rw-record/src/sound.rs) |

## Share

| ID | Feature | Milestone | Status | Evidence and notes |
|---|---|---|---|---|
| SHR-01 | Show the teacher's screen to all or some students | 4 | Tested | Roomwright itself is left out of the picture. [interface tests](apps/console/tests/interface/share.rs), [share tests](crates/rw-console/tests/share.rs) |
| SHR-02 | Show one student's screen to the others | 4 | Tested | The student is told as long as the class can see it. [interface tests](apps/console/tests/interface/share.rs), [share tests](crates/rw-console/tests/share.rs) |
| SHR-03 | Full screen or window, closable or not | 4 | Tested | [interface tests](apps/console/tests/interface/share.rs), [share tests](crates/rw-console/tests/share.rs), [student window tests](apps/student/tests/windows.rs) |
| SHR-04 | Lock input during a share | 4 | Tested | [interface tests](apps/console/tests/interface/share.rs), [share tests](crates/rw-console/tests/share.rs). Not tried on a real keyboard yet |
| SHR-05 | Let a student save a picture of the share, or take control | 4 | Tested | The teacher allows each. A student who may use the teacher's mouse can't click in Roomwright itself. [interface tests](apps/console/tests/interface/share.rs), [share tests](crates/rw-console/tests/share.rs), [student window tests](apps/student/tests/windows.rs) |

## Files

| ID | Feature | Milestone | Status | Evidence and notes |
|---|---|---|---|---|
| FIL-01 | Send files to a chosen folder, with conflict handling | 4 | Device | Drop them on a desk or on the whole class. [interface tests](apps/console/tests/interface/files.rs), [file tests](crates/rw-console/tests/files.rs). Seen on [real Windows PCs](xtask/src/real.rs) |
| FIL-02 | Open or run a file after sending | 4 | Tested | Running needs the Admin role. [interface tests](apps/console/tests/interface/files.rs), [file tests](crates/rw-console/tests/files.rs). Not tried on a real student PC yet |
| FIL-03 | Collect files by name or pattern, sorted by PC or student | 4 | Device | [interface tests](apps/console/tests/interface/files.rs), [file tests](crates/rw-console/tests/files.rs). Seen on [real Windows PCs](xtask/src/real.rs) |
| FIL-04 | Resume after a dropout; speed limit; cancel | 4 | Tested | A PC that was away gets its files when it is back. [interface tests](apps/console/tests/interface/files.rs), [file tests](crates/rw-console/tests/files.rs), `cargo xtask e2e --students 30` |
| FIL-05 | Find, then copy or delete files on student PCs | 4 | Device | Deleting needs the Admin role, and files go to the Recycle Bin. Students are told. [interface tests](apps/console/tests/interface/files.rs), [file tests](crates/rw-console/tests/files.rs). Seen on [real Windows PCs](xtask/src/real.rs) |

## Rules

| ID | Feature | Milestone | Status | Evidence and notes |
|---|---|---|---|---|
| RUL-01 | Apps: allow all, block some, allow only some, block all | 5 | Device | What is open already gets a minute, so that students can save. Windows itself always works. [guard tests](crates/rw-student/src/guard.rs), [interface tests](apps/console/tests/interface/rules.rs). Seen on [real Windows PCs](xtask/src/real.rs) |
| RUL-02 | Websites: same four modes, by domain and path | 5 | Device | Pages are read and closed in Edge, Chrome, Brave and Firefox, which are tested as they are. The browsers get the list as well; Firefox reads it when it starts. [guard tests](crates/rw-student/src/guard.rs), [interface tests](apps/console/tests/interface/rules.rs). Seen on [real Windows PCs](xtask/src/real.rs): Edge, Chrome and Firefox obey the list on PCs without a domain |
| RUL-03 | Block pages by keyword | 5 | Tested | Differs: looks at the title of a page, not at everything in it. [guard tests](crates/rw-student/src/guard.rs), [interface tests](apps/console/tests/interface/rules.rs). Not tried on a real student PC yet |
| RUL-04 | Cut internet access entirely | 5 | Device | The school's own network stays, and so does this console. A web proxy inside that network would still lead out. [rules tests](crates/rw-console/tests/rules.rs), [interface tests](apps/console/tests/interface/rules.rs). Seen on [real Windows PCs](xtask/src/real.rs) |
| RUL-05 | Import and export lists | 5 | Tested | Plain text, one entry on each line. [interface tests](apps/console/tests/interface/rules.rs) |
| RUL-06 | Pause rules without losing them | 5 | Tested | [rules tests](crates/rw-console/tests/rules.rs), [interface tests](apps/console/tests/interface/rules.rs) |
| RUL-07 | Limit USB storage, optical drives, printing, Task Manager | 5 | Tested | Through standard Windows policy, taken back when the rules end. [rules tests](crates/rw-console/tests/rules.rs), [interface tests](apps/console/tests/interface/rules.rs). The settings are seen on [real Windows PCs](xtask/src/real.rs), but no USB stick, CD or printer was there |
| RUL-12 | Remove choices from the Ctrl+Alt+Del screen | 5 | Tested | Differs: Uses standard Windows policy. The shortcut itself keeps working. [rules tests](crates/rw-console/tests/rules.rs), [interface tests](apps/console/tests/interface/rules.rs). The settings are seen on [real Windows PCs](xtask/src/real.rs), but nobody has looked at that screen yet |
| RUL-08 | Daily time limit per student, with a warning and a 15 to 300 second countdown | 5 | Tested | Counted for each student by name, and only while they are working. [rules tests](crates/rw-console/tests/rules.rs), [interface tests](apps/console/tests/interface/rules.rs). Not tried on a real student PC yet |
| RUL-13 | Teacher password on the student PC to extend a time limit | 5 | Tested | The PC only has a slow hash of it. [rules tests](crates/rw-console/tests/rules.rs), [interface tests](apps/console/tests/interface/rules.rs). Not tried on a real student PC yet |
| RUL-09 | Rules hold after a restart and while the console is closed | 5 | Device | The student PC keeps them itself, and gets later changes when it is back. [rules tests](crates/rw-console/tests/rules.rs). Seen on [real Windows PCs](xtask/src/real.rs), where the service was ended by force |
| RUL-10 | Shared rules or per-PC rules | 5 | Tested | Everyone, a group or one PC, for good or for a while; then the usual ones apply again. [rules tests](crates/rw-console/tests/rules.rs), [interface tests](apps/console/tests/interface/rules.rs) |
| RUL-11 | Lesson presets and weekly schedules | 5 | Tested | Presets are our own addition. [interface tests](apps/console/tests/interface/rules.rs), [policy tests](crates/rw-policy/src/schedule.rs) |

## Run the PCs

| ID | Feature | Milestone | Status | Evidence and notes |
|---|---|---|---|---|
| RUN-01 | Wake, shut down, restart, sleep, hibernate | 5 | Tested | Students see a countdown, which the teacher can call off. [interface tests](apps/console/tests/interface/run.rs), [run tests](crates/rw-console/tests/run.rs), [practice class](apps/console/src/practice.rs). No real PC has been switched off or woken yet |
| RUN-02 | Sign out; lock the PC | 5 | Device | [interface tests](apps/console/tests/interface/run.rs), [run tests](crates/rw-console/tests/run.rs). Seen on [real Windows PCs](xtask/src/real.rs) |
| RUN-03 | Mute, set or cap the volume | 5 | Tested | Afterwards students have their own volume back. [interface tests](apps/console/tests/interface/run.rs), [run tests](crates/rw-console/tests/run.rs). Not tried on a real student PC yet |
| RUN-04 | Open a website or document; start a program | 5 | Device | Students see who opened it. [interface tests](apps/console/tests/interface/run.rs), [run tests](crates/rw-console/tests/run.rs). Seen on [real Windows PCs](xtask/src/real.rs) |
| RUN-05 | See running apps and processes; close them on one or many PCs | 5 | Device | Students can save first, unless the teacher closes it without asking. [interface tests](apps/console/tests/interface/run.rs), [run tests](crates/rw-console/tests/run.rs). Seen on [real Windows PCs](xtask/src/real.rs) |
| RUN-06 | Show the desktop; start or stop the screensaver | 5 | Device | [interface tests](apps/console/tests/interface/run.rs), [practice class](apps/console/src/practice/programs.rs). Seen on [real Windows PCs](xtask/src/real.rs) |

## Record and report

| ID | Feature | Milestone | Status | Evidence and notes |
|---|---|---|---|---|
| REC-01 | Record by hand, on a weekly schedule, or while connected | 6 | Device | Students see a banner. The console has to be open. [recording tests](crates/rw-console/tests/recording.rs), [interface tests](apps/console/tests/interface/recording.rs). Seen on [real Windows PCs](xtask/src/real.rs) |
| REC-02 | Interval, quality, monitor, only on change, split by size | 6 | Tested | A still screen always adds nothing, so there is no switch for it. Every monitor or the main one. [recorder tests](crates/rw-console/src/recorder.rs), [interface tests](apps/console/tests/interface/recording.rs). Not tried on a real student PC yet |
| REC-03 | Delete recordings after a set number of days | 6 | Tested | [recording tests](crates/rw-console/src/recording.rs) |
| REC-04 | Encrypt recordings; export to MP4 | 6 | Tested | Every new password gets a key of its own. Single pictures can't be encrypted. [vault tests](crates/rw-record/src/vault.rs), [interface tests](apps/console/tests/interface/recording.rs) |
| REC-05 | Save as MP4, MKV or numbered JPEG pictures | 6 | Tested | Screens only, without sound. Windows' own player reads both kinds of film. [film tests](crates/rw-media/tests/recordings.rs), [recording tests](crates/rw-console/tests/recording.rs) |
| REP-01 | App use, active and idle time, sign-ins | 6 | Device | Off by default. Students are told whenever they sign in. [usage tests](crates/rw-console/tests/usage.rs), [interface tests](apps/console/tests/interface/reports.rs). Seen on [real Windows PCs](xtask/src/real.rs) |
| REP-02 | Websites visited, by student, PC and time | 6 | Tested | Differs: Off by default, then site names only. An administrator can allow page addresses and titles in the enrolment file. Text after `?` or `#` and private windows are never recorded. Websites in Opera and Vivaldi aren't noted, because their private windows can't be told apart. [usage tests](crates/rw-console/tests/usage.rs), [interface tests](apps/console/tests/interface/reports.rs). Not tried on a real student PC yet |
| REP-03 | Filter by date, PC, student and app; tables and charts | 6 | Tested | [report tests](crates/rw-report/src/report.rs), [interface tests](apps/console/tests/interface/reports.rs) |
| REP-04 | Export to CSV and Excel | 6 | Tested | [workbook tests](crates/rw-report/src/xlsx.rs), [CSV tests](crates/rw-report/src/csv.rs), [interface tests](apps/console/tests/interface/reports.rs) |
| REP-05 | Retention limits on the PC and in the database | 6 | Tested | 30 days on the PC and 90 in the console, unless an administrator changes it. All notes can be deleted at once. [usage tests](crates/rw-console/tests/usage.rs), [history tests](crates/rw-store/src/usage.rs) |
| REP-06 | Programs started and processes running | 6 | Device | Off by default. [usage tests](crates/rw-console/tests/usage.rs), [interface tests](apps/console/tests/interface/reports.rs). Seen on [real Windows PCs](xtask/src/real.rs) |

## Manage

| ID | Feature | Milestone | Status | Evidence and notes |
|---|---|---|---|---|
| MAN-01 | Find PCs on the network; add by hand | 1, 2 | Tested | [interface tests](apps/console/tests/interface.rs) |
| MAN-02 | Connect either way round, across subnets and VPN | 1 | Tested | [lesson tests](crates/rw-console/tests/lesson.rs) |
| MAN-03 | Encrypted, mutually authenticated links | 1 | Tested | Differs: a key for each device instead of a shared password. `cargo xtask e2e --students 30` |
| MAN-04 | Nested groups; roster import and export | 2, 7 | Tested | Lists are CSV files, as Excel saves them, with a column for the PC and one for the name or the group. The teacher sees what would change first. [roster tests](apps/console/src/roster.rs), [interface tests](apps/console/tests/interface/names.rs) |
| MAN-05 | Several teachers per PC | 7 | Tested | One has the mouse at a time, and one shows a screen. Each sees who else is there and who keeps a PC locked. [help tests](crates/rw-console/tests/help.rs), [share tests](crates/rw-console/tests/share.rs), [interface tests](apps/console/tests/interface/colleague.rs) |
| MAN-06 | Roles: Viewer, Teacher, Admin | 1, 7 | Tested | The student PC checks them. [lesson tests](crates/rw-console/tests/lesson.rs) |
| MAN-07 | Console password and a profile per teacher | 7 | Tested | Everyone who shares a teacher PC has their own seating plan, names, rules, reports and settings for the same student PCs. A password seals the console's key. A forgotten one can only be replaced by a colleague who can still sign in. [profile tests](apps/console/src/profiles.rs), [interface tests](apps/console/tests/interface/teachers.rs) |
| MAN-08 | System report: computer, Windows, drives, network settings, user accounts, installed programs, Wi-Fi network names, nearby devices | 7 | Device | Differs: No Wi-Fi passwords or mail profiles. Lists devices the PC already knows, without scanning. Accounts, Wi-Fi names and nearby devices need the Admin role. The student is told, and the whole class fits into one workbook. Apps from the Store aren't listed. [tests of what Windows says](crates/rw-win/src/report.rs), [network tests](crates/rw-console/tests/system.rs), [interface tests](apps/console/tests/interface/system.rs). Seen on [real Windows PCs](xtask/src/real.rs) |
| MAN-09 | Remote command line | 7 | Device | Differs: Admin only. The student sees it for as long as it is open, and both logs say who opened it, but not what was typed. [terminal tests](crates/rw-console/tests/terminal.rs), [interface tests](apps/console/tests/interface/terminal.rs). Seen on [real Windows PCs](xtask/src/real.rs) |
| MAN-10 | Action log on both sides | 1 | Tested | [lesson tests](crates/rw-console/tests/lesson.rs), [interface tests](apps/console/tests/interface.rs) |
| MAN-11 | Several signed-in sessions on one Remote Desktop server | 7 | Device | Whoever signs in over Remote Desktop gets a desk of their own, with their own key, rules and notes. The server vouches for them, so nothing has to be enrolled twice. Printing and the internet can only be switched off for everybody. [Network tests](crates/rw-console/tests/workplaces.rs), [tests with made-up people](apps/student/src/workplaces.rs), [interface tests](apps/console/tests/interface/workplaces.rs). Seen on [real Windows PCs](xtask/src/real.rs) with one more person on Windows Server 2022 and 2025. Citrix can't be tested here |
| MAN-12 | Hardware list of every PC, with an alarm when memory, a drive or a device goes missing | 7 | Tested | The student PC compares its parts with its own list every 20 seconds and at every start, also while no console is open. A part that turns up in another PC is known by its serial number. Built-in cameras, Bluetooth devices and laptop screens aren't watched, because a key or the lid switches them off. [comparison tests](crates/rw-student/src/stock.rs), [network tests](crates/rw-console/tests/equipment.rs), [interface tests](apps/console/tests/interface/equipment.rs). The list is seen on [real Windows PCs](xtask/src/real.rs), but nobody has taken a real part out yet |

## Connect

| ID | Feature | Milestone | Status | Evidence and notes |
|---|---|---|---|---|
| CON-01 | Shared history in PostgreSQL | 8 | Tested | What the PCs noted and what teachers did, in a database that the school runs. Everything waits on the disk until it has arrived there. Reports and the action log can be about one console or all of them, and an account can be limited to adding something. Texts of messages are never sent. [The database](DATABASE.md), [database tests](crates/rw-cloud/src/history_tests.rs), [console tests](crates/rw-console/tests/history.rs), [interface tests](apps/console/tests/interface/history.rs). Tried with a real PostgreSQL 18 on this PC, not yet over a network |
| CON-02 | Save recordings to a network folder | 6 | Tested | If the folder can't be reached, the console says so and tries again. [recorder tests](crates/rw-console/src/recorder.rs). Not tried with a real file server yet |
| CON-03 | Upload to S3-compatible storage, Google Cloud, Azure, WebDAV | 8 | Tested | Straight to an account of the school's own. A recording is sent once it is finished, and tried again until it has arrived. Before that, nothing deletes it because of its age. Passwords are sealed by Windows and only used for the account they were typed for. [storage tests](crates/rw-cloud/tests/storage.rs), [console tests](crates/rw-console/tests/sending.rs), [interface tests](apps/console/tests/interface/storage.rs). Requests match Amazon's published examples. Tried with a made-up server here, not with a real provider yet |
| CON-04 | Upload over SFTP | 8 | Tested | With the OpenSSH that comes with Windows, and a password or a key file. Somebody has to confirm the server's key once. [SFTP tests](crates/rw-cloud/tests/sftp.rs), [interface tests](apps/console/tests/interface/storage.rs). Tried with a made-up server here, not with a real one yet |
| CON-05 | Send events to a web address as JSON | 8 | Tested | Signed, and kept on the disk until the other side has taken them. Off unless somebody switches it on. What was written in answers and messages is never sent. [The format](EVENTS.md), [network tests](crates/rw-console/tests/feed.rs), [interface tests](apps/console/tests/interface/storage.rs) |
| CON-06 | Upload over FTP with encryption | 8 | Tested | Differs: Plain FTP isn't offered. The server needs a certificate that the PC trusts. [FTP tests](crates/rw-cloud/tests/ftps.rs). A whole upload was only tried by hand with a made-up server |

## Install

| ID | Feature | Milestone | Status | Evidence and notes |
|---|---|---|---|---|
| INS-01 | One installer for the console and the student client | 9 | Device | One file with both halves, checked by the [console tests](apps/setup/src/teacher.rs), the [student tests](apps/setup/src/student.rs), the [window tests](apps/setup/tests/window.rs) and `tools/check-setup.ps1`. Seen on [real Windows PCs](xtask/src/real.rs), with `tools/check-student.ps1`. [What people still have to look at](STUDENT_PC_CHECKS.md) |
| INS-02 | Silent mode for Group Policy and Intune | 9 | Device | `--silent` for the console, and `--student --silent --enrol <file>` for student PCs, which may run at every start. [Student tests](apps/setup/src/student.rs). Seen on [real Windows PCs](xtask/src/real.rs) |
| INS-03 | Upgrade in place; clean uninstall that undoes every policy | 9 | Device | An update that fails leaves the old version. On a student PC, removing takes back every rule and deletes the notes. [Student tests](apps/student/src/setup.rs), [console tests](apps/setup/src/teacher.rs). Seen on [real Windows PCs](xtask/src/real.rs) |
| INS-04 | Illustrated guide to every feature, opened from the Help menu | 9 | Tested | [The guide](guide/README.md), also on the [website](https://roomwright.arunsanjeev.dev/guide/), and in the Help menu with F1. Its [generator](tools/guide/src/check.rs) fails if a feature, a menu item or a picture is missing |
| INS-05 | Practice class with 24 made-up students | 9 | Tested | Our own addition. [practice tests](apps/console/src/practice.rs), [interface tests](apps/console/tests/interface.rs) |

## Not built

| Feature | Why |
|---|---|
| Hidden installation, or hiding the tray icon | People have a right to know who can see them |
| Keystroke logging | Captures passwords and private messages |
| Collecting saved Wi-Fi passwords or mail profiles | Credential collection |
| Signing in remotely with someone's user name and password | Credential handling; students sign themselves in |
| Turning off UAC, security notifications or the Ctrl+Alt+Del shortcut | Weakens Windows security. RUL-12 covers the classroom need |
| Switching on a student's camera or microphone from the console | Serious privacy risk, especially with children. SEE-14 and TLK-07 leave that to the student |
| Installing on other PCs from the console | Replaced by the silent installer (INS-02) |
| Uploads over plain FTP or SMB 1 | They send passwords or recordings unprotected |
| Internet relay | A school's own network and VPN cover the job. It could be added later |
| macOS, Linux, ChromeOS, iOS and Android apps | Windows is the target, and the others can't be built or tested here |
