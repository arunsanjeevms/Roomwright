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
number_id!(
    /// Files that are sent, collected or looked for together. The console picks it
    /// at random, so it stays the same after a dropout.
    TransferId(u64)
);

number_id!(
    /// A command line that a console has open on a student PC.
    TerminalId(u32)
);

number_id!(
    /// A teacher's voice in the classroom, or a conversation with one student.
    CallId(u32)
);

number_id!(
    /// One time that a student is asked to switch their camera on, and what follows.
    CameraId(u32)
);

/// A device's long-term public key. This is its identity everywhere: names and
/// addresses can change or be copied, but the key cannot be faked.
///
/// It is 32 raw bytes on the network and hexadecimal text in settings files.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PublicKey(pub [u8; 32]);

impl PublicKey {
    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn from_hex(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.len() != 64 || !text.is_ascii() {
            return None;
        }
        let mut key = [0u8; 32];
        for (i, byte) in key.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
        }
        Some(Self(key))
    }
}

impl Serialize for PublicKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            serializer.serialize_str(&self.to_hex())
        } else {
            self.0.serialize(serializer)
        }
    }
}

impl<'de> Deserialize<'de> for PublicKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if deserializer.is_human_readable() {
            Self::from_hex(&String::deserialize(deserializer)?)
                .ok_or_else(|| de::Error::custom("this device key is damaged"))
        } else {
            <[u8; 32]>::deserialize(deserializer).map(Self)
        }
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({}…)", &self.to_hex()[..12])
    }
}

/// The number built into a network card. A sleeping PC still listens for it.
///
/// It is 6 raw bytes on the network and text such as `3C-52-82-0A-1B-FF` in
/// settings files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HardwareAddress(pub [u8; 6]);

impl HardwareAddress {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.trim().split(['-', ':']);
        let mut address = [0; 6];
        for byte in &mut address {
            let part = parts.next().filter(|part| part.len() == 2)?;
            *byte = u8::from_str_radix(part, 16).ok()?;
        }
        parts.next().is_none().then_some(Self(address))
    }
}

impl fmt::Display for HardwareAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d, e, g] = self.0;
        write!(f, "{a:02X}-{b:02X}-{c:02X}-{d:02X}-{e:02X}-{g:02X}")
    }
}

impl Serialize for HardwareAddress {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            serializer.collect_str(self)
        } else {
            self.0.serialize(serializer)
        }
    }
}

impl<'de> Deserialize<'de> for HardwareAddress {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if deserializer.is_human_readable() {
            Self::parse(&String::deserialize(deserializer)?)
                .ok_or_else(|| de::Error::custom("this hardware address is damaged"))
        } else {
            <[u8; 6]>::deserialize(deserializer).map(Self)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_addresses_are_read_as_windows_writes_them() {
        let address = HardwareAddress([0x3c, 0x52, 0x82, 0x0a, 0x1b, 0xff]);
        assert_eq!(address.to_string(), "3C-52-82-0A-1B-FF");
        assert_eq!(HardwareAddress::parse(" 3c:52:82:0a:1b:ff "), Some(address));
        for wrong in ["", "3C-52-82-0A-1B", "3C-52-82-0A-1B-FF-00", "3C-52-82-0A-1B-F", "é-é-é"]
        {
            assert_eq!(HardwareAddress::parse(wrong), None, "{wrong}");
        }
        assert_eq!(crate::encode(&address).unwrap(), address.0);
        assert_eq!(crate::decode::<HardwareAddress>(&address.0).unwrap(), address);
    }

    #[test]
    fn hex_round_trips_and_rejects_bad_text() {
        let key = PublicKey(std::array::from_fn(|i| i as u8 * 7));
        assert_eq!(PublicKey::from_hex(&key.to_hex()), Some(key));
        assert_eq!(PublicKey::from_hex(&format!("  {}\n", key.to_hex())), Some(key));
        assert_eq!(PublicKey::from_hex("abc"), None);
        assert_eq!(PublicKey::from_hex(&"zz".repeat(32)), None);
        // On the network it is exactly the 32 bytes, with nothing added.
        assert_eq!(crate::encode(&key).unwrap(), key.0);
        assert_eq!(crate::decode::<PublicKey>(&key.0).unwrap(), key);
        // Multi-byte text of the right length must not panic on slicing.
        assert_eq!(PublicKey::from_hex(&"é".repeat(32)), None);
    }
}
