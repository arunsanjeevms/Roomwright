# Roomwright

**Run a computer lab from one screen.** Roomwright shows a teacher every student
PC in the room, laid out like the room itself, and lets them help, talk to the
class and get everyone's attention. It runs on your own network, without an
account or a cloud service, and it is free and open source.

> **Status: in development.** The core works and is tested, but there is no
> installer yet, and it hasn't been through a security review. Don't use it with a
> real class yet. [What works today](#what-works-today) says exactly where it is.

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
| Encrypted links, enrolment, finding PCs, reconnecting | Working, and tested with 30 student processes at once |
| Seating plan and grid with live pictures, groups, filters, names | Working |
| Close-up view, saving pictures, action log, settings | Working |
| Remote control, keyboard lock, eyes up, clipboard | Built on both sides. The console's buttons for them are next |
| Messages, questions, hand-up button | Built on the student side. The console's windows for them are next |
| Student service, tray icon, banner and panel | Built. Needs testing on a second PC |
| Rules engine for apps, websites, time limits and schedules | Logic done and tested. Not connected to Windows yet |
| Screen sharing, files, power, recording, reports, installer | Planned |

[FEATURE_PARITY.md](FEATURE_PARITY.md) lists every planned feature and its state.
[IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md) has the milestones and the reasons
behind the larger decisions.
