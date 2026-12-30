# Connect other systems

Everything here is optional. Roomwright works without an account anywhere, and nothing
leaves your network unless you set it up.

## Send recordings to your own storage

<!-- CON-03 CON-04 CON-06 -->

Recordings can go to a storage of the school's own: Amazon S3 and compatible ones, Google
Cloud Storage, Azure Blob Storage, WebDAV such as Nextcloud, or a server with SFTP or
encrypted FTP. They go there directly, only over encrypted connections.

1. Choose **Class → Storage for recordings…**.
2. Choose where to, and fill in what your administrator gives you: an address, a name and
   a secret.
3. Choose **Every new recording**, or **Only what I choose** and send them by hand later.
4. **Try it** sends a small file there and takes it away again.
5. Choose **Save**.

Notes for whoever runs the storage:

- Azure needs the address of a container with a shared access signature, and Google needs
  HMAC keys.
- SFTP uses the OpenSSH that comes with Windows. The first time, compare the server's key
  and choose **This is the right server**. Sign in with a password or a key file.
- FTP only works with encryption, and with a certificate that this PC trusts.
- An account that can only add files is enough. Then **Try it** leaves its small file
  there.

In **Class → Recordings…** a cloud shows what has arrived. If something fails, the list says
why, and the console tries again by itself or when you choose **Try again now**. Nothing is
deleted here because of its age before it has arrived there. Deleting a recording here
leaves the copy in the storage.

![The dialog for the storage: Amazon S3 and compatible ones, Google, Azure, WebDAV, SFTP or FTP with encryption. New recordings go there by themselves, or only those that the teacher chooses.](../site/src/shots/storage.webp)
![The first time, an SFTP server shows its key as a row of letters. Somebody compares them and confirms the server. After that, no other one can take its place.](../site/src/shots/storage-sftp.webp)
![Four recordings. Three of them are also in the storage, which a green cloud shows. Of the fourth, 26% has been sent.](../site/src/shots/recordings-storage.webp)
![The server doesn’t accept the key. The list says why, which recordings are waiting and when it tries again. They stay on the PC until they have arrived.](../site/src/shots/recordings-storage-problem.webp)

## Tell other systems what happens

<!-- CON-05 -->

Roomwright can send events to a web address: a PC that has connected, a missing part, a
raised hand. A school can use that for a dashboard, a ticket system or its own statistics.

1. Choose **Room → Events for other systems…**.
2. Type the web address, and choose **Make one up** for a secret. The other system uses it
   to check that events really come from here.
3. Tick what is told. At first it is nothing.
4. Choose **Send a test event**, and then **Save**.

Events wait on this PC until the other side has taken them. What was written in messages
and answers is never sent. [EVENTS.md](../EVENTS.md) describes the format for whoever
builds the other side.

![The dialog for events: a web address, a secret for the signature, and what is told. PCs, missing equipment and what teachers do are chosen. Raised hands, rules and recordings aren’t.](../site/src/shots/events.webp)

## Share one history between consoles

<!-- CON-01 -->

Several consoles can put their notes and their action logs into one PostgreSQL database
that the school runs. Then a report can be about all rooms, and it doesn't matter in which
room a student was.

1. Ask whoever runs the database for an address, a database and an account.
   [DATABASE.md](../DATABASE.md) tells them what to prepare.
2. Choose **Room → Shared history…** on each console, tick **Share the history with other
   consoles** and fill it in.
3. If the console doesn't know the server's certificate, compare the fingerprint and
   choose **This is the right server**.
4. **Try it**, and then **Save**. What is here already goes there as well.

Reports and the action log then have a choice between **This console** and **All
consoles**. Everything waits on this PC until it has arrived. The texts of messages stay
out of it.

![The dialog for the shared history: which PostgreSQL database, which account, and for how long entries stay there. A line says that everything has arrived.](../site/src/shots/history.webp)
![The console shows the fingerprint of a server that this PC doesn’t know, and asks whether it is the right one.](../site/src/shots/history-certificate.webp)
![A report about the PCs of a colleague’s console, with the room behind each name. A switch leads back to this console’s own PCs.](../site/src/shots/reports-everyone.webp)
![The action log of every console that shares its history, with the teacher, the PC and what was done.](../site/src/shots/action-log-everyone.webp)
