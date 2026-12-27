use bytes::Bytes;
use rw_proto::{MediaPayload, Patch};

use super::regions::changed_areas;
use crate::{Frame, MediaError, frame::Area, jpeg};

/// Turns frames into payloads that carry only what changed since the last one.
///
/// Each stream needs its own encoder. Its payloads must all be sent, in order:
/// after dropping one, pass `force_full` with the next frame.
#[derive(Default)]
pub struct DeltaEncoder {
    previous: Option<Frame>,
    /// Bytes in the last complete picture, to judge when patches stop paying off.
    full_size: usize,
    part: Vec<u8>,
}
