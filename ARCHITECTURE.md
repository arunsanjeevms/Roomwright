# Architecture

How Roomwright is put together, and why. It is written for people who want to change it
or check how safe it is. [README.md](README.md) says how to build it, and
[IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md) what is planned.

## The programs

```mermaid
flowchart LR
  subgraph teacher["Teacher's PC"]
    console["roomwright-console.exe<br>windows and console core"]
  end
  subgraph student["Student's PC"]
    service["roomwright-student.exe<br>Windows service: network, keys, rules"]
    agent["roomwright-agent.exe<br>in the student's session: screen, input, windows"]
    service -- "two inherited pipes" --- agent
  end
  console -- "one encrypted TCP connection" --- service
```

| Program | Runs as | What it does |
|---|---|---|
| `roomwright-console.exe` | The teacher | Shows the room, keeps the settings, and talks to every student PC |
| `roomwright-student.exe` | A Windows service (LocalSystem) | Owns the network and the keys, keeps the rules, notes and logs, switches the PC off, and starts the agent |
| `roomwright-agent.exe` | The student who is signed in | Captures the screen, moves the mouse, shows the sign, the banner and all windows for the student |
| `RoomwrightSetup.exe` | The teacher, or an administrator for student PCs | Has all of the others in it, and installs one half |

The service and the agent are two programs because Windows keeps services away from the
screen, and because the agent should have no more rights than the student. The agent
inherits two pipes from the service, so there is no named pipe or port that another
program could open. If the agent ends, the service starts it again.

## The crates

Each layer only knows those above it in this list. Everything up to `rw-terminal` works
without Windows' screen, network or registry, so it is tested by itself.

| Crate | What it is responsible for |
|---|---|
| `rw-proto` | The messages both sides understand, the role that each one needs, and how messages are cut into chunks. No input or output |
| `rw-policy` | Whether a program or a website is allowed, when a schedule applies, and when somebody's time is up. Callers pass in the time and the facts |
| `rw-record` | Recordings as files: MP4, MKV, WAV and folders of pictures, open or encrypted |
| `rw-report` | Adds notes up to a report, and writes it as CSV or as an Excel workbook |
| `rw-terminal` | What a command line shows, from the characters that come out of it |
| `rw-store` | Settings as TOML files. The action log and the notes as small transactional databases (`redb`) |
| `rw-link` | Keys, enrolment files, the encrypted connection, reconnecting and finding PCs |
| `rw-media` | Screen capture, JPEG tiles, H.264, cameras and voices |
| `rw-cloud` | Storage providers, SFTP and FTPS, web hooks, and the PostgreSQL client for a shared history |
| `rw-win` | Everything else that is asked of Windows, behind safe functions |
| `rw-student`, `rw-console` | What each side does, without any windows. Tests connect the two of them |
| `rw-ui`, `rw-student-ui`, `rw-console-ui` | The look, the icons and the windows, written in Slint |
| `apps/*` | The programs: they connect the windows with the cores |

`unsafe` code is only in `rw-win`, and in the parts of `rw-media` that talk to Direct3D
and Media Foundation. Every block says why it is sound, and clippy refuses one that
doesn't.

There is no C code and no C compiler involved. What Windows brings along is used where
that saves a dependency: TLS, HTTPS, H.264, compression, `sftp.exe` and `curl.exe`.

## The connection

**Trust.** Every console and every student PC has an X25519 key pair of its own. Private
keys are sealed by Windows (DPAPI). An enrolment file has the console's public key, its
role, and a random token. An administrator installs it on the student PC. When the PC
meets the console for the first time, it proves with an HMAC that it holds the token, and
the console then remembers the PC's key. From then on, each side accepts only that key.
The token expires, enrolled PCs don't.

**Encryption.** The handshake is `Noise_XX_25519_ChaChaPoly_SHA256`, from the `snow`
crate. Nothing about either device is sent before it is complete. Either side may open
the TCP connection, on port 47800 of the student PC or on port 47801 of the console, and
the handshake is the same.

**Channels.** One connection carries four channels: control, voice, media and bulk.
Messages are cut into chunks of 16 KB, and after every chunk the most urgent channel goes
first. That is why a lock arrives within milliseconds while a film is being copied.

**Going quiet.** Both sides say something at least every 2 seconds. After 8 quiet seconds
the connection counts as dead. Whatever belongs to a connection ends with it: locks, eyes
up, control, shared screens, calls, cameras, and limits for the sound. The console tries
again after 1 second at first, and later every 30.

**Finding PCs.** The console asks over UDP who is enrolled with its public key, and only
those PCs answer, with their name and port. Somebody who scans the network learns nothing.
Somebody who overhears the question could repeat it and learn which PCs answer, but still
couldn't connect to them.

**Strangers.** A PC that is asked by a console it doesn't know says just that, once the
handshake is complete. Without this message the console couldn't tell a PC that needs its
enrolment file from one that is only slow.

**Roles.** Viewer, Teacher and Admin. `Command::required_role` in `rw-proto` is the one
place that says which role a command needs, and the student PC checks it. A changed
console gains nothing.

## Pictures

1. The agent captures the screen with Windows' desktop duplication, once for everybody
   who looks. The secure desktop, where Windows asks for passwords, can't be captured,
   and the desk says so.
2. The picture is made as small as the viewer needs.
3. For the wall, only the tiles that changed are sent, as JPEG. In a close-up, for a
   shared screen and for recordings, `adaptive` switches to H.264 while a lot moves, and
   back to sharp tiles when the screen comes to rest.
4. The console decodes on threads of its own. A slow window never slows the network, and
   old pictures are dropped rather than queued.

A shared screen is encoded once and sent to everyone. Recordings take the packets of the
connection as they are, so recording a class costs hardly more than looking at it.

## Rules

Rules belong to the PC and not to a connection. The *warden* in the service keeps them on
the disk and works out what applies now. The *guard* in the agent looks at programs and
browser windows and closes what isn't allowed. Policies in the registry go through a
journal: it is written before anything is changed, and has what was there before. So
everything can be taken back exactly, also after a power cut, and nothing that the school
has set itself is lost.

The guard runs with the student's rights. Somebody who knows Windows well can end it for
the moment until the service starts it again. The policies and the internet filter
don't have that gap.

## Servers with many people

On a server for Remote Desktop, everybody has a session of their own. The service opens a
*workplace* for each: a node like that of a PC, with its own key, port, rules, notes and
agent. It closes when the person signs out, and its folder waits for the next time.

Nobody enrols these workplaces. The server tells its consoles their keys, names and ports
over the connection it already has with them, and a console believes it because it knows
the server. A server can only speak for places nobody else has claimed: a key that belongs
to another PC is ignored, and there can't be more than 250. The consoles that may see the
server, with the same roles, may see whoever works on it.

Rules for one person go into the part of the registry that belongs to their account, where
Windows and browsers look as well and where only administrators can write. Printing and
the internet filter exist only once for a server, so a workplace refuses them, as it does
with shutting down.

`Kind` in `rw-student` tells the three kinds of nodes apart, and
`apps/student/src/workplaces.rs` opens and closes them.

## What is kept where

| Where | What | Protection |
|---|---|---|
| Teacher's `%LOCALAPPDATA%\Roomwright\Console` | Settings, seating plan, log, reports, one folder for each further teacher | The Windows account. The key and all passwords for servers are sealed with DPAPI |
| Teacher's `Videos\Roomwright`, or a folder of your choice | Recordings | Optional: ChaCha20-Poly1305 in chunks, with a key that a password opens |
| Student PC, `%ProgramData%\Roomwright` | Key, enrolled consoles, rules, notes, log. On a server also a folder for each account | Only administrators and the system can open it |
| Student PC, `%ProgramFiles%\Roomwright` | The programs | Only administrators can change them, and the service refuses to run from anywhere else |

Passwords that a PC has to check, such as the one for more time, are kept as
PBKDF2-SHA-256 with a salt.

Nothing is sent to the makers of Roomwright: there is no telemetry, no update check and
no account. Storage, events and the shared history are off until somebody sets them up,
and they go directly to the school's own servers.

## What Roomwright defends against

| Somebody who… | …can't, because |
|---|---|
| Listens on the network | Everything is encrypted, with new keys for every connection |
| Pretends to be a console | A PC only knows the keys from enrolment files that an administrator installed |
| Pretends to be a student PC | The console knows the key of every PC it has met |
| Has an enrolment file | They can add a PC of their own to the room until the file expires, but they don't get into any other PC |
| Changes the console program | The student PC checks the role of every command itself |
| Wants to look in secret | The sign and the banner are drawn by the student's side, and there is no message that hides them |

What it doesn't defend against: an administrator of the student PC, who can do anything
there anyway, and whoever can use the teacher's own Windows account. That is what the
password for a teacher is for. **No independent review has been done yet.**

## Tests

- **Logic** is tested in the crate where it is, many times with made-up input
  (`proptest`): rules, times, the protocol, files, the command line.
- **Both cores together:** `crates/rw-console/tests` connects a console with students over
  real encrypted connections on this PC.
- **Windows:** the interface tests draw the real windows into memory, click on them by
  their accessible names, and have real students behind them. Whatever a test can click,
  a screen reader can find.
- **Made-up outsiders:** a storage server, an SFTP and an FTPS server, a web hook and a
  PostgreSQL server that speak the real protocols.
- **Thirty students:** `cargo xtask e2e` starts 30 student programs and measures.
- **Real student PCs:** `cargo xtask real` installs the finished program on a PC that is
  there for tests, holds a lesson with it, and checks that Windows is as before once it is
  removed. GitHub Actions does that on three kinds of Windows. On a server a second person
  signs in over Remote Desktop.
- **The practice class** is the same code as a real class, with a made-up PC behind each
  student. Everything that would change a PC goes through the traits `Platform`, `Machine`
  and `Disk`, which have a real and a made-up version.

[TEST_REPORT.md](TEST_REPORT.md) has the results.

## Decisions worth knowing

| Decision | Reason |
|---|---|
| Slint for the windows | It draws by itself, scales, has accessibility, and can draw into memory for tests |
| Generated windows in crates of their own | They compile slowly, and rarely change together with the logic |
| Keys for each device instead of a class password | A password leaks once and then opens every PC |
| A question over UDP instead of mDNS | PCs stay invisible for everybody they don't know |
| Noise instead of TLS between the PCs | Both sides have keys, but there is nobody who would sign certificates for them |
| Our own PostgreSQL client | It needs a few dozen kinds of messages. The usual crates bring a TLS library that needs a C compiler |
| Closing a program politely first | Students can save. Only a teacher's second click ends it at once |
