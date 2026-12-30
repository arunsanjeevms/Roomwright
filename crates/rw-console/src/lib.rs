//! The teacher side of Roomwright, without its windows.
//!
//! [`Console`] keeps every known PC connected and reports what happens as
//! [`ConsoleEvent`]s. [`ConsoleHandle`] is what the interface uses to act.
//! Nothing here depends on the interface, so tests drive exactly the code the
//! teacher uses.

mod camera;
mod console;
mod equipment;
mod feed;
mod files;
mod history;
mod recorder;
mod recording;
mod recording_copy;
mod rules;
mod sending;
mod session;
mod settings;
mod share;
mod usage;
mod voice;
mod voice_tape;
mod wake;
mod workplaces;

pub use camera::{CAMERA, CameraEnd, CameraStage, CameraState};
pub use console::{
    AddError, Console, ConsoleConfig, ConsoleError, ConsoleEvent, ConsoleHandle, LinkState,
    MediaHandler, RequestError,
};
pub use feed::{EventGroup, FeedSettings, FeedState};
pub use files::{
    Collection, Direction, HandOut, Pickup, Progress, SearchEnd, Sorting, Transfer, TransferState,
    measure,
};
pub use history::{HistorySettings, HistoryState};
pub use recording::{
    RecordWhen, RecordWhom, Recorded, RecordingFormat, RecordingNow, RecordingSettings,
    RecordingSize, Room,
};
pub use recording_copy::{save_as_mp4, save_as_wav};
pub use rules::{Delivery, RulesOrder, RulesSettings, WaitingOrder};
pub use rw_cloud::{
    DatabaseError, DatabaseSettings, KeptSecret, Rights, Secret, SharedPc, StorageKind,
    StorageSettings,
};
pub use rw_store::{
    ActionRecord, CollectedNote, KnownEquipment, LoggedAction, Outcome, RecordedAs, RecordingEntry,
};
pub use sending::{SendState, Sending, SendingSettings};
pub use settings::{
    Colours, ConsoleSettings, Enrolment, FileSettings, KeySequence, KnownPc, LessonSettings,
    OpenedThing, Place, RunSettings, SavedQuestion, ViewSettings, WindowPlace,
};
pub use share::{OpenScreen, Seat, ShareLook, ShareSource, Sharing};
pub use usage::ReportSettings;
pub use voice::{Call, CallEnd, CallRecording, CallStage, Hears, Sound, Voice};
