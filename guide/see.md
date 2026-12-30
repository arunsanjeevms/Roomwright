# See the class

## Read a desk

<!-- SEE-01 SEE-08 SEE-12 SEE-13 -->

Every student PC has a desk with a live picture of its screen, the student's name and the
program in front. Whoever signs in is shown by name, also when students swap places.

If there is no picture, the desk says why:

| The desk says | What it means |
|---|---|
| Nobody signed in | The PC is on, and waits for somebody to sign in |
| Sign-in screen | Windows asks for a password or for permission there. Roomwright never shows that |
| Paused | You have stopped the pictures |
| Off since 09:40 | You switched it off, or it told the console that it is shutting down |
| Not connected | The connection was lost, or the PC is somewhere else |
| Needs a Roomwright update | The two versions don't understand each other. Update the older one |

Small signs in the corner of a desk show what is going on there: a raised hand, a locked
keyboard, rules, a recording, sound that is off, or files on their way. Point at one to
read what it means.

![The console with 24 desks in pairs, each showing its student’s screen. On the right are the actions for everyone, and below them whoever needs help: Priya Nair has a hand up, and a PC has lost some of its memory.](../site/src/shots/room.webp)
![Two PCs have just started and say “Nobody signed in”. One shows its sign-in screen, which Roomwright never looks at. One isn’t connected, and says since when.](../site/src/shots/locked-windows.webp)

## Put the desks where they stand

<!-- SEE-02 -->

The seating plan works best if it looks like your room, because then you find a student
where you expect them.

1. Choose **Desks → Arrange desks**.
2. Drag a desk to its place. To move several together, choose them first.
3. **Line up in rows** makes a tidy start. It is also in the menu, as **Desks → Line desks up
   in rows**.
4. Choose **Done**. Nothing can be moved by accident after that.

If places don't matter, use **View → Grid**, or press `Ctrl+2`. `Ctrl+1` leads back to the
seating plan.

![While arranging, desks can be dragged one by one or several together, or lined up in rows. A bar across the top explains it and has the button for when it’s done.](../site/src/shots/arranging.webp)
![All desks side by side without gaps, for labs where the place doesn’t matter.](../site/src/shots/room-grid.webp)

## Choose who you mean

<!-- SEE-05 -->

What you do goes to the desks that you have chosen, or to everyone if you have chosen
nobody. The panel on the right always says who that is.

- Click a desk to choose it. Hold `Ctrl` for one more, and `Shift` for all in between. Or
  draw a frame around several.
- **Desks → Choose everyone** and **Desks → Choose nobody** do what they say. `Esc` also
  chooses nobody.
- Choose a group beside the search field at the top to see only that group. Then
  “everyone” means the group.
- Type part of a name in **Find a student**.
- **View → Only connected PCs** hides all desks that are off or away.

A click with the right mouse button on a desk opens a menu with everything you can do
there.

![Four desks are chosen. The panel now says “4 desks”, and everything in it is for these four: messages, files, rules, a picture of each screen, and more.](../site/src/shots/chosen-several.webp)

## Change how the pictures arrive

<!-- SEE-03 SEE-04 SEE-06 SEE-07 -->

- **View → Larger pictures** (`Ctrl+=`), **View → Smaller pictures** (`Ctrl+-`) and **View
  → Fit everyone** (`Ctrl+0`) change their size. Holding `Ctrl` while you turn the mouse
  wheel does it too.
- **View → Refresh now** (`F5`) fetches a new picture of everyone at once.
- **View → Pause pictures** (`Ctrl+P`) stops them until you press it again. Everything
  else goes on working.
- **View → Full screen** (`F11`) uses the whole screen, and **View → Side panel** (`F9`)
  hides the panel.
- **Room → Settings…** (`Ctrl+,`) decides how often a new picture comes, how sharp it is,
  and whether you see every monitor of a student or only the main one. Fewer and lighter
  pictures help on a slow network.

The settings are also the place for the name that students see, and for light or dark
colours.

![The settings: the teacher’s name as students see it, how often a new picture comes, its quality, whether to show every monitor, and the colours of the console.](../site/src/shots/settings.webp)

## See who needs you

<!-- SEE-10 TLK-05 -->

The list **Needs you** in the panel has everyone who waits for something, the longest wait
first: raised hands, programs and websites that the rules have stopped, missing equipment
and lost connections.

- A click on a name chooses that desk.
- Students put a hand up with the button in Roomwright's window beside the clock.
- When you have helped, choose **Take the hand down**. **Class → Take hands down**
  (`Ctrl+H`) does it for everyone you have chosen.
- Desks also say how long somebody hasn't touched the mouse and keyboard.

![Priya Nair has had a hand up for a minute. The desk says so, and so does the list at the side, with the longest wait at the top.](../site/src/shots/hand.webp)

## See students through their cameras

<!-- SEE-14 -->

In an online lesson, or with students in another room, it helps to see faces. You can ask
for a camera, but only the student can switch it on.

1. This has to be allowed in the enrolment file: **Teachers may ask students to switch
   their camera on**.
2. Choose the students and then **Class → Ask for their cameras** (`Ctrl+Shift+D`).
3. Each student reads who is asking, and chooses **Switch my camera on** or **Not now**.
   They have 45 seconds.
4. **Show faces large** in the bar at the top swaps the face and the screen on every desk.
5. **Stop the cameras** ends it. Students can end it at any time, too.

Students see the same picture as you, for as long as you see it. It is never recorded, and
it is left out when their screen is recorded or shown to the class. It ends by itself when
the PC is locked, somebody signs out or the connection is lost. With fewer students at
once, the pictures get larger and smoother.

![Most of the class has switched the camera on, and each desk shows a small picture of the student in the corner of their screen. The students are drawings. The bar says that one camera is in use elsewhere and that Leo Rossi hasn’t answered yet.](../site/src/shots/cameras.webp)
![Every desk shows the student, with their screen small in the corner.](../site/src/shots/cameras-faces.webp)
![23 students have been asked to switch their cameras on, and their desks say so. A message says that one PC has no camera.](../site/src/shots/cameras-asked.webp)
![Ms Okonkwo would like to see you. Your camera goes on if you agree. The buttons say Not now and Switch my camera on.](../site/src/shots/student-camera-asked.webp)
![A small window on the student’s PC shows what their own camera sees and says that Ms Okonkwo sees them. A red button switches the camera off.](../site/src/shots/student-camera-on.webp)
![Kira Tanaka’s drawing fills the window, with the picture from their camera in the lower right corner.](../site/src/shots/cameras-close-up.webp)

## Save a picture of a screen

<!-- SEE-09 -->

Choose the desks and then **Desks → Save a picture** (`Ctrl+S`). You get one PNG file for
each student, named after the student and the time, in the folder `Roomwright` of your
pictures. The same button is in the close-up window.

![Four desks are chosen. The panel now says “4 desks”, and everything in it is for these four: messages, files, rules, a picture of each screen, and more.](../site/src/shots/chosen-several.webp)
![Kira Tanaka’s drawing fills the window, with several new pictures a second. The bar below chooses between light, balanced and sharp pictures, and between fitting the window and actual size.](../site/src/shots/close-up.webp)

## What students always see

<!-- TLK-05 -->

Roomwright is never hidden from the people it shows:

- A sign beside the clock is there as long as the program runs. A click opens a window
  that names every teacher who is connected, and says what each one is doing right now.
- A banner hangs at the top of the screen while a teacher looks closely, uses the mouse,
  locks the keyboard, records, speaks or shows the screen to others.
- The same window lists the rules for this PC, whether it keeps notes, and what was done
  here lately.

The console can't switch any of this off.

![The window behind the icon near the clock. It names every teacher who is connected, and says that Ms Okonkwo is looking at this screen. The button at the bottom puts a hand up.](../site/src/shots/student-panel.webp)
![It hangs at the top of the student’s screen for as long as a teacher looks closely: Ms Okonkwo is looking at your screen.](../site/src/shots/student-banner.webp)
