# Set rules

Rules say what may be used on a student PC: programs, websites, USB drives, printing, sound
and time. You put them together once, give them a name such as “Exam”, and switch them on
with a few clicks.

## Use a set of rules

<!-- RUL-09 RUL-10 RUL-11 -->

1. Choose the students, a group, or nobody for the whole class.
2. Choose **Class → Rules…** (`Ctrl+R`) and pick a set.
3. Under **How long**, choose until when it applies. After that, the rules from before
   apply again.
4. Choose **Use**.

The student PCs keep to the rules by themselves, also after a restart, without a network,
and while the console is closed. A PC that is off gets them when it is back. If you change
a set later, the PCs that use it get the change.

You can give different rules to a group or to one student. The panel says which rules the
chosen desks have.

![Exam, No games, Quiet, One hour a day and Rivers project. The PCs keep to the rules by themselves, also after a restart and while the console is closed.](../site/src/shots/rules-now.webp)
![Every desk has the sign of the rules. Hugo Silva has tried Star Hopper, so his name is in the list at the side.](../site/src/shots/rules-board.webp)
![Two students get the rules of the rivers project for an hour. After that, the usual ones apply to them again.](../site/src/shots/rules-for-a-while.webp)

## Choose which programs may run

<!-- RUL-01 RUL-05 -->

In **Class → Rules…**, choose **New rules…**, or change one that is there. The first page,
**Programs**, has four ways:

| Choice | What may run |
|---|---|
| **All** | Every program |
| **All except these** | Every program that isn't in the list |
| **Only these** | The programs in the list, and Windows itself |
| **None** | Windows itself |

- Write one program on each line: a name such as `game.exe`, a pattern such as
  `game*.exe`, or a folder such as `C:\Games`.
- **Add one that is open** offers whatever runs in the room at the moment.
- **Add from a file…** and **Save to a file…** take whole lists from one PC to another.
  They are plain text.

A forbidden program closes with a notice that says why. If it was open when the rules
came, students have a minute to save. Who tried something appears under **Needs you**.

![The rules for a project week allow every program except four. New ones can be picked from what is open right now, or read from a file.](../site/src/shots/write-rules-list.webp)
![A notice on Hugo’s screen: Star Hopper was closed, the rules don’t allow it right now.](../site/src/shots/rules-student.webp)

## Choose which websites may open

<!-- RUL-02 RUL-03 RUL-04 -->

The page **Websites** has the same four ways.

- Write a website such as `example.com`, or a part of one such as `example.com/games`.
- **Also blocked: words in the title** closes pages whose title has one of these words. It
  only looks at the title, not at the text of a page.
- **A blocked page** says what happens then: it closes, it closes with a notice in your own
  words, or it makes way for another page.
- **No internet at all** cuts the PC off from everything outside the school. The school's
  own network goes on working, and so does Roomwright.

It works in Edge, Chrome, Brave and Firefox. Firefox reads the list when it starts, so a
Firefox that is already open needs a restart to keep to it fully. A web proxy inside the
school would still lead outside with **No internet at all**.

![Two websites are allowed. Pages with “game” or “quiz” in the title stay closed, and students read why, in your own words. The internet can be switched off altogether.](../site/src/shots/write-rules-pages.webp)

## Switch off parts of the PC

<!-- RUL-07 RUL-12 -->

The page **The PC** has the rest: USB drives, CDs and DVDs, printing and the Task Manager.
Under **Missing after Ctrl+Alt+Del** you take choices off that Windows screen, such as
**Switch user**. The keys themselves always work. **Sound** can be left to the students,
limited, or silent.

This uses the ordinary policies of Windows. When the rules end or Roomwright is removed,
everything is as it was before.

![For an exam there are no USB drives, no CDs, no printing and no Task Manager, and the sound is off. Choices can also be taken off the screen after Ctrl+Alt+Del.](../site/src/shots/write-rules-the-pc.webp)

## Limit the time at the PC

<!-- RUL-08 RUL-13 -->

A daily limit counts the minutes that each student works, by name and not by PC. Pauses
don't count.

1. On the page **Time limit**, tick **Limit how long each student can use the PC in a
   day** and type the minutes.
2. Choose what happens when the time is up: the student is signed out, Windows locks, or
   the PC shuts down, restarts, sleeps or hibernates.
3. Choose how long the countdown before it is, and if you like, what students read five
   minutes before the end.

To give somebody more time, choose their desk and then **Class → Give more time…**. The
minutes count for today, and only for whoever is signed in there now.

It also works without the console: with **Your password for more time** in the rules, you
can walk over, choose **More time…** on the student's screen and type the password. The
PC keeps only a scrambled form of it. Nobody can read it there.

![Kira Tanaka has a daily limit. The panel offers to give more time.](../site/src/shots/time-limit.webp)
![The teacher can give between 5 and 60 minutes. They count for today, and only for whoever is signed in now.](../site/src/shots/more-time.webp)
![A notice beside Kira’s drawing: Ms Okonkwo gave you 15 minutes more.](../site/src/shots/time-limit-student.webp)
![A teacher who walks past can type a password there and give more time without the console.](../site/src/shots/student-more-time.webp)
![45 seconds until the student is signed out, with the advice to save, and a button for more time. Notices of what the rules have closed are below it.](../site/src/shots/student-time-up.webp)

## Let rules follow the timetable

<!-- RUL-11 -->

On the page **When**, choose **At certain times of the week**, tick the days and set the
hours, such as Monday from 08:00 to 09:30. **Another time** adds more. Use the set once,
and the PCs switch it on and off by their own clock.

![Rules can come and go at certain times of the week, by the school’s clock.](../site/src/shots/write-rules-times.webp)

## Pause or end the rules

<!-- RUL-06 -->

- **Class → Pause the rules** lifts them for a moment, for example to look something up.
  The same item brings them back.
- **Class → End the rules** takes them off the chosen PCs. The set stays in your list.

In the menu of a desk you find the same things under **Rules**: **Choose rules…**,
**Pause the rules**, **Resume the rules** and **End the rules**.

![The rules are paused for everyone, and one click brings them back.](../site/src/shots/rules-paused.webp)

## What students see of the rules

<!-- RUL-01 RUL-08 -->

Roomwright's window beside the clock says in plain words what applies, who set it, until
when, and how many minutes are left today. Rules are never a riddle.

A student who knows Windows well can end the visible part of Roomwright for a moment,
because it runs with the student's own rights. It starts again by itself. Rules help a
class to stay on track. They don't replace a teacher in an important exam.

![The student’s own window says what applies during the geography exam, who set it, and how many minutes are left today.](../site/src/shots/student-panel-rules.webp)
