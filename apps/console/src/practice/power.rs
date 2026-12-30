//! Switches a made-up PC off, and on again when it is woken.

use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use anyhow::Context;
use rw_link::Identity;
use rw_proto::{Capabilities, PowerAction};
use rw_student::{DeskHandle, Kind, Machine, Node, NodeConfig};
use tokio::{
    net::UdpSocket,
    sync::{mpsc::UnboundedReceiver, watch},
    time::sleep,
};
use zeroize::Zeroizing;

use super::{pc::PracticePc, screens::Switched};

/// How long programs take to end, and how long until the PC is on again.
const WINDING_DOWN: Duration = Duration::from_millis(1500);
const STARTING: Duration = Duration::from_secs(5);
/// Someone else may be using the port of a PC that comes back.
const TRY_AGAIN: Duration = Duration::from_secs(1);
/// How often a waking packet names the network card.
const COPIES: usize = 16;

/// Everything that makes a made-up PC the same one after a restart.
pub struct MadeUpPc {
    pub name: String,
    pub folder: PathBuf,
    /// Only this PC can reach it. Port 0 picks one the first time.
    pub address: SocketAddr,
    pub identity: Identity,
    pub desk: DeskHandle,
    pub machine: Arc<PracticePc>,
    /// Divides the time that everything takes, for tests.
    pub haste: u32,
}

impl MadeUpPc {
    pub async fn switch_on(&mut self) -> anyhow::Result<Node> {
        let config = NodeConfig {
            name: self.name.clone(),
            folder: self.folder.clone(),
            listen: Some(self.address),
            media: Capabilities::default(),
            dry_run: true,
            kind: Kind::Pc,
        };
        let identity = Identity::from_private(Zeroizing::new(*self.identity.private_bytes()))?;
        let machine = Arc::clone(&self.machine) as Arc<dyn Machine>;
        let node = Node::start(config, identity, self.desk.clone(), machine)
            .await
            .context("starting a made-up student")?;
        self.address = node.address();
        Ok(node)
    }

    /// Goes on until the class is over, however often the PC is switched off.
    pub async fn live(
        mut self,
        node: Node,
        mut wishes: UnboundedReceiver<PowerAction>,
        mut over: watch::Receiver<bool>,
    ) {
        let mut node = Some(node);
        loop {
            let action = tokio::select! {
                _ = over.changed() => break,
                action = wishes.recv() => action,
            };
            let Some(action) = action else { break };
            self.go_off(action, &mut node).await;
            tokio::select! {
                _ = over.changed() => break,
                back = self.come_back(action) => node = Some(back),
            }
            self.machine.switched(Switched::On);
            // Whatever was asked for in the meantime went to a PC that was off.
            while wishes.try_recv().is_ok() {}
        }
        if let Some(node) = node {
            node.stop().await;
        }
    }

    async fn go_off(&self, action: PowerAction, node: &mut Option<Node>) {
        let sleeps = matches!(action, PowerAction::Sleep | PowerAction::Hibernate);
        self.machine.switched(if sleeps { Switched::Asleep } else { Switched::Off });
        sleep(WINDING_DOWN / self.haste).await;
        if let Some(node) = node.take() {
            node.stop().await;
        }
    }

    async fn come_back(&mut self, action: PowerAction) -> Node {
        if action != PowerAction::Restart
            && let Err(error) = self.hear_its_number().await
        {
            tracing::warn!(%error, name = self.name, "a made-up PC can't be woken");
            std::future::pending::<()>().await;
        }
        sleep(STARTING / self.haste).await;
        loop {
            match self.switch_on().await {
                Ok(node) => return node,
                Err(error) => tracing::warn!(%error, name = self.name, "trying again"),
            }
            sleep(TRY_AGAIN).await;
        }
    }

    /// Listens like the network card of a PC that is off.
    async fn hear_its_number(&self) -> std::io::Result<()> {
        let socket = UdpSocket::bind(self.address).await?;
        let cards = self.machine.cards();
        let mut packet = [0; 256];
        loop {
            let length = match socket.recv_from(&mut packet).await {
                Ok((length, _)) => length,
                // Longer than any that would be meant for this PC, for example.
                Err(_) => {
                    sleep(TRY_AGAIN).await;
                    continue;
                }
            };
            let copies = packet[..length].get(6..).unwrap_or_default().chunks_exact(6);
            let names = |copy: &[u8]| cards.iter().any(|card| card.0 == copy);
            if copies.filter(|copy| names(copy)).count() >= COPIES {
                return Ok(());
            }
        }
    }
}
