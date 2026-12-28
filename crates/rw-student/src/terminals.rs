//! Command lines that a teacher has open here, from afar.
//!
//! Each has three threads: one passes on what the teacher types, one what the
//! programs write, and one waits until nobody wants it any more. The first two may be
//! stuck until a program does its part, so neither can be the one that ends it.

use std::{
    io,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc},
    thread,
};

use rw_proto::{
    PIECE_SIZE, PIECES_AHEAD, Refusal, Reply, Shell, StudentEvent, TerminalEvent, TerminalId,
    TerminalSize,
};

use crate::{ConsolePort, News, Platform, desk::Answering};

/// Letters often come one by one, so what has gathered in the meantime goes along.
type Keys = String;

/// A program that reads commands, and everything started in it.
pub trait CommandLine: Send + Sync {
    /// Waits for something that programs write. 0 means that all of them have ended.
    fn read(&self, into: &mut [u8]) -> io::Result<usize>;
    fn type_in(&self, keys: &str) -> io::Result<()>;
    fn resize(&self, size: TerminalSize);
    /// Ends all of it. Reading comes to its end then, too.
    fn end(&self);
}

enum Wish {
    Type(Keys),
    Resize(TerminalSize),
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How many more pieces of output may be sent. `None` once nobody wants them.
struct Room {
    pieces: Mutex<Option<u32>>,
    changed: Condvar,
}

impl Room {
    /// Waits until there is room, and takes it. Returns whether output is wanted.
    fn take(&self) -> bool {
        let pieces = lock(&self.pieces);
        let is_full = |pieces: &mut Option<u32>| *pieces == Some(0);
        let mut pieces =
            self.changed.wait_while(pieces, is_full).unwrap_or_else(PoisonError::into_inner);
        if let Some(pieces) = &mut *pieces {
            *pieces -= 1;
        }
        pieces.is_some()
    }

    fn add(&self, more: u32) {
        if let Some(pieces) = &mut *lock(&self.pieces) {
            *pieces = pieces.saturating_add(more).min(PIECES_AHEAD);
        }
        self.changed.notify_all();
    }

    fn close(&self) {
        *lock(&self.pieces) = None;
        self.changed.notify_all();
    }

    fn wait_until_closed(&self) {
        let is_open = |pieces: &mut Option<u32>| pieces.is_some();
        drop(self.changed.wait_while(lock(&self.pieces), is_open));
    }
}

/// An open command line. It ends when this is dropped.
pub(crate) struct Terminal {
    wishes: mpsc::Sender<Wish>,
    room: Arc<Room>,
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.room.close();
    }
}

impl Terminal {
    /// Opens one, which may take a moment, and tells the student about it. `ended` is
    /// called when it's gone for any other reason than being dropped.
    pub(crate) fn open(
        platform: Arc<dyn Platform>,
        port: Arc<dyn ConsolePort>,
        (id, shell, size): (TerminalId, Shell, TerminalSize),
        news: News,
        reply: Answering,
        ended: impl FnOnce() + Send + 'static,
    ) -> Self {
        let (wishes, coming) = mpsc::channel();
        let room =
            Arc::new(Room { pieces: Mutex::new(Some(PIECES_AHEAD)), changed: Condvar::new() });
        let open = Arc::clone(&room);
        thread::spawn(move || {
            let shell = match platform.open_shell(shell, size) {
                Ok(shell) => shell,
                Err(problem) => {
                    let _ = reply.send(Err(Refusal::Failed(problem)));
                    return ended();
                }
            };
            platform.tell(&news);
            let _ = reply.send(Ok(Reply::Done));
            let (reader, writer) = (Arc::clone(&shell), Arc::clone(&shell));
            let output_room = Arc::clone(&open);
            thread::spawn(move || {
                pass_on_output(&*reader, &*port, id, &output_room);
                ended();
            });
            thread::spawn(move || obey(&*writer, &coming));
            open.wait_until_closed();
            shell.end();
        });
        Self { wishes, room }
    }

    pub(crate) fn type_in(&self, keys: String) {
        let _ = self.wishes.send(Wish::Type(keys));
    }

    pub(crate) fn resize(&self, size: TerminalSize) {
        let _ = self.wishes.send(Wish::Resize(size));
    }

    /// So many pieces have arrived.
    pub(crate) fn seen(&self, pieces: u32) {
        self.room.add(pieces);
    }
}

/// Until the terminal is dropped.
fn obey(shell: &dyn CommandLine, coming: &mpsc::Receiver<Wish>) {
    while let Ok(wish) = coming.recv() {
        match wish {
            Wish::Type(keys) => {
                if let Err(error) = shell.type_in(&keys) {
                    tracing::debug!(%error, "nobody reads what was typed");
                }
            }
            Wish::Resize(size) => shell.resize(size),
        }
    }
}

fn pass_on_output(shell: &dyn CommandLine, port: &dyn ConsolePort, id: TerminalId, room: &Room) {
    let mut buffer = vec![0; PIECE_SIZE];
    loop {
        match shell.read(&mut buffer) {
            Ok(0) => break,
            Ok(length) => {
                // Reading has to go on in any case, or it could never end.
                if room.take() {
                    let piece = buffer[..length].to_vec().into();
                    let output = TerminalEvent::Output { id, piece };
                    port.send_event(StudentEvent::Terminal(output));
                }
            }
            Err(error) => {
                tracing::warn!(%error, "a command line can't be read any more");
                break;
            }
        }
    }
    if lock(&room.pieces).is_some() {
        port.send_event(StudentEvent::Terminal(TerminalEvent::Ended(id)));
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn output_waits_until_it_is_wanted() {
        let room =
            Arc::new(Room { pieces: Mutex::new(Some(PIECES_AHEAD)), changed: Condvar::new() });
        for _ in 0..PIECES_AHEAD {
            assert!(room.take());
        }
        let (sent, taken) = mpsc::channel();
        thread::spawn({
            let room = Arc::clone(&room);
            move || while sent.send(room.take()).is_ok_and(|()| lock(&room.pieces).is_some()) {}
        });
        assert!(taken.recv_timeout(Duration::from_millis(50)).is_err());
        room.add(1);
        assert_eq!(taken.recv_timeout(Duration::from_secs(5)), Ok(true));
        assert!(taken.recv_timeout(Duration::from_millis(50)).is_err());
        room.close();
        assert_eq!(taken.recv_timeout(Duration::from_secs(5)), Ok(false));
        // Whatever a console claims, it doesn't get more than that.
        let room = Room { pieces: Mutex::new(Some(0)), changed: Condvar::new() };
        room.add(u32::MAX);
        assert_eq!(*lock(&room.pieces), Some(PIECES_AHEAD));
    }
}
