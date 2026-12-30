//! Recordings as files: MP4, MKV, WAV and folders of pictures, open or encrypted.
//!
//! The pictures arrive as H.264 from the student PCs and go into the files as they are,
//! which costs next to nothing. A file that nobody got to finish, because the PC was
//! switched off, still holds everything up to the last picture. [`Film::finish`] then
//! puts it in order.
//!
//! Nothing here knows about Windows or the network.

mod avc;
mod bytes;
mod film;
mod lock;
mod mkv;
mod mp4;
mod pictures;
mod sound;
mod vault;

pub use avc::Parameters;
pub use film::{Film, FilmFile, FilmWriter, Kind};
pub use lock::{KeyError, LockedKey, SHORTEST_PASSWORD};
pub use pictures::{PictureFolder, is_picture_name, picture_name};
pub use sound::{Pair, Sound, SoundWriter};
pub use vault::{PasswordLock, RecordingKey, Vault};

use std::{
    fs::File,
    io::{self, Read, Seek, Write},
};

#[derive(Debug, thiserror::Error)]
pub enum FilmError {
    #[error("this isn't a recording, or it is damaged")]
    Damaged,
    #[error("this recording is encrypted with another password")]
    Locked(PasswordLock),
    #[error(transparent)]
    File(#[from] io::Error),
}

/// Where a film is kept: a file, or a vault in one.
pub trait Store: Read + Write + Seek {
    /// Takes away everything from this place on.
    fn cut(&mut self, length: u64) -> io::Result<()>;
}

impl Store for File {
    fn cut(&mut self, length: u64) -> io::Result<()> {
        self.set_len(length)
    }
}

impl Store for io::Cursor<Vec<u8>> {
    fn cut(&mut self, length: u64) -> io::Result<()> {
        self.get_mut().truncate(usize::try_from(length).unwrap_or(usize::MAX));
        Ok(())
    }
}

/// What all pictures of a film have in common.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    /// Both are even, because H.264 stores colours for two by two pixels.
    pub width: u32,
    pub height: u32,
    pub parameters: Parameters,
    /// When the film began, in milliseconds since 1970. MP4 keeps only whole seconds.
    pub began: i64,
    pub title: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picture {
    /// Milliseconds since the film began.
    pub time: u64,
    /// It can be shown without any other.
    pub is_key: bool,
    /// Where it is in the file.
    at: u64,
    size: u32,
}

/// Everything a file tells about its film.
#[derive(Debug)]
struct Contents {
    header: Header,
    pictures: Vec<Picture>,
    /// When the last picture was over.
    end: u64,
    is_finished: bool,
    /// Up to here the file is complete.
    used: u64,
    /// MP4 only: the box that will take in the pictures.
    room: u64,
}
