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
  · <a href="https://roomwright.arunsanjeev.dev/guide/">Guide</a>
  · <a href="#screenshots">Screenshots</a>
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
on your own network and needs no account and no cloud service.

> **Status: ready to try, not to rely on.** Everything below works with made-up
> students, and you can see all of it in the practice class. The program for student
> PCs has been installed, used and removed on real Windows 11 and Windows Server, but no
> school has used it yet, and nobody independent has reviewed how secure it is. Try it on
> one spare PC first.
> [What works today](#what-works-today) says exactly where it is.

![The console: a seating plan with a live picture on every desk](site/src/shots/room.webp)

<table>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/help.webp"><img src="site/src/shots/small/help.webp" alt="The teacher types a remark into a student's essay"></a><br><b>Help one student</b> with your own mouse and keyboard</td>
<td width="33%" valign="top"><a href="site/src/shots/question-answers.webp"><img src="site/src/shots/small/question-answers.webp" alt="Bars and a list with the answers of 21 students"></a><br><b>Ask everyone</b> and see the answers come in</td>
<td width="33%" valign="top"><a href="site/src/shots/eyes-up.webp"><img src="site/src/shots/small/eyes-up.webp" alt="Every screen asks for attention"></a><br><b>Eyes up</b>: get everyone's attention</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/hand-out.webp"><img src="site/src/shots/small/hand-out.webp" alt="Files and a folder, ready to be handed out"></a><br><b>Hand out</b> worksheets and collect the work</td>
<td width="33%" valign="top"><a href="site/src/shots/write-rules-pages.webp"><img src="site/src/shots/small/write-rules-pages.webp" alt="Rules that allow only two websites"></a><br><b>Set rules</b> for programs, websites and time</td>
<td width="33%" valign="top"><a href="site/src/shots/equipment-alarm.webp"><img src="site/src/shots/small/equipment-alarm.webp" alt="An alarm: 8 GB of memory is missing from a PC"></a><br><b>Hear about it</b> when memory goes missing</td>
</tr>
</table>

[The guide](guide/README.md) explains every feature step by step, and
[all the screenshots](#screenshots) are at the end of this page.

## Try it

1. Download [RoomwrightSetup.exe](https://github.com/arunsanjeevms/Roomwright/releases/latest/download/RoomwrightSetup.exe)
   and start it. It needs 64-bit Windows 10 or 11.
2. Choose **A teacher** and **Install**. That needs no administrator, because it is only
   for your own Windows account.
3. Choose **Open the practice class**. 24 made-up students take their seats on your
   PC. They write, draw and play in programs of their own, and they react: help one
   with your mouse and keyboard, ask everyone a question, or call for eyes up. No
   real PC is involved, and nothing leaves yours.

Windows warns about the installer, because it isn't signed yet. Every
[release](https://github.com/arunsanjeevms/Roomwright/releases) lists the file's
SHA-256 checksum, so you can compare it, or you can [build it yourself](#build-it).

| To | Do this |
|---|---|
| Set up a student PC | [Make an enrolment file](guide/start.md#make-an-enrolment-file), run the same installer there and choose **Students** |
| Install the console without a window | `RoomwrightSetup.exe --silent`, and `--desktop-shortcut` for a shortcut |
| Set up many student PCs, with Group Policy for example | `RoomwrightSetup.exe --student --silent --enrol <file>`. [More about it](guide/start.md#set-up-many-pcs-at-once) |
| Update | Close Roomwright and start the newer installer |
| Remove it | Windows settings, Installed apps, “Roomwright teacher console” or “Roomwright student PC” |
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
| Seating plan with live pictures, close-up view, groups, names, saved pictures | Tested with 30 student programs at once |
| Mouse and keyboard help, locks, eyes up, the clipboard, messages, files, programs, the command line, recordings, notes for reports, PC reports | Also seen on real Windows 11 and Windows Server, after installing it there |
| Rules for programs, websites, the internet | The same. Edge, Chrome and Firefox keep to them, and afterwards Windows is exactly as before |
| Questions, raised hands, shared screens, time limits | Tested with made-up students |
| Sound, power, USB sticks, printers, waking PCs | Tested up to what Windows is told. The real PCs had no loudspeakers, sticks or printers |
| Voice, calls and cameras that students switch on | Tested with made-up voices and pictures, not with real devices yet |
| Reports, lists of names, missing equipment, several teachers | Tested with made-up students |
| The school's own storage, events for other systems, a shared history in PostgreSQL | Tested with servers on the same PC, not with a real provider yet |
| Installer for the console, with a practice class and the guide | Checked with the finished installer on Windows 11 |
| Installer for student PCs, also without a window | Checked on Windows 11, Windows Server 2022 and 2025. [What a person still has to look at](STUDENT_PC_CHECKS.md) |
| Several students on one Remote Desktop server | Checked with two people on Windows Server 2022 and 2025 |

[FEATURE_PARITY.md](FEATURE_PARITY.md) lists every feature, its state and the tests for it.
[EVENTS.md](EVENTS.md) is for whoever connects another system, and
[DATABASE.md](DATABASE.md) for whoever runs the database that several consoles share.
[ARCHITECTURE.md](ARCHITECTURE.md) explains how it is put together and what it defends
against, [UI_SPECIFICATION.md](UI_SPECIFICATION.md) how it looks and behaves, and
[IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md) has the milestones.

## Build it

You need Windows 10 or 11, [Rust](https://rustup.rs), and Git Bash or PowerShell. You
don't need Visual Studio or a C compiler.

```bash
rustup toolchain install stable-x86_64-pc-windows-gnu
git clone https://github.com/arunsanjeevms/Roomwright
cd Roomwright
source tools/env.sh          # in PowerShell: . .\tools\env.ps1
cargo build
```

The `env` script builds a small stand-in for `dlltool`, which Rust's GNU target
needs, and puts it on the path of that one shell.

`cargo xtask dist` makes the installer, `dist/RoomwrightSetup.exe`, with the guide in it.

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
cargo xtask e2e --minutes 300         # the same, but the lesson goes on for hours
cargo xtask shots                     # every window at four scalings, beside its approved picture
```

Some tests are ignored unless you ask for them. Two open windows of the real
console for a few seconds. Three change the PC itself: they lock its keyboard and
mouse, replace what is on the clipboard, and put a file into the Recycle Bin. Those
belong on a PC you can spare.

After `cargo xtask dist`, `tools/check-setup.ps1` installs, updates, closes and
removes the console with the finished installer, and checks that nothing is left.
`tools/check-student.ps1` does the same for a student PC. It changes Windows, so it
refuses to run unless you say that the PC is for tests. `cargo xtask real` goes further
and holds a whole lesson with the installed program.
[.github/workflows/windows.yml](.github/workflows/windows.yml) does all of that on PCs that
GitHub lends out and throws away. [STUDENT_PC_CHECKS.md](STUDENT_PC_CHECKS.md) lists what a
person still has to look at.

The guide is checked as well. This fails if it leaves out a feature or a menu item, or
names something that the program doesn't show:

```bash
cargo run --manifest-path tools/guide/Cargo.toml -- check
```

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
| `guide` | The illustrated guide, and `tools/guide` makes a page of it |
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

## Screenshots

<!-- screenshots -->
All 144 of them show the program itself with its practice class, where every student is made up.
Click one to see it in full size, or [turn the pages on the website](https://roomwright.arunsanjeev.dev).

<details open>
<summary><b>See the class</b> (14 pictures)</summary>
<br>

<table>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/room.webp"><img src="site/src/shots/small/room.webp" alt="The console with 24 desks in pairs, each showing its student’s screen. On the right are the actions for everyone, and below them whoever needs help: Priya Nair has a hand up, and a PC has lost some of its memory."></a><br><b>Every desk where it really stands</b></td>
<td width="33%" valign="top"><a href="site/src/shots/locked-windows.webp"><img src="site/src/shots/small/locked-windows.webp" alt="Two PCs have just started and say “Nobody signed in”. One shows its sign-in screen, which Roomwright never looks at. One isn’t connected, and says since when."></a><br><b>A desk without a picture says why</b></td>
<td width="33%" valign="top"><a href="site/src/shots/arranging.webp"><img src="site/src/shots/small/arranging.webp" alt="While arranging, desks can be dragged one by one or several together, or lined up in rows. A bar across the top explains it and has the button for when it’s done."></a><br><b>Drag desks to where they stand</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/room-grid.webp"><img src="site/src/shots/small/room-grid.webp" alt="All desks side by side without gaps, for labs where the place doesn’t matter."></a><br><b>The same class as a plain grid</b></td>
<td width="33%" valign="top"><a href="site/src/shots/chosen-several.webp"><img src="site/src/shots/small/chosen-several.webp" alt="Four desks are chosen. The panel now says “4 desks”, and everything in it is for these four: messages, files, rules, a picture of each screen, and more."></a><br><b>Work with a few of them</b></td>
<td width="33%" valign="top"><a href="site/src/shots/hand.webp"><img src="site/src/shots/small/hand.webp" alt="Priya Nair has had a hand up for a minute. The desk says so, and so does the list at the side, with the longest wait at the top."></a><br><b>Who needs you comes first</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/settings.webp"><img src="site/src/shots/small/settings.webp" alt="The settings: the teacher’s name as students see it, how often a new picture comes, its quality, whether to show every monitor, and the colours of the console."></a><br><b>How often, and how sharp</b></td>
<td width="33%" valign="top"><a href="site/src/shots/cameras.webp"><img src="site/src/shots/small/cameras.webp" alt="Most of the class has switched the camera on, and each desk shows a small picture of the student in the corner of their screen. The students are drawings. The bar says that one camera is in use elsewhere and that Leo Rossi hasn’t answered yet."></a><br><b>See students beside their screens</b></td>
<td width="33%" valign="top"><a href="site/src/shots/cameras-faces.webp"><img src="site/src/shots/small/cameras-faces.webp" alt="Every desk shows the student, with their screen small in the corner."></a><br><b>Or make the faces large</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/student-camera-asked.webp"><img src="site/src/shots/small/student-camera-asked.webp" alt="Ms Okonkwo would like to see you. Your camera goes on if you agree. The buttons say Not now and Switch my camera on."></a><br><b>The student decides</b></td>
<td width="33%" valign="top"><a href="site/src/shots/student-camera-on.webp"><img src="site/src/shots/small/student-camera-on.webp" alt="A small window on the student’s PC shows what their own camera sees and says that Ms Okonkwo sees them. A red button switches the camera off."></a><br><b>They see the same picture</b></td>
<td width="33%" valign="top"><a href="site/src/shots/cameras-asked.webp"><img src="site/src/shots/small/cameras-asked.webp" alt="23 students have been asked to switch their cameras on, and their desks say so. A message says that one PC has no camera."></a><br><b>Ask one student or everyone</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/cameras-close-up.webp"><img src="site/src/shots/small/cameras-close-up.webp" alt="Kira Tanaka’s drawing fills the window, with the picture from their camera in the lower right corner."></a><br><b>Face and screen together</b></td>
<td width="33%" valign="top"><a href="site/src/shots/student-panel.webp"><img src="site/src/shots/small/student-panel.webp" alt="The window behind the icon near the clock. It names every teacher who is connected, and says that Ms Okonkwo is looking at this screen. The button at the bottom puts a hand up."></a><br><b>Students see who can see them</b></td>
</tr>
</table>
</details>

<details open>
<summary><b>Help a student</b> (10 pictures)</summary>
<br>

<table>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/help.webp"><img src="site/src/shots/small/help.webp" alt="The teacher has typed a remark into Amira Khan’s essay about the water cycle. A banner on the student’s screen says that Ms Okonkwo is using the mouse and keyboard."></a><br><b>Your mouse and keyboard on their PC</b></td>
<td width="33%" valign="top"><a href="site/src/shots/close-up.webp"><img src="site/src/shots/small/close-up.webp" alt="Kira Tanaka’s drawing fills the window, with several new pictures a second. The bar below chooses between light, balanced and sharp pictures, and between fitting the window and actual size."></a><br><b>One screen, close up</b></td>
<td width="33%" valign="top"><a href="site/src/shots/eyes-up.webp"><img src="site/src/shots/small/eyes-up.webp" alt="Every screen asks for attention, and every desk on the plan has a sign that says so. One button gives everything back."></a><br><b>Eyes up, everyone</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/eyes-up-student.webp"><img src="site/src/shots/small/eyes-up-student.webp" alt="A dark screen with an eye, the words “Eyes up, please” and the teacher’s name. The work underneath stays exactly as it was."></a><br><b>What students see meanwhile</b></td>
<td width="33%" valign="top"><a href="site/src/shots/eyes-up-words.webp"><img src="site/src/shots/small/eyes-up-words.webp" alt="Before the screens go dark, you can write what they say. The words are used again the next time."></a><br><b>In your own words</b></td>
<td width="33%" valign="top"><a href="site/src/shots/student-eyes-up.webp"><img src="site/src/shots/small/student-eyes-up.webp" alt="The dark screen with the teacher’s own words: Look at the globe, please."></a><br><b>Say where to look</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/lock.webp"><img src="site/src/shots/small/lock.webp" alt="Hugo Silva’s mouse and keyboard are locked. The desk and the bar across the top say so until they are given back. If the console closes or crashes, they come back by themselves."></a><br><b>Hands off the keyboard</b></td>
<td width="33%" valign="top"><a href="site/src/shots/lock-student.webp"><img src="site/src/shots/small/lock-student.webp" alt="Hugo’s game, with a red banner across the top: Ms Okonkwo has locked your mouse and keyboard."></a><br><b>The student is told</b></td>
<td width="33%" valign="top"><a href="site/src/shots/keys.webp"><img src="site/src/shots/small/keys.webp" alt="A few lines describe what to press: Win+R, a short pause, a word, Enter. With a name, the sequence is kept for the next time."></a><br><b>Press keys at a distance</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/student-banner.webp"><img src="site/src/shots/small/student-banner.webp" alt="It hangs at the top of the student’s screen for as long as a teacher looks closely: Ms Okonkwo is looking at your screen."></a><br><b>The banner that can’t be hidden</b></td>
</tr>
</table>
</details>

<details open>
<summary><b>Talk</b> (14 pictures)</summary>
<br>

<table>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/question-answers.webp"><img src="site/src/shots/small/question-answers.webp" alt="21 of 23 students have answered which step of the water cycle makes clouds. Bars show how many chose each one, and a list says who chose what. It can be copied as a table."></a><br><b>The answers, as they come in</b></td>
<td width="33%" valign="top"><a href="site/src/shots/question.webp"><img src="site/src/shots/small/question.webp" alt="A question with ready-made answers, such as yes or no, or with a list of your own. Students can pick several, or add their own words, if you allow it."></a><br><b>Ask everyone at once</b></td>
<td width="33%" valign="top"><a href="site/src/shots/question-student.webp"><img src="site/src/shots/small/question-student.webp" alt="A small window with the question and three answers to choose from. Only the teacher sees who answered what."></a><br><b>The question on a student’s screen</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/student-question.webp"><img src="site/src/shots/small/student-question.webp" alt="The same question in the student’s program, with one answer chosen and a field to explain it."></a><br><b>With room for their own words</b></td>
<td width="33%" valign="top"><a href="site/src/shots/message.webp"><img src="site/src/shots/small/message.webp" alt="The message can stay open until you take it away, and it can lock the mouse and keyboard while it is there."></a><br><b>A message to the class</b></td>
<td width="33%" valign="top"><a href="site/src/shots/message-student.webp"><img src="site/src/shots/small/message-student.webp" alt="Leo Rossi’s desktop with a message from Ms Okonkwo: five more minutes, save your work and put your name in the title."></a><br><b>How the message arrives</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/message-read.webp"><img src="site/src/shots/small/message-read.webp" alt="14 of 23 students have read the message. It stays in the list at the side for the rest of the lesson, and can be taken away again."></a><br><b>Who has read it</b></td>
<td width="33%" valign="top"><a href="site/src/shots/voice-class.webp"><img src="site/src/shots/small/voice-class.webp" alt="A bar across the top says that 23 of 24 students hear you and that Sam Okafor’s sound is off, and shows how loud you are. Sam’s desk has a small mark as well."></a><br><b>Speak to the whole class</b></td>
<td width="33%" valign="top"><a href="site/src/shots/student-banner-speaking.webp"><img src="site/src/shots/small/student-banner-speaking.webp" alt="A blue banner at the top of the screen: Ms Okonkwo is speaking to you."></a><br><b>What the class sees meanwhile</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/voice-calling.webp"><img src="site/src/shots/small/voice-calling.webp" alt="The console is calling Priya Nair. Neither of you hears anything before they accept."></a><br><b>Call one student</b></td>
<td width="33%" valign="top"><a href="site/src/shots/student-call.webp"><img src="site/src/shots/small/student-call.webp" alt="A small window on the student’s screen: Ms Okonkwo would like to talk with you. Your microphone goes on if you accept. The buttons are Not now and Accept."></a><br><b>The student decides</b></td>
<td width="33%" valign="top"><a href="site/src/shots/voice-talking.webp"><img src="site/src/shots/small/voice-talking.webp" alt="Talking with Priya Nair for 24 seconds, all of it recorded. Two meters show how loud you both are, beside the buttons to stop recording, to mute your microphone and to hang up."></a><br><b>A conversation</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/voice-close-up.webp"><img src="site/src/shots/small/voice-close-up.webp" alt="Priya Nair’s screen during the call. The banner and a small window say that the microphone is on and that Ms Okonkwo is recording, with a button to hang up."></a><br><b>The student can always see it</b></td>
<td width="33%" valign="top"><a href="site/src/shots/voice-again.webp"><img src="site/src/shots/small/voice-again.webp" alt="A recorded conversation as two rows of bars, the teacher above and the student below. Playback skips silence, and a copy can be saved as a WAV file."></a><br><b>Listen to it again</b></td>
</tr>
</table>
</details>

<details open>
<summary><b>Share</b> (9 pictures)</summary>
<br>

<table>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/share-bar.webp"><img src="site/src/shots/small/share-bar.webp" alt="The teacher shows a slide about rain, and it is on almost every screen. The bar across the top says who doesn’t see it: two students have closed it, and one PC isn’t connected."></a><br><b>Your screen on every desk</b></td>
<td width="33%" valign="top"><a href="site/src/shots/share.webp"><img src="site/src/shots/small/share.webp" alt="Before it starts, you choose the monitor, whether it fills their screens or opens in a window, and whether students can close it, keep pictures of it or use their mouse and keyboard."></a><br><b>How the class sees it</b></td>
<td width="33%" valign="top"><a href="site/src/shots/share-student.webp"><img src="site/src/shots/small/share-student.webp" alt="The slide fills Amira Khan’s screen. The bar above it says who is showing it, and has a button to keep a picture."></a><br><b>The slide on a student’s screen</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/share-control.webp"><img src="site/src/shots/small/share-control.webp" alt="Jonas Weber can use the teacher’s mouse and keyboard for a while. The bar has a button to take them back at once."></a><br><b>Let a student take over</b></td>
<td width="33%" valign="top"><a href="site/src/shots/share-window.webp"><img src="site/src/shots/small/share-window.webp" alt="The slide in a window on Jonas’s desktop. A line in it says that it’s his turn, and that his mouse and keyboard work on this screen."></a><br><b>In a window, with the mouse</b></td>
<td width="33%" valign="top"><a href="site/src/shots/their-screen.webp"><img src="site/src/shots/small/their-screen.webp" alt="The same choices for showing Kira Tanaka’s screen to everyone else. Kira is told as long as the class can see it."></a><br><b>Show a student’s work to the others</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/their-screen-bar.webp"><img src="site/src/shots/small/their-screen-bar.webp" alt="Kira’s drawing is on the desks of the whole class, and the bar across the top says whose screen it is."></a><br><b>One drawing on 22 screens</b></td>
<td width="33%" valign="top"><a href="site/src/shots/their-screen-student.webp"><img src="site/src/shots/small/their-screen-student.webp" alt="Kira’s drawing in a window over Ben Otieno’s own work. Ben can close it, make it larger or keep a picture."></a><br><b>What the others see</b></td>
<td width="33%" valign="top"><a href="site/src/shots/their-screen-close-up.webp"><img src="site/src/shots/small/their-screen-close-up.webp" alt="Kira’s screen, with a banner across the top: Ms Okonkwo is showing your screen to the class."></a><br><b>What the one who shares sees</b></td>
</tr>
</table>
</details>

<details open>
<summary><b>Files</b> (11 pictures)</summary>
<br>

<table>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/hand-out-moving.webp"><img src="site/src/shots/small/hand-out-moving.webp" alt="Seven files go to 23 students. A few receive them at the same time, each with a bar that shows how far it is, and the others wait for their turn. A PC that is away gets them when it’s back."></a><br><b>Worksheets on their way</b></td>
<td width="33%" valign="top"><a href="site/src/shots/hand-out.webp"><img src="site/src/shots/small/hand-out.webp" alt="Two files and a folder with photos, on their way into “Water cycle” in everyone’s documents. You decide what happens if a file is there already, and whether it opens when everything has arrived."></a><br><b>What goes where</b></td>
<td width="33%" valign="top"><a href="site/src/shots/collect.webp"><img src="site/src/shots/small/collect.webp" alt="Roomwright has looked for text files and tables in everyone’s documents, and found 38 on 22 PCs. Each one can be left out before you collect them, sorted into a folder for each student."></a><br><b>Collect their work</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/dropping.webp"><img src="site/src/shots/small/dropping.webp" alt="Files dragged over the window. It says who would get them: everyone, or the desks you chose."></a><br><b>Or just drop them on the class</b></td>
<td width="33%" valign="top"><a href="site/src/shots/hand-out-board.webp"><img src="site/src/shots/small/hand-out-board.webp" alt="Thin bars on the desks show how much has arrived. Locks and messages still arrive at once meanwhile."></a><br><b>The progress on every desk</b></td>
<td width="33%" valign="top"><a href="site/src/shots/hand-out-folder.webp"><img src="site/src/shots/small/hand-out-folder.webp" alt="Ben Otieno’s new folder with a worksheet, a reading list and photos of the river."></a><br><b>The folder on a student’s PC</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/hand-out-student.webp"><img src="site/src/shots/small/hand-out-student.webp" alt="A picture that was handed out has opened on Kira Tanaka’s screen, with a notice that says who sent it."></a><br><b>It can open by itself</b></td>
<td width="33%" valign="top"><a href="site/src/shots/collected.webp"><img src="site/src/shots/small/collected.webp" alt="The files of all 22 students have arrived in one folder on the teacher’s PC, and a button opens it."></a><br><b>All of it is here</b></td>
<td width="33%" valign="top"><a href="site/src/shots/collect-student.webp"><img src="site/src/shots/small/collect-student.webp" alt="Two notices on Ben Otieno’s screen: Ms Okonkwo is looking for files in the documents, and is copying two of them."></a><br><b>Students are told about it</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/collect-delete.webp"><img src="site/src/shots/small/collect-delete.webp" alt="Files can also be moved to the Recycle Bins of the student PCs. It needs the administrator’s role, and it asks first."></a><br><b>Clean up after an exam</b></td>
<td width="33%" valign="top"><a href="site/src/shots/still-going.webp"><img src="site/src/shots/small/still-going.webp" alt="Files are still on their way, so Roomwright says how many students would miss out if it closed now."></a><br><b>It warns before you close it</b></td>
</tr>
</table>
</details>

<details open>
<summary><b>Rules</b> (15 pictures)</summary>
<br>

<table>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/rules-board.webp"><img src="site/src/shots/small/rules-board.webp" alt="Every desk has the sign of the rules. Hugo Silva has tried Star Hopper, so his name is in the list at the side."></a><br><b>“No games” in force</b></td>
<td width="33%" valign="top"><a href="site/src/shots/rules-now.webp"><img src="site/src/shots/small/rules-now.webp" alt="Exam, No games, Quiet, One hour a day and Rivers project. The PCs keep to the rules by themselves, also after a restart and while the console is closed."></a><br><b>Sets of rules, ready for a lesson</b></td>
<td width="33%" valign="top"><a href="site/src/shots/rules-student.webp"><img src="site/src/shots/small/rules-student.webp" alt="A notice on Hugo’s screen: Star Hopper was closed, the rules don’t allow it right now."></a><br><b>The game closes, with a reason</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/write-rules-list.webp"><img src="site/src/shots/small/write-rules-list.webp" alt="The rules for a project week allow every program except four. New ones can be picked from what is open right now, or read from a file."></a><br><b>Programs: all, some or none</b></td>
<td width="33%" valign="top"><a href="site/src/shots/write-rules-pages.webp"><img src="site/src/shots/small/write-rules-pages.webp" alt="Two websites are allowed. Pages with “game” or “quiz” in the title stay closed, and students read why, in your own words. The internet can be switched off altogether."></a><br><b>Only the websites you need</b></td>
<td width="33%" valign="top"><a href="site/src/shots/write-rules-the-pc.webp"><img src="site/src/shots/small/write-rules-the-pc.webp" alt="For an exam there are no USB drives, no CDs, no printing and no Task Manager, and the sound is off. Choices can also be taken off the screen after Ctrl+Alt+Del."></a><br><b>USB drives, printing and more</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/write-rules-times.webp"><img src="site/src/shots/small/write-rules-times.webp" alt="Rules can come and go at certain times of the week, by the school’s clock."></a><br><b>By the timetable</b></td>
<td width="33%" valign="top"><a href="site/src/shots/rules-for-a-while.webp"><img src="site/src/shots/small/rules-for-a-while.webp" alt="Two students get the rules of the rivers project for an hour. After that, the usual ones apply to them again."></a><br><b>Something else for two of them</b></td>
<td width="33%" valign="top"><a href="site/src/shots/rules-paused.webp"><img src="site/src/shots/small/rules-paused.webp" alt="The rules are paused for everyone, and one click brings them back."></a><br><b>Pause them for five minutes</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/time-limit.webp"><img src="site/src/shots/small/time-limit.webp" alt="Kira Tanaka has a daily limit. The panel offers to give more time."></a><br><b>One hour a day</b></td>
<td width="33%" valign="top"><a href="site/src/shots/more-time.webp"><img src="site/src/shots/small/more-time.webp" alt="The teacher can give between 5 and 60 minutes. They count for today, and only for whoever is signed in now."></a><br><b>Fifteen minutes more</b></td>
<td width="33%" valign="top"><a href="site/src/shots/time-limit-student.webp"><img src="site/src/shots/small/time-limit-student.webp" alt="A notice beside Kira’s drawing: Ms Okonkwo gave you 15 minutes more."></a><br><b>Good news on the screen</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/student-more-time.webp"><img src="site/src/shots/small/student-more-time.webp" alt="A teacher who walks past can type a password there and give more time without the console."></a><br><b>Or right at the student’s PC</b></td>
<td width="33%" valign="top"><a href="site/src/shots/student-time-up.webp"><img src="site/src/shots/small/student-time-up.webp" alt="45 seconds until the student is signed out, with the advice to save, and a button for more time. Notices of what the rules have closed are below it."></a><br><b>A countdown before time is up</b></td>
<td width="33%" valign="top"><a href="site/src/shots/student-panel-rules.webp"><img src="site/src/shots/small/student-panel-rules.webp" alt="The student’s own window says what applies during the geography exam, who set it, and how many minutes are left today."></a><br><b>The rules, in plain words</b></td>
</tr>
</table>
</details>

<details open>
<summary><b>Run the PCs</b> (17 pictures)</summary>
<br>

<table>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/leaving.webp"><img src="site/src/shots/small/leaving.webp" alt="Every desk counts down from one minute. The bar across the top says how long it still takes, and calls it off with one click."></a><br><b>The whole lab shuts down</b></td>
<td width="33%" valign="top"><a href="site/src/shots/leaving-student.webp"><img src="site/src/shots/small/leaving-student.webp" alt="The countdown in the corner of Amira Khan’s screen, over her essay."></a><br><b>A minute to save your work</b></td>
<td width="33%" valign="top"><a href="site/src/shots/power.webp"><img src="site/src/shots/small/power.webp" alt="Six things to do with the power of the chosen PCs, and how long students see a countdown first."></a><br><b>Shut down, restart, sleep, sign out</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/waking.webp"><img src="site/src/shots/small/waking.webp" alt="Two PCs that were off are starting again. Their desks say so."></a><br><b>Wake them from your chair</b></td>
<td width="33%" valign="top"><a href="site/src/shots/asleep.webp"><img src="site/src/shots/small/asleep.webp" alt="Desks of PCs that you switched off say so, with the time, and they don’t count as lost connections."></a><br><b>Off on purpose, not lost</b></td>
<td width="33%" valign="top"><a href="site/src/shots/programs.webp"><img src="site/src/shots/small/programs.webp" alt="The programs of the whole class, with the names of who has them open. One click closes a program on all of them."></a><br><b>What is open in the room</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/programs-one.webp"><img src="site/src/shots/small/programs-one.webp" alt="Everything on Hugo Silva’s PC, with what works in the background and how much memory each program takes."></a><br><b>One student’s programs</b></td>
<td width="33%" valign="top"><a href="site/src/shots/programs-asking.webp"><img src="site/src/shots/small/programs-asking.webp" alt="Writer is still open, because it is asking Hugo whether to save. Only a second click closes it without asking."></a><br><b>It may ask to save first</b></td>
<td width="33%" valign="top"><a href="site/src/shots/programs-student.webp"><img src="site/src/shots/small/programs-student.webp" alt="The program on Amira Khan’s screen asks whether to save before it closes, and a notice says who wants to close it."></a><br><b>Nobody loses an essay</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/desktops.webp"><img src="site/src/shots/small/desktops.webp" alt="Every screen shows the plain desktop. Only a few students have begun to open their programs again."></a><br><b>All windows aside</b></td>
<td width="33%" valign="top"><a href="site/src/shots/screensaver.webp"><img src="site/src/shots/small/screensaver.webp" alt="All 24 screens are dark, with nothing but the time on them. The list at the side still shows whose hand is up."></a><br><b>A break for everyone</b></td>
<td width="33%" valign="top"><a href="site/src/shots/open.webp"><img src="site/src/shots/small/open.webp" alt="Type a website, a program, a document or a folder, and it opens on every PC you chose."></a><br><b>Open a page for everyone</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/opened.webp"><img src="site/src/shots/small/opened.webp" alt="A moment later, the page about clouds is on every screen."></a><br><b>23 PCs on the same page</b></td>
<td width="33%" valign="top"><a href="site/src/shots/open-student.webp"><img src="site/src/shots/small/open-student.webp" alt="The page has opened in Amira’s browser, and a notice says who opened it."></a><br><b>The page on a student’s screen</b></td>
<td width="33%" valign="top"><a href="site/src/shots/sound.webp"><img src="site/src/shots/small/sound.webp" alt="Set the volume of every PC once. Students can still change it afterwards."></a><br><b>Turn the sound down</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/sound-limit.webp"><img src="site/src/shots/small/sound-limit.webp" alt="With a limit, nobody can make it louder until you end it. Then everyone has their own volume back."></a><br><b>Or keep it down</b></td>
<td width="33%" valign="top"><a href="site/src/shots/sound-silence.webp"><img src="site/src/shots/small/sound-silence.webp" alt="Nothing can be heard until you end it or close Roomwright."></a><br><b>Silence</b></td>
</tr>
</table>
</details>

<details open>
<summary><b>Record and report</b> (15 pictures)</summary>
<br>

<table>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/watch-recording.webp"><img src="site/src/shots/small/watch-recording.webp" alt="Dev Patel’s spreadsheet in the player. Marks on the time line show when something changed, still times can be skipped, and the recording can be saved as an MP4 film."></a><br><b>Watch a lesson again</b></td>
<td width="33%" valign="top"><a href="site/src/shots/reports-programs.webp"><img src="site/src/shots/small/reports-programs.webp" alt="Thirty days of the whole class: 69 hours of writing, 49 of browsing, and 7 of Star Hopper. The table can be saved for Excel or as CSV."></a><br><b>Which programs, for how long</b></td>
<td width="33%" valign="top"><a href="site/src/shots/reports-days.webp"><img src="site/src/shots/small/reports-days.webp" alt="A chart and a table of how long students were signed in on each school day, and how long they were active or idle."></a><br><b>Time at the PC, day by day</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/record.webp"><img src="site/src/shots/small/record.webp" alt="Three students are being recorded. Their desks have a red dot, and the console says that banners on their screens tell them."></a><br><b>Record a few screens</b></td>
<td width="33%" valign="top"><a href="site/src/shots/record-student.webp"><img src="site/src/shots/small/record-student.webp" alt="Dev Patel’s screen, with the banner across the top: Ms Okonkwo is recording your screen."></a><br><b>Recording is never a secret</b></td>
<td width="33%" valign="top"><a href="site/src/shots/recordings.webp"><img src="site/src/shots/small/recordings.webp" alt="Find one by student or by day, watch it, save it as a film or delete it. The one of Grace Lin is still being made."></a><br><b>All recordings in one place</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/recordings-delete.webp"><img src="site/src/shots/small/recordings-delete.webp" alt="Deleting a recording is for good, so there is a question first. The action log keeps a note of it."></a><br><b>It asks before it deletes</b></td>
<td width="33%" valign="top"><a href="site/src/shots/how-to-record.webp"><img src="site/src/shots/small/how-to-record.webp" alt="Films or single pictures, how often a new one comes, how large and how sharp. While nothing changes on a screen, the recording doesn’t grow."></a><br><b>How it looks, and how large it gets</b></td>
<td width="33%" valign="top"><a href="site/src/shots/how-to-record-times.webp"><img src="site/src/shots/small/how-to-record-times.webp" alt="Recording can follow the timetable, for everyone or for one group. Students still see the banner."></a><br><b>Every Monday at eight</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/how-to-record-files.webp"><img src="site/src/shots/small/how-to-record-files.webp" alt="In your own folder or on the school’s file server, deleted after a number of days, and encrypted if you like."></a><br><b>Where recordings are kept</b></td>
<td width="33%" valign="top"><a href="site/src/shots/reports-looked-for.webp"><img src="site/src/shots/small/reports-looked-for.webp" alt="A search in the report: 17 students had it open, and Hugo Silva for more than six hours."></a><br><b>Who played Star Hopper?</b></td>
<td width="33%" valign="top"><a href="site/src/shots/reports-pages.webp"><img src="site/src/shots/small/reports-pages.webp" alt="The websites of the last thirty days, page by page. Addresses are noted only where an administrator allows it. Otherwise there are just names of websites."></a><br><b>Which pages the class read</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/reports-one-by-one.webp"><img src="site/src/shots/small/reports-one-by-one.webp" alt="When, on which PC, who, and for how long."></a><br><b>Every visit, one by one</b></td>
<td width="33%" valign="top"><a href="site/src/shots/reports-notes.webp"><img src="site/src/shots/small/reports-notes.webp" alt="Everything is off until an administrator switches it on, and the notes are deleted after 30 days on the PCs and 90 on the console. What students type is never noted."></a><br><b>You decide what is noted</b></td>
<td width="33%" valign="top"><a href="site/src/shots/student-panel-notes.webp"><img src="site/src/shots/small/student-panel-notes.webp" alt="The student’s window lists what this PC writes down, who asked for it, who can read it, and when it is deleted."></a><br><b>Students can read what is noted</b></td>
</tr>
</table>
</details>

<details open>
<summary><b>Manage</b> (23 pictures)</summary>
<br>

<table>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/equipment-alarm.webp"><img src="site/src/shots/small/equipment-alarm.webp" alt="The alarm across the top: 8 GB of memory is missing from Uma Berg’s PC, last there yesterday at 15:42. It says who was signed in, and the desk is marked."></a><br><b>Memory has gone missing</b></td>
<td width="33%" valign="top"><a href="site/src/shots/equipment.webp"><img src="site/src/shots/small/equipment.webp" alt="The missing part with its name, its place, its serial number, and when it was last there."></a><br><b>What is missing, and since when</b></td>
<td width="33%" valign="top"><a href="site/src/shots/equipment-all.webp"><img src="site/src/shots/small/equipment-all.webp" alt="168 parts of 24 PCs: memory, drives, screens, keyboards and mice, each with its serial number. The list can be searched and saved as a table."></a><br><b>Every part of every PC</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/pc-report.webp"><img src="site/src/shots/small/pc-report.webp" alt="Model, processor, Windows, memory and the fullest drive of each PC. One has only 8.8 GB left, and is marked."></a><br><b>All PCs side by side</b></td>
<td width="33%" valign="top"><a href="site/src/shots/pc-report-one.webp"><img src="site/src/shots/small/pc-report-one.webp" alt="Ella Novak’s PC from its serial number to its drives and its version of Windows."></a><br><b>Everything about one PC</b></td>
<td width="33%" valign="top"><a href="site/src/shots/pc-report-programs.webp"><img src="site/src/shots/small/pc-report-programs.webp" alt="Each program with its version, and on which PCs it is or is missing."></a><br><b>What is installed, and where</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/pc-report-network.webp"><img src="site/src/shots/small/pc-report-network.webp" alt="The network address, the hardware address and the gateway of each PC. It can all be saved as a workbook."></a><br><b>Addresses and connections</b></td>
<td width="33%" valign="top"><a href="site/src/shots/pc-report-accounts.webp"><img src="site/src/shots/small/pc-report-accounts.webp" alt="The accounts on each PC, with their rights and when they last signed in. Only consoles with the administrator’s role see this page."></a><br><b>Who has an account where</b></td>
<td width="33%" valign="top"><a href="site/src/shots/command-line.webp"><img src="site/src/shots/small/command-line.webp" alt="Commands on Dev Patel’s PC, in the Command Prompt or PowerShell. They have only the rights of whoever is signed in, and the student sees that it is open."></a><br><b>A command line on their PC</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/command-line-paste.webp"><img src="site/src/shots/small/command-line-paste.webp" alt="What was copied has three lines, and each one would run as soon as it arrives. So there is a question first."></a><br><b>Several lines at once? It asks</b></td>
<td width="33%" valign="top"><a href="site/src/shots/student-panel-command-line.webp"><img src="site/src/shots/small/student-panel-command-line.webp" alt="The student’s window says that Ms Okonkwo is using a command line on this PC."></a><br><b>And the student knows</b></td>
<td width="33%" valign="top"><a href="site/src/shots/sign-in.webp"><img src="site/src/shots/small/sign-in.webp" alt="Three teachers share this PC. Each has a password if they like, and their own plan, names, rules and reports."></a><br><b>Who is teaching?</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/teachers.webp"><img src="site/src/shots/small/teachers.webp" alt="Ms Okonkwo, Dr Adler and Mr Lind look after the same student PCs. Dr Adler has no password yet, and the window says what that means."></a><br><b>The teachers of this console</b></td>
<td width="33%" valign="top"><a href="site/src/shots/library.webp"><img src="site/src/shots/small/library.webp" alt="Seven people work on the server of a library over Remote Desktop. Each has a desk with their own screen, and the server has one of its own."></a><br><b>Everybody on a server</b></td>
<td width="33%" valign="top"><a href="site/src/shots/teachers-add.webp"><img src="site/src/shots/small/teachers-add.webp" alt="A new teacher gets a name that students see, a password if they want one, and a copy of the seating plan to start with."></a><br><b>Add a colleague</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/teachers-password.webp"><img src="site/src/shots/small/teachers-password.webp" alt="It keeps others at this PC from opening Roomwright as you. Nobody can look it up, not even an administrator."></a><br><b>Change your password</b></td>
<td width="33%" valign="top"><a href="site/src/shots/add-pcs.webp"><img src="site/src/shots/small/add-pcs.webp" alt="Save an enrolment file, install it on each PC, and the PC appears by itself. It decides what this console may do there: only look, run lessons, or everything."></a><br><b>Add student PCs</b></td>
<td width="33%" valign="top"><a href="site/src/shots/add-pcs-found.webp"><img src="site/src/shots/small/add-pcs-found.webp" alt="The enrolment file is saved, and four PCs that were set up with it have appeared in the list. One button adds them all."></a><br><b>New PCs turn up by themselves</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/names.webp"><img src="site/src/shots/small/names.webp" alt="A list from a spreadsheet, with a preview of what would change: five PCs get new names and groups, and one line belongs to none of them."></a><br><b>Names for a new school year</b></td>
<td width="33%" valign="top"><a href="site/src/shots/regroup.webp"><img src="site/src/shots/small/regroup.webp" alt="A desk moves to “Year 8 / Set 2”. Groups can be shown on their own, and rules can apply to one of them."></a><br><b>Groups inside groups</b></td>
<td width="33%" valign="top"><a href="site/src/shots/rename.webp"><img src="site/src/shots/small/rename.webp" alt="The name on the board can be anything. Without one, it is the PC’s own."></a><br><b>A name for every desk</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/action-log.webp"><img src="site/src/shots/small/action-log.webp" alt="What this console asked the student PCs to do, when, and whether it worked. Each PC keeps its own copy."></a><br><b>Everything is written down</b></td>
<td width="33%" valign="top"><a href="site/src/shots/remove.webp"><img src="site/src/shots/small/remove.webp" alt="The console forgets the PC and can’t see it any more. To bring it back, someone has to install a new enrolment file there."></a><br><b>Let a PC go</b></td>
</tr>
</table>
</details>

<details open>
<summary><b>Connect</b> (9 pictures)</summary>
<br>

<table>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/storage.webp"><img src="site/src/shots/small/storage.webp" alt="The dialog for the storage: Amazon S3 and compatible ones, Google, Azure, WebDAV, SFTP or FTP with encryption. New recordings go there by themselves, or only those that the teacher chooses."></a><br><b>Recordings in the school’s own storage</b></td>
<td width="33%" valign="top"><a href="site/src/shots/storage-sftp.webp"><img src="site/src/shots/small/storage-sftp.webp" alt="The first time, an SFTP server shows its key as a row of letters. Somebody compares them and confirms the server. After that, no other one can take its place."></a><br><b>Is it really that server?</b></td>
<td width="33%" valign="top"><a href="site/src/shots/recordings-storage.webp"><img src="site/src/shots/small/recordings-storage.webp" alt="Four recordings. Three of them are also in the storage, which a green cloud shows. Of the fourth, 26% has been sent."></a><br><b>What has arrived, and what is on its way</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/recordings-storage-problem.webp"><img src="site/src/shots/small/recordings-storage-problem.webp" alt="The server doesn’t accept the key. The list says why, which recordings are waiting and when it tries again. They stay on the PC until they have arrived."></a><br><b>Nothing gets lost when it fails</b></td>
<td width="33%" valign="top"><a href="site/src/shots/events.webp"><img src="site/src/shots/small/events.webp" alt="The dialog for events: a web address, a secret for the signature, and what is told. PCs, missing equipment and what teachers do are chosen. Raised hands, rules and recordings aren’t."></a><br><b>Let other systems know</b></td>
<td width="33%" valign="top"><a href="site/src/shots/history.webp"><img src="site/src/shots/small/history.webp" alt="The dialog for the shared history: which PostgreSQL database, which account, and for how long entries stay there. A line says that everything has arrived."></a><br><b>One history for several consoles</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/history-certificate.webp"><img src="site/src/shots/small/history-certificate.webp" alt="The console shows the fingerprint of a server that this PC doesn’t know, and asks whether it is the right one."></a><br><b>Is it really that database?</b></td>
<td width="33%" valign="top"><a href="site/src/shots/reports-everyone.webp"><img src="site/src/shots/small/reports-everyone.webp" alt="A report about the PCs of a colleague’s console, with the room behind each name. A switch leads back to this console’s own PCs."></a><br><b>A report about every room</b></td>
<td width="33%" valign="top"><a href="site/src/shots/action-log-everyone.webp"><img src="site/src/shots/small/action-log-everyone.webp" alt="The action log of every console that shares its history, with the teacher, the PC and what was done."></a><br><b>What colleagues did</b></td>
</tr>
</table>
</details>

<details open>
<summary><b>Install</b> (7 pictures)</summary>
<br>

<table>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/setup-choose.webp"><img src="site/src/shots/small/setup-choose.webp" alt="The installer asks who uses this PC. A teacher sees and helps the class from here and needs no administrator. Students let a teacher see and help, and that needs one."></a><br><b>One installer for everyone</b></td>
<td width="33%" valign="top"><a href="site/src/shots/setup-teacher.webp"><img src="site/src/shots/small/setup-teacher.webp" alt="The page before the console is installed: only for your own Windows account, with its size, its folder and a shortcut on the desktop if you like."></a><br><b>For a teacher’s PC</b></td>
<td width="33%" valign="top"><a href="site/src/shots/setup-teacher-done.webp"><img src="site/src/shots/small/setup-teacher-done.webp" alt="Roomwright is ready. Two buttons open the practice class or your own room, and a text says how to go on with the student PCs."></a><br><b>Ready to look around</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/setup-student.webp"><img src="site/src/shots/small/setup-student.webp" alt="The installer has found the enrolment file of Ms Okonkwo, Room 12. It lists what that console may do on this PC, and Install has a lock, because an administrator has to agree."></a><br><b>For a student’s PC</b></td>
<td width="33%" valign="top"><a href="site/src/shots/setup-student-done.webp"><img src="site/src/shots/small/setup-student-done.webp" alt="Ms Okonkwo can see this PC from now on. The page has its name and address, and tells students where they find Roomwright."></a><br><b>This PC is ready</b></td>
<td width="33%" valign="top"><a href="site/src/shots/empty.webp"><img src="site/src/shots/small/empty.webp" alt="The console before the first student PC. It says what to do next, and the list at the side explains what will be there."></a><br><b>A room to fill</b></td>
</tr>
<tr>
<td width="33%" valign="top"><a href="site/src/shots/about.webp"><img src="site/src/shots/small/about.webp" alt="The version, and the console’s own fingerprint. A student PC shows the same code if it trusts this console."></a><br><b>Which version is this?</b></td>
</tr>
</table>
</details>
<!-- /screenshots -->
