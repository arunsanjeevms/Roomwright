//! Proves to a server that this side knows a password, without telling it (RFC 7677).
//!
//! The server proves the same in return, so nobody can only pretend to be it.

use data_encoding::BASE64;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::Secret;

type Key = Zeroizing<[u8; 32]>;

/// Asking for more rounds than this only wastes time. PostgreSQL asks for 4,096.
const MOST_ROUNDS: u32 = 2_000_000;
/// No channel is bound: the server's certificate has already told who it is.
const NO_CHANNEL: &str = "n,,";

fn mac(key: &[u8], parts: &[&[u8]]) -> Key {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("keys may have any length");
    for part in parts {
        mac.update(part);
    }
    Zeroizing::new(mac.finalize().into_bytes().into())
}

/// Makes guessing slow: PBKDF2 for one block.
fn stretch(password: &[u8], salt: &[u8], rounds: u32) -> Key {
    let mut last = mac(password, &[salt, &1_u32.to_be_bytes()]);
    let mut sum = last.clone();
    let start = Hmac::<Sha256>::new_from_slice(password).expect("keys may have any length");
    for _ in 1..rounds {
        let mut mac = start.clone();
        mac.update(&*last);
        *last = mac.finalize().into_bytes().into();
        for (sum, last) in sum.iter_mut().zip(last.iter()) {
            *sum ^= last;
        }
    }
    sum
}

/// What this side has said, while it waits for the server's answer.
pub(crate) struct Scram {
    password: Zeroizing<String>,
    nonce: String,
    first: String,
}

/// What the server still has to prove.
pub(crate) struct Expected {
    key: Key,
    said: String,
}

impl Scram {
    pub(crate) const NAME: &str = "SCRAM-SHA-256";

    pub(crate) fn new(password: &Secret) -> Result<Self, getrandom::Error> {
        let mut random = [0; 18];
        getrandom::fill(&mut random)?;
        // The server already knows the name from the greeting, and looks only at that.
        Ok(Self::with("", password, &BASE64.encode(&random)))
    }

    fn with(user: &str, password: &Secret, nonce: &str) -> Self {
        // The same letters can be written in different ways. This picks one, as the server
        // does. It takes a password as it is if that's impossible, and so does this.
        let password = stringprep::saslprep(password.text())
            .map_or_else(|_| password.text().to_owned(), Into::into);
        Self {
            password: Zeroizing::new(password),
            nonce: nonce.to_owned(),
            first: format!("n={user},r={nonce}"),
        }
    }

    pub(crate) fn first(&self) -> String {
        format!("{NO_CHANNEL}{}", self.first)
    }

    /// Answers the server's question. `None` if it isn't one.
    pub(crate) fn answer(self, question: &str) -> Option<(String, Expected)> {
        let mut parts = question.split(',');
        let mut part = |name: &str| parts.next()?.strip_prefix(name);
        let nonce = part("r=")?;
        let salt = BASE64.decode(part("s=")?.as_bytes()).ok()?;
        let rounds: u32 = part("i=")?.parse().ok()?;
        // Otherwise it would be an answer to somebody else.
        let is_ours = nonce.len() > self.nonce.len() && nonce.starts_with(&self.nonce);
        if !is_ours || salt.is_empty() || !(1..=MOST_ROUNDS).contains(&rounds) {
            return None;
        }
        let salted = stretch(self.password.as_bytes(), &salt, rounds);
        let ours = mac(&*salted, &[b"Client Key"]);
        let theirs = mac(&*salted, &[b"Server Key"]);
        let last = format!("c={},r={nonce}", BASE64.encode(NO_CHANNEL.as_bytes()));
        let said = format!("{},{question},{last}", self.first);
        let signature = mac(&Sha256::digest(ours.as_slice()), &[said.as_bytes()]);
        let proof: Vec<u8> = ours.iter().zip(signature.iter()).map(|(a, b)| a ^ b).collect();
        Some((format!("{last},p={}", BASE64.encode(&proof)), Expected { key: theirs, said }))
    }
}

impl Expected {
    /// Whether the server knows the password as well.
    pub(crate) fn is_proven(&self, last: &str) -> bool {
        let proof = last.split(',').next().and_then(|part| part.strip_prefix("v="));
        let Some(Ok(proof)) = proof.map(|proof| BASE64.decode(proof.as_bytes())) else {
            return false;
        };
        let mut mac = Hmac::<Sha256>::new_from_slice(&*self.key).expect("keys may have any length");
        mac.update(self.said.as_bytes());
        mac.verify_slice(&proof).is_ok()
    }
}

/// The side of the server, for the made-up one.
pub(crate) struct Judge {
    question: String,
    first: String,
    password: Secret,
}

impl Judge {
    const SALT: &[u8] = b"made-up salt 123";
    const ROUNDS: u32 = 4096;

    /// `None` if the greeting isn't one.
    pub(crate) fn new(greeting: &str, password: &Secret) -> Option<Self> {
        let first = greeting.strip_prefix(NO_CHANNEL)?;
        let nonce = first.split_once(",r=")?.1;
        let salt = BASE64.encode(Self::SALT);
        let question = format!("r={nonce}made-up,s={salt},i={}", Self::ROUNDS);
        Some(Self { question, first: first.to_owned(), password: password.clone() })
    }

    pub(crate) fn question(&self) -> &str {
        &self.question
    }

    /// The server's own proof, if this is the right password.
    pub(crate) fn check(&self, answer: &str) -> Option<String> {
        let (last, proof) = answer.rsplit_once(",p=")?;
        let proof = BASE64.decode(proof.as_bytes()).ok()?;
        let password = stringprep::saslprep(self.password.text()).ok()?;
        let salted = stretch(password.as_bytes(), Self::SALT, Self::ROUNDS);
        let theirs = Sha256::digest(mac(&*salted, &[b"Client Key"]).as_slice());
        let said = format!("{},{},{last}", self.first, self.question);
        let signature = mac(&theirs, &[said.as_bytes()]);
        let key: Vec<u8> = proof.iter().zip(signature.iter()).map(|(a, b)| a ^ b).collect();
        let ours = mac(&*mac(&*salted, &[b"Server Key"]), &[said.as_bytes()]);
        (Sha256::digest(&key) == theirs).then(|| format!("v={}", BASE64.encode(&*ours)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUESTION: &str = "r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,\
                            s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096";

    fn example() -> Scram {
        Scram::with("user", &Secret::new("pencil"), "rOprNGfwEbeRWgbNEkqO")
    }

    #[test]
    fn it_matches_the_published_example() {
        let scram = example();
        assert_eq!(scram.first(), "n,,n=user,r=rOprNGfwEbeRWgbNEkqO");
        let (answer, expected) = scram.answer(QUESTION).unwrap();
        assert_eq!(
            answer,
            "c=biws,r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,\
             p=dHzbZapWIk4jUhN+Ute9ytag9zjfMHgsqmmiz7AndVQ="
        );
        assert!(expected.is_proven("v=6rriTRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4="));
        for wrong in ["v=6rriTRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G5=", "v=", "", "e=other"] {
            assert!(!expected.is_proven(wrong), "{wrong}");
        }
    }

    #[test]
    fn odd_questions_get_no_answer() {
        for question in [
            // Somebody else's number, or ours with nothing added to it.
            "r=another,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096",
            "r=rOprNGfwEbeRWgbNEkqO,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096",
            "r=rOprNGfwEbeRWgbNEkqOx,s=,i=4096",
            "r=rOprNGfwEbeRWgbNEkqOx,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=0",
            "r=rOprNGfwEbeRWgbNEkqOx,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4000000000",
            "r=rOprNGfwEbeRWgbNEkqOx",
            "",
        ] {
            assert!(example().answer(question).is_none(), "{question}");
        }
    }

    #[test]
    fn both_sides_agree() {
        // "ﬁ" is one letter, and means the same as two.
        let scram = Scram::new(&Secret::new("caf\u{e9} \u{fb01}n")).unwrap();
        let judge = Judge::new(&scram.first(), &Secret::new("cafe\u{301} fin")).unwrap();
        let (answer, expected) = scram.answer(judge.question()).unwrap();
        assert!(expected.is_proven(&judge.check(&answer).unwrap()));

        let scram = Scram::new(&Secret::new("other")).unwrap();
        let judge = Judge::new(&scram.first(), &Secret::new("right")).unwrap();
        let (answer, _) = scram.answer(judge.question()).unwrap();
        assert_eq!(judge.check(&answer), None);
    }
}
