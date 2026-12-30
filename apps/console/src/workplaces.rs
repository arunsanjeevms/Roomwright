//! Desks of people who work on a server over Remote Desktop. They look like PCs, but some
//! things belong to the server alone.

use std::collections::HashSet;

use rw_console::KnownPc;
use rw_proto::PublicKey;

pub(crate) const ASK_THE_SERVER: &str =
    "Others may be working on the same server. Choose the server's own desk for that";

fn server_of(pcs: &[KnownPc], key: &PublicKey) -> Option<PublicKey> {
    pcs.iter().find(|pc| pc.key == *key)?.server
}

/// These, and everybody who works on the servers among them.
pub(crate) fn with_theirs(pcs: &[KnownPc], chosen: &[PublicKey]) -> Vec<PublicKey> {
    let theirs = pcs.iter().filter(|pc| pc.server.is_some_and(|server| chosen.contains(&server)));
    let theirs = theirs.map(|pc| pc.key).filter(|key| !chosen.contains(key));
    chosen.iter().copied().chain(theirs).collect()
}

/// What these stand on: a server in the place of whoever works on it.
pub(crate) fn machines(pcs: &[KnownPc], chosen: &HashSet<PublicKey>) -> HashSet<PublicKey> {
    chosen.iter().map(|key| server_of(pcs, key).unwrap_or(*key)).collect()
}

/// What becomes of desks that are removed.
pub(crate) fn removing(pcs: &[KnownPc], chosen: &[PublicKey]) -> &'static str {
    let mut servers = chosen.iter().map(|key| server_of(pcs, key));
    if !chosen.is_empty() && servers.all(|server| server.is_some_and(|it| !chosen.contains(&it))) {
        "Their places on this room's plan go, too. When somebody signs in to the server again, \
         they get a new desk."
    } else if with_theirs(pcs, chosen).len() > chosen.len() {
        "This console forgets them and can't see them any more. Everybody who works on the \
         server goes with it. To bring one back, install a new enrolment file on it."
    } else {
        "This console forgets them and can't see them any more. To bring one back, install a \
         new enrolment file on it."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc(id: u8, server: Option<u8>) -> KnownPc {
        KnownPc {
            key: PublicKey([id; 32]),
            name: format!("PC-{id}"),
            nickname: None,
            address: None,
            group: Vec::new(),
            place: None,
            cards: Vec::new(),
            server: server.map(|id| PublicKey([id; 32])),
        }
    }

    fn keys(ids: &[u8]) -> Vec<PublicKey> {
        ids.iter().map(|id| PublicKey([*id; 32])).collect()
    }

    #[test]
    fn a_server_and_whoever_works_on_it_belong_together() {
        let pcs = [pc(1, None), pc(2, None), pc(21, Some(2)), pc(22, Some(2))];
        assert_eq!(with_theirs(&pcs, &keys(&[1])), keys(&[1]));
        assert_eq!(with_theirs(&pcs, &keys(&[2, 21])), keys(&[2, 21, 22]));
        let set = |ids: &[u8]| keys(ids).into_iter().collect::<HashSet<_>>();
        assert_eq!(machines(&pcs, &set(&[21, 1, 22])), set(&[2, 1]));
        assert_eq!(machines(&pcs, &set(&[])), set(&[]));

        let says = |ids: &[u8], words: &str| removing(&pcs, &keys(ids)).contains(words);
        assert!(says(&[1], "enrolment file") && !says(&[1], "server"));
        assert!(says(&[2], "goes with it") && says(&[1, 2, 21], "goes with it"));
        assert!(says(&[21, 22], "signs in") && !says(&[21], "enrolment"));
        assert!(says(&[1, 21], "enrolment file"));
    }
}
