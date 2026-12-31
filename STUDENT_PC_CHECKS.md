# Checks on a real student PC

`cargo xtask real` installs Roomwright on a real Windows, holds a lesson and removes it
again. GitHub's PCs do that for every release, and [TEST_REPORT.md](TEST_REPORT.md) says
what came out. This list is for what a program can't judge, or what those PCs don't have:
a person in front of the screen, loudspeakers, a camera, a second monitor, USB sticks,
a printer, a power button.

Use a PC that may be changed and restarted, with 64-bit Windows 10 or 11 and nobody's
work on it. Tick a box only for what you have seen yourself, and write down what happened
if it went wrong.

## Prepare

1. Install the teacher console on your own PC with `RoomwrightSetup.exe`.
2. Choose **Room → Add student PCs…**, pick **Admin: everything**, tick both boxes about
   web pages and cameras, and save the enrolment file.
3. Put `RoomwrightSetup.exe`, the enrolment file and `tools/check-student.ps1` on a USB
   stick.
4. On the student PC, make two accounts without administrator rights, such as `amira`
   and `ben`.

## 1. Installing and removing, by script

In a PowerShell window that was opened as an administrator, on the student PC:

```powershell
powershell -ExecutionPolicy Bypass -File E:\check-student.ps1 -Setup E:\RoomwrightSetup.exe `
    -Enrolment "E:\Room 12.rwenrol" -ThisPcIsForTests
```

- [ ] It ends with "Everything is fine".

## 2. Installing by hand

- [ ] Signed in as `amira`: start the installer from the stick and choose **Students**.
      The enrolment file is found by itself, and the window says who may do what.
- [ ] **Install** makes Windows ask for an administrator. After **No**, the installer
      says that nothing was changed.
- [ ] After **Yes**, "This PC is ready" appears, with the PC's name and address.
- [ ] In the console, the PC turns up under **Add student PCs** within ten seconds, and
      **Add** puts it into the room with a live picture.
- [ ] The Roomwright sign is beside the clock. Its window names the console and says
      what it may do.
- [ ] After a restart, the PC comes back in the room before anybody signs in.
- [ ] Signing in as `ben` shows the sign there too. Fast switching between both users
      works.
- [ ] Windows settings, Installed apps lists "Roomwright student PC". `ben` can't remove
      it without an administrator.

## 3. Seeing and helping

- [ ] The picture on the desk goes on after a Windows prompt for an administrator, after
      Ctrl+Alt+Del and after locking the PC. Those screens themselves are never shown.
- [ ] A second monitor can be chosen.
- [ ] In a close-up, the student sees the banner. With **Mouse and keyboard**, typing
      `@ € { } \ ß` arrives on a German keyboard, and the clipboard goes both ways.
- [ ] **Lock mouse and keyboard** holds, and ends within ten seconds after the console's
      network cable is pulled.
- [ ] **Eyes up** covers all monitors and goes away again.
- [ ] Messages, questions, a raised hand and a shared screen look right and can be used.
- [ ] Speaking to the PC is heard. A call has to be accepted, and both sides hear each
      other. **Hang up** works on both sides.
- [ ] The student can switch the camera on when asked, sees the same picture, and can
      switch it off.

## 4. Files, programs and power

- [ ] Handed-out files arrive in the folder that was chosen, also with a file of the same
      name there. `ben` can open and change them.
- [ ] Collecting brings the work back. Deleting puts files into the Recycle Bin.
- [ ] Opening a program and a website brings them to the front. Closing programs works,
      and asks about work that isn't saved.
- [ ] The command line runs in the student's session.
- [ ] Volume, mute, screensaver and **Show the desktop** work.
- [ ] Lock, sign out, sleep, hibernate, restart and shut down work, with a countdown
      where work could be lost.
- [ ] The PC wakes over the network. It usually has to be allowed in the BIOS first.

## 5. Rules

For each: begin the rule, look, end it, and look whether everything is as before.

- [ ] A blocked program closes, and the student is told why.
- [ ] Only two websites allowed: in Edge, Chrome, Brave and Firefox, others show the
      browser's own notice, with and without restarting the browser. Private windows
      too.
- [ ] USB storage and CDs: blocked at once, or after they were plugged in again?
- [ ] Printing is off, and works again afterwards.
- [ ] Internet off: the student's PC reaches no website, but the console still sees it.
- [ ] The choices behind Ctrl+Alt+Del go away and come back.
- [ ] A time limit counts down, "More time" takes the teacher's password, and the PC
      does what was chosen when the time is over.
- [ ] Rules go on with the console closed, and after a restart.
- [ ] With rules active for `amira` and `ben` signed in, uninstall Roomwright: every rule
      is gone for both.

## 6. Notes, recording and equipment

- [ ] A recording of the real screen plays, also one that goes into a network folder.
- [ ] Reports show programs, websites and times that match what was done, and the student
      is told about them.
- [ ] **PC report** lists programs, the network and accounts.
- [ ] Unplug the mouse, the keyboard and a monitor: the console says so. For memory, shut
      down, take a module out and start again: the alarm names what is missing.
- [ ] Switching a monitor off isn't taken for a theft.

## 7. A Remote Desktop server

Only if you have one, and while nobody else needs it.

- [ ] Install Roomwright on the server and add it to the room. Whoever signs in turns up
      within ten seconds, in the server's group and with their own screen.
- [ ] Two people at the same time: a message, eyes up and a rule for one of them don't
      reach the other.
- [ ] Notes and reports have the right name for each.
- [ ] Signing out leaves the desk where it is, as **Signed out**. Signing in again brings
      it back with its rules.
- [ ] **Power…** for one of them says that others may be working on the same server.

## 8. Several teachers and a longer run

- [ ] Install a second teacher's enrolment file. Both see the PC, and only one at a time
      has the mouse and keyboard.
- [ ] After a school day, the service uses no more memory than in the morning.
- [ ] Update with a newer installer while a student works: they notice no more than the
      sign going away for a moment.
- [ ] Uninstall by hand from Installed apps. The sign, the service and
      `C:\ProgramData\Roomwright` are gone.
