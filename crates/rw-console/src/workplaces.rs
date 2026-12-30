//! Everybody who works on a server over Remote Desktop has a desk of their own here. The
//! server says who is there, and nobody has to enrol them.

use std::sync::Arc;

use rw_proto::{PublicKey, Workplace};

use crate::{ConsoleEvent, KnownPc, console::Shared, settings::ConsoleSettings};

/// More people than any server can take. One that has been taken over can't fill the room
/// with more desks than that.
const MOST: usize = 250;

impl ConsoleSettings {
    /// Whoever works on a server at the moment gets a desk, or is found at theirs again.
    /// Returns who that is.
    fn take_in_workplaces(&mut self, server: &PublicKey, there: &[Workplace]) -> Vec<PublicKey> {
        // Someone who works on a server can't bring others.
        let Some(from) = self.pc(server).filter(|pc| pc.server.is_none()).cloned() else {
            return Vec::new();
        };
        // They are where the server is, and nowhere else.
        let host = from.address.as_deref().and_then(|address| address.rsplit_once(':'));
        let mut keys = Vec::new();
        for Workplace { key, name, port } in there.iter().take(MOST) {
            let address = host.map(|(host, _)| format!("{host}:{port}"));
            match self.pc_mut(key) {
                Some(known) if known.server == Some(*server) => {
                    name.clone_into(&mut known.name);
                    known.address = address;
                }
                // No server can speak for a PC that came by itself or with another one.
                Some(_) => continue,
                None => self.pcs.push(KnownPc {
                    key: *key,
                    name: name.clone(),
                    nickname: None,
                    address,
                    group: from.group.clone(),
                    place: None,
                    cards: Vec::new(),
                    server: Some(*server),
                }),
            }
            keys.push(*key);
        }
        keys
    }

    /// Everybody who has ever worked on this server.
    pub(crate) fn workplaces_of(&self, server: &PublicKey) -> Vec<PublicKey> {
        let theirs = self.pcs.iter().filter(|pc| pc.server == Some(*server));
        theirs.map(|pc| pc.key).collect()
    }
}

impl Shared {
    pub(crate) fn heard_about_workplaces(self: &Arc<Self>, server: PublicKey, there: &[Workplace]) {
        let (before, mut settings) = {
            let settings = self.settings();
            (settings.pcs.clone(), settings.clone())
        };
        settings.take_in_workplaces(&server, there);
        if settings.pcs != before
            && let Err(error) = self.change(|settings| settings.take_in_workplaces(&server, there))
        {
            // They are here for now, and the server will say so again.
            tracing::error!(%error, "who works on a server could not be saved");
        }
        let known = self.settings().workplaces_of(&server);
        for key in known {
            let is_there = there.iter().any(|place| place.key == key);
            if is_there {
                // They have been away, but now they can be reached.
                self.call_often_again(key);
            } else if !self.sessions().contains_key(&key) {
                self.stop_dialling(&key);
            }
            if is_there && !before.iter().any(|pc| pc.key == key) {
                self.emit(ConsoleEvent::PcChanged(key));
            }
        }
    }

    /// Whether this is not a PC but where somebody works on a server.
    pub(crate) fn is_workplace(&self, key: &PublicKey) -> bool {
        self.settings().pc(key).is_some_and(|pc| pc.server.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc(id: u8, address: Option<&str>) -> KnownPc {
        KnownPc {
            key: PublicKey([id; 32]),
            name: format!("TS-{id:02}"),
            nickname: None,
            address: address.map(str::to_owned),
            group: vec!["Library".into()],
            place: None,
            cards: Vec::new(),
            server: None,
        }
    }

    fn place(id: u8, port: u16) -> Workplace {
        Workplace { key: PublicKey([id; 32]), name: format!("student{id}"), port }
    }

    #[test]
    fn a_server_brings_whoever_works_on_it() {
        let pcs = vec![pc(1, Some("10.0.0.5:47800")), pc(2, Some("[fd00::2]:47800")), pc(3, None)];
        let mut settings = ConsoleSettings { pcs, ..ConsoleSettings::default() };
        let (one, two, three) = (PublicKey([1; 32]), PublicKey([2; 32]), PublicKey([3; 32]));
        let known = |settings: &ConsoleSettings, id: u8| {
            let pc = settings.pc(&PublicKey([id; 32])).unwrap();
            (pc.name.clone(), pc.address.clone(), pc.server)
        };
        let there = settings.take_in_workplaces(&one, &[place(10, 5000), place(11, 5001)]);
        assert_eq!(there, [PublicKey([10; 32]), PublicKey([11; 32])]);
        let expected = ("student10".to_owned(), Some("10.0.0.5:5000".to_owned()), Some(one));
        assert_eq!(known(&settings, 10), expected);
        assert_eq!(settings.pc(&PublicKey([10; 32])).unwrap().group, ["Library"]);

        // The next day one of them has another port, and the other one isn't there.
        settings.pc_mut(&PublicKey([10; 32])).unwrap().nickname = Some("Amira".into());
        assert_eq!(settings.take_in_workplaces(&one, &[place(10, 6000)]).len(), 1);
        assert_eq!(known(&settings, 10).1.as_deref(), Some("10.0.0.5:6000"));
        assert_eq!(settings.pc(&PublicKey([10; 32])).unwrap().label(), "Amira");
        assert_eq!(settings.workplaces_of(&one).len(), 2);

        // Another server can be reached in its own way, or not at all.
        settings.take_in_workplaces(&two, &[place(20, 5000)]);
        assert_eq!(known(&settings, 20).1.as_deref(), Some("[fd00::2]:5000"));
        settings.take_in_workplaces(&three, &[place(30, 5000)]);
        assert_eq!(known(&settings, 30).1, None);
    }

    #[test]
    fn a_server_speaks_only_for_its_own() {
        let pcs = vec![pc(1, Some("10.0.0.5:47800")), pc(2, Some("10.0.0.6:47800"))];
        let mut settings = ConsoleSettings { pcs, ..ConsoleSettings::default() };
        let (one, two) = (PublicKey([1; 32]), PublicKey([2; 32]));
        settings.take_in_workplaces(&two, &[place(20, 5000)]);
        let before = settings.pcs.clone();
        // It can't move another PC, or itself, or somebody at another server.
        for taken in [one, two, PublicKey([20; 32])] {
            let there = [Workplace { key: taken, name: "mine now".into(), port: 1 }];
            assert_eq!(settings.take_in_workplaces(&one, &there), []);
        }
        // Whoever works on a server isn't one, and strangers aren't even known.
        let there = [place(40, 5000)];
        assert_eq!(settings.take_in_workplaces(&PublicKey([20; 32]), &there), []);
        assert_eq!(settings.take_in_workplaces(&PublicKey([99; 32]), &there), []);
        assert_eq!(settings.pcs, before);

        let many: Vec<_> = (0..=u16::MAX)
            .map(|number| {
                let mut key = [7; 32];
                key[..2].copy_from_slice(&number.to_be_bytes());
                Workplace { key: PublicKey(key), name: "one of many".into(), port: number }
            })
            .collect();
        assert_eq!(settings.take_in_workplaces(&one, &many).len(), MOST);
    }
}
