use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

macro_rules! number_id {
    ($(#[$doc:meta])* $name:ident($inner:ty)) => {
        $(#[$doc])*
        #[derive(
            Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
        )]
        pub struct $name(pub $inner);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

number_id!(
    /// Matches a reply to the request that caused it.
    RequestId(u32)
);
number_id!(
    /// One picture stream: the wall, a full view, or a shared screen.
    StreamId(u32)
);
number_id!(
    /// A message or question shown to students.
    MessageId(u64)
);

/// A device's long-term public key. This is its identity everywhere: names and
/// addresses can change or be copied, but the key cannot be faked.
///
/// It is 32 raw bytes on the network and hexadecimal text in settings files.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PublicKey(pub [u8; 32]);
