//! On a server where many people work at the same time over Remote Desktop, each of them
//! is on the network like a PC of their own, with their own key, rules and notes. The
//! server tells its consoles about them, so nobody has to enrol anything.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use rw_proto::{Capabilities, Workplace};
use rw_store::SettingsFile;
use rw_student::{DeskHandle, EnrolledConsole, Kind, Machine, Node, NodeConfig, StudentSettings};
use tokio::{
    sync::watch,
    task::{JoinHandle, JoinSet},
    time::timeout,
};

use crate::service::{GOODBYE, LOOK_AGAIN, SETTINGS, identity};

/// Has a folder for each account that has ever worked here.
const FOLDER: &str = "workplaces";

/// Somebody who works on this server at the moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Person {
    pub session: u32,
    /// The number of their account.
    pub account: String,
    pub name: String,
}

/// What stands for a person as long as they are here.
pub(crate) struct Hands {
    pub desk: DeskHandle,
    pub machine: Arc<dyn Machine>,
    /// Keeps the agent running, if there is one.
    pub keeper: Option<JoinHandle<()>>,
}

/// A server with people on it. Tests have made-up ones.
pub(crate) trait Host: Send + 'static {
    fn people(&self) -> Vec<Person>;
    /// `folder` belongs to this person's place alone, which closes when the sender of
    /// `ending` is gone.
    fn hands(&self, person: &Person, folder: &Path, ending: watch::Receiver<u64>) -> Hands;
}

/// How the server itself is on the network.
pub(crate) struct Server {
    pub name: String,
    pub folder: PathBuf,
    /// All that may see the server may see whoever works on it as well.
    pub consoles: Vec<EnrolledConsole>,
    pub media: Capabilities,
    pub dry_run: bool,
}

struct Open {
    person: Person,
    node: Node,
    keeper: Option<JoinHandle<()>>,
    /// As long as this is there, the keeper goes on.
    here: watch::Sender<u64>,
}

impl Open {
    async fn close(self) {
        drop(self.here);
        if let Some(keeper) = self.keeper
            && timeout(GOODBYE, keeper).await.is_err()
        {
            tracing::warn!(user = self.person.name, "the agent took too long to end");
        }
        self.node.stop().await;
    }

    fn told(&self, server: &str) -> Workplace {
        Workplace {
            key: self.node.public_key(),
            name: name_of(&self.person, server),
            port: self.node.address().port(),
        }
    }
}

/// The same person may work on several servers.
fn name_of(person: &Person, server: &str) -> String {
    format!("{} ({server})", person.name)
}

/// Opens a place for everybody who comes and closes it when they leave, until `changes`
/// ends. It counts whenever somebody signs in or out.
pub(crate) async fn keep(
    server: Server,
    host: impl Host,
    tell: watch::Sender<Vec<Workplace>>,
    mut changes: watch::Receiver<u64>,
) {
    let mut open: HashMap<u32, Open> = HashMap::new();
    loop {
        changes.mark_unchanged();
        let people = host.people();
        let mut leaving = JoinSet::new();
        let gone = open.extract_if(|_, open| !people.contains(&open.person));
        gone.for_each(|(_, open)| drop(leaving.spawn(open.close())));
        leaving.join_all().await;
        for person in people {
            // Somebody may be here twice. Their place can't be.
            if open.values().any(|open| open.person.account == person.account) {
                continue;
            }
            match begin(&server, &host, person.clone()).await {
                Ok(new) => drop(open.insert(person.session, new)),
                Err(error) => {
                    tracing::error!(%error, user = person.name, "no place could be opened");
                }
            }
        }
        let mut told: Vec<_> = open.values().map(|open| open.told(&server.name)).collect();
        told.sort_by(|one, other| one.name.cmp(&other.name));
        tell.send_if_modified(|before| {
            let is_new = *before != told;
            if is_new {
                *before = told;
            }
            is_new
        });
        if let Ok(Err(_)) = timeout(LOOK_AGAIN, changes.changed()).await {
            break;
        }
    }
    let mut leaving = JoinSet::new();
    open.into_values().for_each(|open| drop(leaving.spawn(open.close())));
    leaving.join_all().await;
}

async fn begin(server: &Server, host: &impl Host, person: Person) -> anyhow::Result<Open> {
    let folder = server.folder.join(FOLDER).join(&person.account);
    fs::create_dir_all(&folder)?;
    let known = |console: &EnrolledConsole| EnrolledConsole {
        // The server vouches for this place, so there is nothing to prove.
        token: None,
        ..console.clone()
    };
    SettingsFile::new(folder.join(SETTINGS)).save(&StudentSettings {
        port: 0,
        consoles: server.consoles.iter().map(known).collect(),
        ..StudentSettings::default()
    })?;
    let identity = identity(&folder)?;
    let here = watch::Sender::new(0);
    let hands = host.hands(&person, &folder, here.subscribe());
    let config = NodeConfig {
        name: name_of(&person, &server.name),
        folder,
        listen: None,
        media: server.media,
        dry_run: server.dry_run,
        kind: Kind::Workplace,
    };
    let node = Node::start(config, identity, hands.desk, hands.machine).await?;
    tracing::info!(user = person.name, address = %node.address(), "a place has been opened");
    Ok(Open { person, node, keeper: hands.keeper, here })
}

/// The folders of everybody who has ever had a place here.
pub(crate) fn folders(folder: &Path) -> Vec<PathBuf> {
    let all = fs::read_dir(folder.join(FOLDER)).into_iter().flatten().flatten();
    all.map(|entry| entry.path()).filter(|path| path.is_dir()).collect()
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Mutex, PoisonError},
        time::Duration,
    };

    use rw_link::{EnrolmentFile, Identity};
    use rw_proto::Role;
    use rw_student::{Desk, SimulatedPc};

    use super::*;

    #[derive(Clone, Default)]
    struct MadeUp(Arc<Mutex<Vec<Person>>>);

    impl MadeUp {
        fn now(&self, people: &[(u32, &str)]) {
            let person = |&(session, name): &(u32, &str)| Person {
                session,
                account: format!("S-1-5-21-{name}"),
                name: name.to_owned(),
            };
            *self.0.lock().unwrap() = people.iter().map(person).collect();
        }
    }

    impl Host for MadeUp {
        fn people(&self) -> Vec<Person> {
            self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
        }

        fn hands(&self, person: &Person, _: &Path, mut ending: watch::Receiver<u64>) -> Hands {
            let pc = Arc::new(SimulatedPc::new(person.session));
            let keeper = tokio::spawn(async move { while ending.changed().await.is_ok() {} });
            Hands { desk: Desk::start(Arc::clone(&pc) as _), machine: pc, keeper: Some(keeper) }
        }
    }

    #[tokio::test]
    async fn everybody_has_the_same_place_whenever_they_come() {
        let folder = tempfile::tempdir().unwrap();
        let expires = jiff::Timestamp::now() + Duration::from_secs(3600);
        let console = Identity::generate().unwrap().public();
        let file = EnrolmentFile::new("Hill Road", "Library", console, Role::Teacher, expires);
        let server = Server {
            name: "TS-01".into(),
            folder: folder.path().into(),
            consoles: vec![file.unwrap().into()],
            media: Capabilities::default(),
            dry_run: true,
        };
        let host = MadeUp::default();
        let (tell, mut told) = watch::channel(Vec::new());
        let (sign_in, changes) = watch::channel(0);
        let keeper = tokio::spawn(keep(server, host.clone(), tell, changes));
        let mut now = async |people: &[(u32, &str)]| {
            host.now(people);
            sign_in.send_modify(|count| *count += 1);
            let wait = timeout(Duration::from_secs(20), told.changed());
            wait.await.expect("it is told in time").unwrap();
            told.borrow_and_update().clone()
        };
        let names = |told: &[Workplace]| -> Vec<String> {
            told.iter().map(|place| place.name.clone()).collect()
        };

        let first = now(&[(3, "hugo"), (2, "amira")]).await;
        assert_eq!(names(&first), ["amira (TS-01)", "hugo (TS-01)"]);
        assert!(first[0].key != first[1].key && first[0].port != first[1].port);
        // Each has the consoles of the server, and nothing left to prove.
        let own = &folders(folder.path())[0];
        let settings: StudentSettings = SettingsFile::new(own.join(SETTINGS)).load().unwrap().value;
        assert_eq!(settings.console(&console).unwrap().token, None);

        let second = now(&[(3, "hugo")]).await;
        assert_eq!(second, first[1..]);
        // She comes back in another session, and once more in a third.
        let third = now(&[(3, "hugo"), (5, "amira"), (6, "amira")]).await;
        assert_eq!(names(&third), names(&first));
        assert_eq!((third[0].key, third[1].clone()), (first[0].key, first[1].clone()));
        assert_eq!(folders(folder.path()).len(), 2);

        drop(sign_in);
        timeout(Duration::from_secs(20), keeper).await.expect("it ends").unwrap();
    }
}
