# When something doesn't work

## A student PC doesn't turn up

Go through this list from the top:

1. Is somebody else's console open on the teacher PC, or is it the practice class? The
   title of the window says so.
2. Is the PC on, and does it have the Roomwright sign beside the clock? If not, run the
   [installer](start.md#set-up-a-student-pc) on it once more.
3. Did it get the enrolment file of *this* console? Compare the
   [fingerprints](manage.md#check-that-a-pc-knows-your-console).
4. Are both PCs on the same network? If not, type the address of the student PC in **Room →
   Add student PCs…**. The installer shows the address, and so does `ipconfig`.
5. Does a firewall of another maker run on the student PC? Roomwright allows itself only in
   the firewall of Windows. It needs port 47800, for TCP and for UDP.
6. If the console can't reach the PCs at all, let them
   [call the console](start.md#add-the-pcs-to-your-room).

An administrator can also run `roomwright-student check` in the folder
`C:\Program Files\Roomwright`. It says what is missing.

## A desk has no picture

[Read a desk](see.md#read-a-desk) explains every state. If a desk says that it needs a
Roomwright update, the two versions are too different: install the newer version on both
PCs. Everything else goes on working while pictures are paused.

## The class is locked and the console is gone

You don't have to do anything. A lock, eyes up and a limit for the sound belong to the
connection. When the console closes, crashes or loses the network, they end by themselves
within ten seconds. Rules are different: they stay until somebody ends them.

## A student can't hear you

The bar at the top says whose sound is off. Turn it on with **PCs → Sound…**, and check
whether a limit is set. If nobody hears you, look in the sound settings of Windows which
microphone is used for calls, because Roomwright takes the same one.

## The pictures are slow

- Choose a longer time and a lighter quality in **Room → Settings…**.
- Look at a group instead of the whole school.
- Set a speed limit for files in **PCs → Files on their way…**.
- Student PCs with Wi-Fi share one access point. A cable for the console helps the most.

## Windows warns about the installer

It isn't signed yet, so Windows doesn't know who made it. Compare the checksum on the
[page with all releases](https://github.com/arunsanjeevms/Roomwright/releases) with the one
of your file. In PowerShell:

```text
Get-FileHash RoomwrightSetup.exe
```

## Something else

Tell us on the [page for problems](https://github.com/arunsanjeevms/Roomwright/issues).
Please don't write names of students or pictures of their screens there, because everybody
can read it.
