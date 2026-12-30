# A shared history for several consoles

Every console keeps what its PCs noted and what its teacher did by itself, on its own PC.
A school with several rooms may want one report about all of them. For that, the consoles
can write into one PostgreSQL database that the school runs. This page is for whoever
looks after that database.

Nothing in the classroom depends on it. If the database is switched off for a week, the
consoles go on as usual, and everything arrives later.

## Set it up

You need PostgreSQL 10 or newer. Version 18 is the one it was tried with.

Make an account and a database that belongs to it:

```sql
SET password_encryption = 'scram-sha-256';
CREATE ROLE roomwright LOGIN PASSWORD 'a long password that nobody guesses';
CREATE DATABASE roomwright OWNER roomwright;
```

The first line matters up to version 13, which keeps passwords in an older way unless it's
told otherwise. Consoles don't accept that way. An account from before needs a new password
after that line.

The account should be the owner, because since PostgreSQL 15 others can't make tables there.
The first console that connects makes the three tables that it needs.

Let the consoles in, in `pg_hba.conf`. This is for PCs whose addresses begin with 10:

```
hostssl  roomwright  all  10.0.0.0/8  scram-sha-256
```

Consoles only accept encrypted connections with TLS 1.2 or 1.3 (`ssl = on`), and only send
the password in the safe way that is called `scram-sha-256`. If a server asks for the
password in another way, the console says so and doesn't send it.

Then open **Room → Shared history…** in every console, type the server, the database and
the account, and press **Try it**.

### The server's certificate

If the PCs trust the certificate, nothing else has to be done. If you made it yourself,
the console shows its fingerprint and asks whether this is the right server. Tell the
teachers beforehand what it is:

```
openssl x509 -in server.crt -noout -fingerprint -sha256
```

A console that has confirmed a certificate refuses any other one. When you change it, every
console asks again.

## Accounts that may do less

With the account from above, a teacher sees the notes about every PC in the school. Often
that is more than they should see. A console also works with an account that can only add
something. Its reports are then about its own PCs, and only you see everything.

Connect one console with the owner's account first, so that the tables are there. Then:

```sql
CREATE ROLE rooms LOGIN PASSWORD 'another long password';
GRANT INSERT ON roomwright_usage, roomwright_actions TO rooms;
GRANT SELECT, INSERT, UPDATE ON roomwright_pcs TO rooms;
```

| So that a console can | the account needs |
|---|---|
| add what is new | the two lines above |
| make reports and show the action log of every console | `SELECT` on all three tables |
| delete old entries, and notes that a teacher deletes | `SELECT` and `DELETE` on `roomwright_usage` and `roomwright_actions` |

If the consoles can't delete, do it yourself from time to time:

```sql
DELETE FROM roomwright_usage WHERE began < now() - interval '1 year';
DELETE FROM roomwright_actions WHERE happened < now() - interval '1 year';
```

## What is in it

**`roomwright_pcs`** has one row for each PC.

| Column | What it is |
|---|---|
| `pc` | The key of the PC, which never changes. The other tables use it, too |
| `name` | What Windows calls it |
| `desk` | What its desk says, often the name of a student |
| `room` | The group that it is in, such as `Year 8 / Set 2` |
| `updated` | When a console last said so |

**`roomwright_usage`** has what the PCs noted. A PC writes a few rows every five minutes
while somebody uses it, and only what an administrator chose for the reports.

| Column | What it is |
|---|---|
| `pc`, `began`, `number` | Which PC, from when, and its own number for the note |
| `ended` | Until when |
| `account` | Who was signed in |
| `kind` | `pc` (somebody was signed in), `program` (it was in front), `website` or `process` (it ran) |
| `name`, `file` | The program and its file, or the name of the website |
| `address`, `title` | The page, only if every page is noted |
| `arrived` | For `pc`: whether they had just signed in |
| `front_ms`, `active_ms` | For how long it was in front, and for how long of that somebody used the mouse or the keyboard |
| `started`, `processor_ms`, `memory` | For `process`: how often it started, how long it kept the processor busy, and how many bytes it needed at most |

**`roomwright_actions`** has what teachers did, as in the action log.

| Column | What it is |
|---|---|
| `console`, `happened`, `number` | The key of the console, when, and a number that tells apart what happened at the same moment |
| `teacher`, `target` | Who did it, and to which PC |
| `action`, `detail` | What it was, such as `help.lock`, and what belongs to it |
| `refused` | Why it wasn't done. Empty if it was |

What teachers and students write to each other is never in it. The log only says that there
was a message, a question or an answer.

If two consoles look after the same PC, its notes are still there only once.

A row in `roomwright_usage` takes about 340 bytes, with its indexes. If 30 PCs are used for
five hours a day and each writes five rows every five minutes, that is about 3 MB a day.
Noting everything that runs takes many times as much.

## Ask it yourself

Any program that can read PostgreSQL can make its own reports. An account for that needs
nothing but `SELECT`:

```sql
CREATE ROLE reader LOGIN PASSWORD 'a third long password';
GRANT SELECT ON roomwright_pcs, roomwright_usage, roomwright_actions TO reader;
```

Which programs were in front for longest in the last 30 days, room by room:

```sql
SELECT p.room, u.name AS program, round(sum(u.front_ms) / 3600000.0, 1) AS hours
FROM roomwright_usage AS u
JOIN roomwright_pcs AS p USING (pc)
WHERE u.kind = 'program' AND u.began >= now() - interval '30 days'
GROUP BY p.room, u.name
ORDER BY hours DESC
LIMIT 20;
```

What teachers did yesterday:

```sql
SELECT happened, teacher, target, action, detail, refused
FROM roomwright_actions
WHERE happened >= current_date - 1 AND happened < current_date
ORDER BY happened;
```

## Before you use it

The tables say which student used which program and website, and when. Find out what your
school's rules say about that, tell the students, and keep it only as long as you need it.

If somebody asks you to delete what is known about them, this takes it out of the
database:

```sql
DELETE FROM roomwright_usage WHERE account = 'hugo.silva';
```

The consoles and the PCs keep their own copies for a while: a console for 90 days and a
PC for 30, unless an administrator has chosen something else under **Reports… → What the
PCs note…**. They don't send again what has already arrived.
