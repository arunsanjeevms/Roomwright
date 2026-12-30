# Look after the room

## Give desks names and groups

<!-- MAN-04 SEE-12 -->

- **Desks → Rename…** (`F2`) gives a desk any name. Leave it empty to use the PC's own.
- **Desks → Move to a group…** (`Ctrl+G`) puts desks into a group, such as `Year 8`. With
  a slash it goes into a group inside a group: `Year 8 / Set 2`. You can look at one group
  only, and give it rules of its own.

For a new school year there is a quicker way:

1. Choose **Desks → Save the names as a list…**, and open the file in Excel or another
   spreadsheet.
2. Change the names and groups and save it as CSV. The columns are the PC, the name and
   the group. An empty cell changes nothing.
3. Choose **Desks → Names from a list…**. You see what would change before you choose
   **Use this list**.

![The name on the board can be anything. Without one, it is the PC’s own.](../site/src/shots/rename.webp)
![A desk moves to “Year 8 / Set 2”. Groups can be shown on their own, and rules can apply to one of them.](../site/src/shots/regroup.webp)
![A list from a spreadsheet, with a preview of what would change: five PCs get new names and groups, and one line belongs to none of them.](../site/src/shots/names.webp)

## Share one console between several teachers

<!-- MAN-07 -->

If several teachers use the same teacher PC, each can have a seating plan, names, rules,
reports and settings of their own. The student PCs are the same for all.

1. Choose **Room → Teachers…** and then **Add a teacher…**.
2. Type the name as students should see it. If you like, set a password, and tick **Start
   with a copy of my seating plan**.
3. Choose **Add this teacher**.

From now on, Roomwright asks who is teaching when it opens. **Room → Sign out** leads back
to that question.

- A password can't be looked up by anybody. If you forget yours, a colleague who can still
  sign in sets a new one. If nobody can, every student PC has to be enrolled again.
- One teacher without a password leaves the door open for everyone, and the window says
  so.
- Removing a teacher deletes their plan, rules, reports and settings on this PC.

![Three teachers share this PC. Each has a password if they like, and their own plan, names, rules and reports.](../site/src/shots/sign-in.webp)
![Ms Okonkwo, Dr Adler and Mr Lind look after the same student PCs. Dr Adler has no password yet, and the window says what that means.](../site/src/shots/teachers.webp)
![A new teacher gets a name that students see, a password if they want one, and a copy of the seating plan to start with.](../site/src/shots/teachers-add.webp)
![It keeps others at this PC from opening Roomwright as you. Nobody can look it up, not even an administrator.](../site/src/shots/teachers-password.webp)

## Use several consoles for the same PCs

<!-- MAN-05 -->

Teachers with a PC each can look after the same student PCs at the same time. Install each
teacher's enrolment file on them, one after the other.

- Only one of them has a student's mouse at a time, and only one shows a screen there.
- The panel says who else is connected, and who has locked a PC. Only that teacher can
  unlock it.
- Students see the name of everyone who can see their screen.

![Ms Okonkwo, Dr Adler and Mr Lind look after the same student PCs. Dr Adler has no password yet, and the window says what that means.](../site/src/shots/teachers.webp)
![The window behind the icon near the clock. It names every teacher who is connected, and says that Ms Okonkwo is looking at this screen. The button at the bottom puts a hand up.](../site/src/shots/student-panel.webp)

## Look after students on a Remote Desktop server

<!-- MAN-11 -->

If many people work on one Windows Server over Remote Desktop, each of them gets a desk of
their own, as if everybody had a PC.

1. Enrol the server like any other student PC. This is needed only once.
2. Whoever signs in turns up in the room by themselves, under the name of their account and
   in the group of the server. **Rename…** gives them a better one.
3. When they sign out, their desk stays where it is and says **Signed out**. Next time they
   are in the same place.

Everything works as with a PC: pictures, help, messages, files, programs, reports and
rules. They hold for that one person, and nobody else on the server notices. A few things
belong to the server itself:

- Shutting down, restarting and sleeping only work from the server's own desk, because
  others may be working there. If somebody is, Windows refuses unless you insist.
- Printing and the internet can only be switched off for everybody. Give that rule to the
  server's own desk.
- Rules for the server's own desk count for everybody who works on it, also for
  administrators. Leave it out if you mean the students only.
- Missing equipment and the PC report are about the server, so you find them at its desk.

A server that is set up for Remote Desktop is recognised by itself. If yours isn't, write
`workplaces = true` into `C:\ProgramData\Roomwright\Student\student.toml`, above the first
line in square brackets, and restart the service **Roomwright**. Citrix and similar
products haven't been tried.

![Seven people work on the server of a library over Remote Desktop. Each has a desk with their own screen, and the server has one of its own.](../site/src/shots/library.webp)

## Notice missing equipment

<!-- MAN-12 -->

Roomwright knows the memory, the drives, the screens, the keyboards and the mice of every
PC, with their serial numbers. If something is gone, you hear about it.

- An alarm appears across the top of the console, and the desk is marked. It says what is
  missing, when it was last there and who was signed in.
- **Class → Equipment…** (`Ctrl+I`) lists **Missing**, **Everything** and **What
  happened**. **Save as a table…** is good for an inventory.
- If you have replaced or taken away a part yourself, choose **All right as it is…**.
- **Sound the alarm on this PC too** makes it heard.

The PCs watch by themselves, also while no console is open, and tell you when they connect.
A missing part that turns up in another PC of yours is recognised by its serial number.
PCs that nobody has seen for three days, while others were on, are listed as well.

What it can't notice: memory is only counted when the PC starts, so that takes until the
next start. A screen counts as missing after ten minutes. USB drives and phones come and
go, so they are shown but never missed. Built-in cameras, Bluetooth and the screens of
laptops aren't watched, because a key or the lid switches them off.

![The alarm across the top: 8 GB of memory is missing from Uma Berg’s PC, last there yesterday at 15:42. It says who was signed in, and the desk is marked.](../site/src/shots/equipment-alarm.webp)
![The missing part with its name, its place, its serial number, and when it was last there.](../site/src/shots/equipment.webp)
![168 parts of 24 PCs: memory, drives, screens, keyboards and mice, each with its serial number. The list can be searched and saved as a table.](../site/src/shots/equipment-all.webp)

## Look up what a PC is and has

<!-- MAN-08 -->

1. Choose one or more PCs, and then **PCs → PC report…** (`Ctrl+Shift+I`).
2. **Overview** has the model, Windows, the memory and the drives. A drive with less than
   a tenth of its space left is marked.
3. **Programs** shows what is installed, and which PCs lack it. **Network** has the
   addresses.
4. **Accounts** needs the Admin role, and so do the names of Wi-Fi networks and nearby
   devices.
5. **Save as a workbook…** makes a file for Excel with a sheet for each kind.

Students are told that you looked. Passwords of Wi-Fi networks or mail accounts are never
read.

![Model, processor, Windows, memory and the fullest drive of each PC. One has only 8.8 GB left, and is marked.](../site/src/shots/pc-report.webp)
![Ella Novak’s PC from its serial number to its drives and its version of Windows.](../site/src/shots/pc-report-one.webp)
![Each program with its version, and on which PCs it is or is missing.](../site/src/shots/pc-report-programs.webp)
![The network address, the hardware address and the gateway of each PC. It can all be saved as a workbook.](../site/src/shots/pc-report-network.webp)
![The accounts on each PC, with their rights and when they last signed in. Only consoles with the administrator’s role see this page.](../site/src/shots/pc-report-accounts.webp)

## Use a command line

<!-- MAN-09 -->

This is for administrators who know what they are doing, and it needs the Admin role.

1. Choose one PC, and then **PCs → Command line** (`Ctrl+Shift+T`).
2. Choose **Command Prompt** or **PowerShell**, and type.

Commands have the rights of the student who is signed in, not those of an administrator.
The student sees that a command line is open, for as long as it is. Both action logs note
who opened it, but not what was typed. If you paste several lines, Roomwright asks first,
because each one runs as soon as it arrives.

![Commands on Dev Patel’s PC, in the Command Prompt or PowerShell. They have only the rights of whoever is signed in, and the student sees that it is open.](../site/src/shots/command-line.webp)
![What was copied has three lines, and each one would run as soon as it arrives. So there is a question first.](../site/src/shots/command-line-paste.webp)
![The student’s window says that Ms Okonkwo is using a command line on this PC.](../site/src/shots/student-panel-command-line.webp)

## Read the action log

<!-- MAN-10 -->

**Room → Action log…** lists what was done from this console: when, on which PC, and
whether it worked. Each student PC keeps a list of its own, and shows the last entries in
Roomwright's window. Neither can be changed from here.

![What this console asked the student PCs to do, when, and whether it worked. Each PC keeps its own copy.](../site/src/shots/action-log.webp)

## Check that a PC knows your console

<!-- MAN-03 -->

Every console has a fingerprint, a row of letters and digits. **Help → About Roomwright**
shows yours, and Roomwright's window on a student PC shows the consoles that it knows. If
both are the same, the PC knows this console and not one that only has its name.

![The version, and the console’s own fingerprint. A student PC shows the same code if it trusts this console.](../site/src/shots/about.webp)
![The window behind the icon near the clock. It names every teacher who is connected, and says that Ms Okonkwo is looking at this screen. The button at the bottom puts a hand up.](../site/src/shots/student-panel.webp)

## Remove a PC from the room

<!-- MAN-01 -->

Choose the desk, and then **Desks → Remove…**. The console forgets the PC, its name and its
place. The program on the student PC stays, and it still knows your console until it is
[removed there](start.md#update-and-remove-roomwright). To bring the PC back, install an
enrolment file on it once more.

![The console forgets the PC and can’t see it any more. To bring it back, someone has to install a new enrolment file there.](../site/src/shots/remove.webp)
