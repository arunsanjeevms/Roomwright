# Get started

Roomwright has two halves. The console is for the teacher. A small program on each student
PC shows its screen to the console and does what the console asks, and it always tells the
student about it. One installer has both.

> The half for student PCs is new. It has been tried on real Windows 11 and Windows Server,
> but no school has used it yet. Try it on one spare PC before you set up a whole room.

## Install the console

<!-- INS-01 -->

You need 64-bit Windows 10 or 11. No administrator is needed, because the console is
installed only for your own Windows account.

1. Download [RoomwrightSetup.exe](https://github.com/arunsanjeevms/Roomwright/releases/latest/download/RoomwrightSetup.exe)
   and start it. Windows may warn you, because the installer isn't signed yet: choose
   “More info” and then “Run anyway”. Every release lists a checksum to compare first.
2. Choose **A teacher**.
3. Choose **Install**. When it is done, **Open the practice class** shows you around, and
   **Open Roomwright** starts with your own empty room.

![The installer asks who uses this PC. A teacher sees and helps the class from here and needs no administrator. Students let a teacher see and help, and that needs one.](../site/src/shots/setup-choose.webp)
![Roomwright is ready. Two buttons open the practice class or your own room, and a text says how to go on with the student PCs.](../site/src/shots/setup-teacher-done.webp)

## Look around in the practice class

<!-- INS-05 INS-04 -->

The practice class has 24 students who write, draw, browse and play in programs of their
own. They raise a hand, answer questions and switch their PCs off. Use it to learn
Roomwright, or to show it to colleagues.

- Choose **Help → Open a practice class**. It opens in a window of its own, beside your
  real room.
- Everything in it is made up. It runs on your PC only, and it is gone when you close it.
- Two things are real there: your own microphone, if you speak to the class, and whatever
  you save, such as pictures and collected files.

![The console with 24 desks in pairs, each showing its student’s screen. On the right are the actions for everyone, and below them whoever needs help: Priya Nair has a hand up, and a PC has lost some of its memory.](../site/src/shots/room.webp)

## Make an enrolment file

<!-- MAN-03 MAN-06 -->

A student PC only answers to consoles that it knows. An enrolment file introduces your
console to it. There is no class password that could leak: from then on, both sides know
each other by keys of their own, and everything between them is encrypted.

1. Choose **Room → Add student PCs…**, or press `Ctrl+N`.
2. Choose what this console may do. The student PCs check it, so nobody can go beyond it.

   | Choice | What it allows |
   |---|---|
   | **Viewer: see screens** | See the screens, look closely and save pictures |
   | **Teacher: run lessons** | Everything for a lesson: help, talk, share, files, rules, recording, power, reports and what a PC has |
   | **Admin: everything** | Also decide what the PCs note for reports, delete files on them, run programs that you hand out, see accounts and Wi-Fi names in the PC report, and use a command line |

3. Under **Works for**, choose how long PCs can join with this file. PCs that have joined
   stay, also after that.
4. Tick **Teachers may ask students to switch their camera on** if you want that. With
   the Admin role you can also allow reports to name every web page.
5. Choose **Save file…**.

Whoever has the file can add a PC to your room, so keep it away from students. It never
lets anyone into a PC that hasn't installed it.

![Save an enrolment file, install it on each PC, and the PC appears by itself. It decides what this console may do there: only look, run lessons, or everything.](../site/src/shots/add-pcs.webp)

## Set up a student PC

<!-- INS-01 -->

This needs an administrator on each PC, once.

1. Copy `RoomwrightSetup.exe` and the enrolment file to a USB stick, side by side.
2. Start the installer on the student PC and choose **Students**.
3. The file beside the installer is found by itself. Otherwise pick it with **Choose…**.
   Read what the console will be allowed to do.
4. Choose **Install**, and agree when Windows asks for an administrator.

At the end you see the name and the address of the PC. From now on Roomwright starts with
Windows, before anybody signs in, and a sign beside the clock shows that it is there.

To let another teacher in as well, run the installer again with that teacher's enrolment
file. Nothing else changes.

![The installer has found the enrolment file of Ms Okonkwo, Room 12. It lists what that console may do on this PC, and Install has a lock, because an administrator has to agree.](../site/src/shots/setup-student.webp)
![Ms Okonkwo can see this PC from now on. The page has its name and address, and tells students where they find Roomwright.](../site/src/shots/setup-student-done.webp)

## Add the PCs to your room

<!-- MAN-01 MAN-02 -->

Leave **Add student PCs** open on the console. PCs on the same network turn up at the
bottom by themselves, a few seconds after they were set up.

- Choose **Add** beside a PC, or the button that adds all of them.
- PCs on another network, or behind a VPN, don't turn up. Type a name, an address such as
  `10.0.4.17`, or a range such as `10.0.4.10 - 10.0.4.60`, and choose **Add**.
- **Search the network** looks once more.
- If a firewall or a VPN keeps the console from reaching the PCs, they can call the
  console instead. Turn on **Let student PCs connect to this console** in
  **Room → Settings…** before you save the enrolment file.

![The enrolment file is saved, and four PCs that were set up with it have appeared in the list. One button adds them all.](../site/src/shots/add-pcs-found.webp)
![The console before the first student PC. It says what to do next, and the list at the side explains what will be there.](../site/src/shots/empty.webp)

## Set up many PCs at once

<!-- INS-02 -->

The installer also works without a window, for Group Policy, Intune or a script. Run it as
an administrator or as the system:

```text
RoomwrightSetup.exe --student --silent --enrol "\\server\share\Room 12.rwenrol"
```

It may run at every start of the PC. It only does something if Roomwright is missing or
older, or if the PC doesn't know this file yet, and it says nothing about a file that has
expired in the meantime.

| It ends with | Meaning |
|---|---|
| `0` | Everything is fine |
| `1` | It didn't work. Nothing was changed |
| `2` | An option that it doesn't know |
| `3` | It needs an administrator |

The console can be installed in the same way, for the Windows account that runs it:
`RoomwrightSetup.exe --silent`, with `--desktop-shortcut` if you like.

![Ms Okonkwo can see this PC from now on. The page has its name and address, and tells students where they find Roomwright.](../site/src/shots/setup-student-done.webp)

## End a lesson

**Room → Close Roomwright** ends the console. Locks, eyes up, a shared screen, calls and
limits for the sound end with it. Rules go on, because they belong to the PCs: end them
first if you don't want that. If files are still on their way, Roomwright asks before it
closes.

## Update and remove Roomwright

<!-- INS-03 -->

To update a PC, start the newer installer on it. Your room, the rules and the enrolment
stay as they are, and a student PC needs no enrolment file for it. If something goes wrong
halfway, the old version stays.

To remove it, open Windows settings, Installed apps, and choose “Roomwright teacher
console” or “Roomwright student PC”.

- On a student PC, this first takes back every rule that Roomwright has set in Windows,
  and deletes its notes and settings.
- On a teacher's PC, your room and your settings stay, in case you install it again. To
  delete them too, delete the folder `%LOCALAPPDATA%\Roomwright` afterwards.
- Without a window, as an administrator:
  `"C:\Program Files\Roomwright\roomwright-uninstall.exe" --student --silent`

![The page before the console is installed: only for your own Windows account, with its size, its folder and a shortcut on the desktop if you like.](../site/src/shots/setup-teacher.webp)
