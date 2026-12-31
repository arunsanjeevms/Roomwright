# Interface specification

How Roomwright looks and behaves, and the rules that keep every window alike. It is
written for people who add or change a window. The values live in
[`theme.slint`](crates/rw-ui/ui/theme.slint) and the controls in
[`controls.slint`](crates/rw-ui/ui/controls.slint). If this document and the source
differ, the source is right and this needs a correction.

## The idea

A classroom whiteboard: cool white surfaces, a frame like aluminium, and four marker
colours that always mean the same thing. The room is the main thing on the screen, and
everything else is beside it. Roomwright's design, icons and wording are its own.

Three rules decide most questions:

1. **The seating plan comes first.** A teacher finds a student by where they sit, so
   nothing covers the room for longer than a decision takes.
2. **Colour never carries meaning alone.** Every state also has an icon and words.
3. **Only show what works.** There are no buttons for later, and a button that can't be
   used right now is pale, or gone if it never applies.

## Colours

| Name | Light | Dark | For |
|---|---|---|---|
| `board` | `#f1f4f6` | `#151b20` | The room, and the ground of every window |
| `panel` | `#ffffff` | `#1e262c` | Whatever lies on it: desks, the side panel, dialogs |
| `sunken` | `#e4e9ed` | `#10151a` | Places without a picture, and tracks of sliders |
| `frame` | `#c6cfd6` | `#394650` | Lines that only separate |
| `edge` | `#84929d` | `#7a8b97` | The outline of something to click or type into |
| `ink` | `#1a2329` | `#e8edf0` | Text |
| `soft` | `#51606b` | `#a6b4be` | Text that explains |
| `blue` | `#1a5bb8` | `#8bb8f7` | What you can act on, and what you have chosen |
| `green` | `#17734a` | `#74cf9f` | Connected, working, done |
| `orange` | `#9a4f06` | `#f2ad63` | Needs a look |
| `red` | `#b52a26` | `#f59a94` | Stopped, dangerous, or something that interrupts a student |
| `data` | `#c4559c` | `#c76bb0` | Bars and lines in charts, because the markers have a meaning |

Each marker has a `-wash` for the ground of a notice. Text on a marker is `on-marker`.

Text has a contrast of at least 4.8 to 1 on every surface and in both schemes, on its own
wash as well. The outline of a control has 3.2 to 1 on a panel. In the light scheme it has
2.9 on the board and 2.6 on `sunken`, so a control that stands there has a ground of its
own, `panel`.

The colours follow Windows until the teacher picks **Light** or **Dark** in the settings.

## Type

Atkinson Hyperlegible Next, which was made for readers with low vision: `1`, `l` and `I`,
or `0` and `O`, can't be confused in names of PCs and addresses. It comes with the program.

| Size | For |
|---|---|
| 12 px | Notes, counts, the line below a name |
| 14 px | Everything else |
| 17 px | Headings in a window |
| 24 px | The one thing a window says, such as a question to a student |

Weights are 400, 500, 600 and 700. Numbers in tables are aligned to the right.

## Icons

They are drawn for this project on a grid of 20 with lines 1.6 wide, and take the colour of
the text beside them. An icon without a word has a name for screen readers and a tooltip.
The website uses the same files.

## Controls

| Control | Height | Notes |
|---|---|---|
| Button | 38 px | At most one `primary` in a window: what most people came for. `danger` only for what can't be undone |
| Line with an action, in the side panel | 34 px | Icon, then words |
| Text field, list, segments | 34 to 38 px | Always with a visible name above or beside it |
| Tick box, switch | 30 px | A tick box takes effect with **Save**, a switch at once |

- Corners have a radius of 6 px. Shadows are only under what floats: dialogs, menus, short
  messages.
- Everything reacts within 120 ms. Nothing moves that nobody has asked for, except the
  alarm for missing equipment, which flashes for three seconds.
- The keyboard reaches everything. A blue ring shows where it is, but only while the
  keyboard is used. When a control disappears, the ring goes to a sensible place.
- `Esc` leaves a dialog without changing anything. `Enter` in a field with one line does
  what the blue button does.

## The console's window

It opens with 1280 by 800, and works down to 900 by 560.

| Part | What is in it |
|---|---|
| Menu | Everything the console can do, with its shortcut. It belongs to Windows |
| Bar at the top | Plan or grid, arranging, the group, the search, pausing, adding PCs |
| Bar below it, sometimes | What is going on for longer: eyes up, a shared screen, a voice, cameras, a countdown, an alarm. It always has the button that ends it |
| Room | Desks on the plan, or in a grid. Zooming out turns pictures into names |
| Side panel | Who is meant, what can be done with them, who needs help, what was sent, facts about one PC |
| Bar at the bottom | How many are connected, how old the pictures are, size of the pictures |

**A desk** has a picture, a name and one line below it. The line says the most important
thing: why there is no picture, or which program is in front, or for how long nobody has
touched the PC. Badges on the picture are for what stops the student (hand up, eyes up,
locked, being helped). Small signs in the lower right corner are for what goes on beside
it (rules, recording, sound, files).

**People on a server** have desks like everyone else. The desk only shows the person. Which
server they work on is a fact in the side panel, because on every desk it would be noise.
Whoever has signed out keeps the desk, and it says “Signed out” as long as the server is
there. Dialogs say when something would affect others on the same server.

**Who is meant** is the same everywhere: the chosen desks, or everyone who is shown if
none is chosen. The title of the side panel and of every dialog says it in words, such as
“Message to Amira Khan and 2 others”.

**Dialogs** are sheets in the middle of the window. They have a title, the question, and
the buttons at the lower right, with the one that does something at the very right. What
is deleted for good asks once more in the same place, and the button says what it does:
“Delete”, not “OK”.

**Short messages** at the bottom say what was done, for five seconds. Something that went
wrong and needs a decision is never only a short message.

## The student's side

Students see these windows while they work, so they are small, honest and easy to close,
unless the teacher needs the opposite.

| Window | Where | Rule |
|---|---|---|
| Sign | Beside the clock | Always there. Its window names every teacher who is connected and what they may do |
| Banner | Top of the screen, in the middle | While somebody looks closely, helps, locks, records, speaks or shows this screen. Names the teacher. Blue for looking and speaking, red for a lock, orange for everything in between. It can't be closed |
| Eyes up | All monitors | Dark and calm, with the teacher's words. The work underneath stays |
| Message or question | Middle | On top, and a click on **Got it** or an answer closes it, unless the teacher keeps it open |
| Notice | Lower right corner | What was just done here, and why something was closed. Goes away by itself |
| Countdown | Lower right corner | Before the PC switches off or the time is up. Can't be closed, but tells what to do |
| Call, camera | Middle, then a corner at the bottom | The student has to agree. The button that ends it is always in view |

While something covers the whole screen, the Start menu and other panels of Windows are
closed, because they would lie above it.

They never take the keyboard away from somebody who is typing, except for eyes up, a lock
and a message that has to be read.

## Words

- Say what happens, in the words of a school: “desk”, “room”, “hand out”. Not “client”,
  “deploy” or “session”.
- Buttons are verbs. Menus and buttons that open a dialog end with “…”.
- Say who: “Ms Okonkwo has locked your mouse and keyboard”, never “Input locked”.
- A problem comes with its reason and what to do: “Plan.docx is open there. Ask Amira to
  close it, then try again”.
- Sentence case, British spelling, no exclamation marks.
- Numbers and names instead of “some”: “14 of 23 have read it”.

## Accessibility

- Every control has a name for screen readers. The interface tests find controls by that
  name and by nothing else, so one without a name can't be tested.
- A field for a password never tells its contents.
- Live pictures have the student's name and state as their description.
- The windows work at 100 to 200% scaling. Texts may become longer than their line and
  then wrap, or end with “…” where the whole text is in a tooltip.

## Pictures of every window

`cargo xtask shots` draws every window with made-up students, in light and dark colours
and at 100, 125, 150 and 200%, and compares each with its approved picture in
[shots/approved](shots/approved). It takes some minutes, and shows in `shots/diff` what has
changed.

- An approved picture is a quarter of the window's size: enough to see that something has
  moved, is missing or has another colour, but not to notice a different letter.
- One picture counts for all four scalings, because a window has to look the same at each.
- Whatever never looks the same twice is see-through there and isn't compared: live screens,
  short messages, voices, and how far something has come.

If a window should look different from now on, look at `shots/actual/100` and run
`cargo xtask shots --approve`. With `--only room,rules`, both do the windows with these words
in their names only.

The pictures in [the guide](guide/README.md) come from the same programs:

```bash
tools/shots.sh target/shots                  # the console
cargo run -p roomwright-student --example student-shots -- target/student-shots 1.5
cargo run -p roomwright-setup --example setup-shots -- target/setup-shots 1.5
```
