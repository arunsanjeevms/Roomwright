//! Lets the desk run in another process than the network.
//!
//! On a real PC a service owns the network and the keys, and an agent runs in the
//! session of whoever is signed in. They talk through two pipes that only the
//! agent inherits, so there is no door that another program could knock on.
//!
//! The service side looks like an ordinary desk. While nobody is signed in it
//! remembers what the consoles want, and passes it on to the next agent.

use std::{
    collections::HashMap,
    io,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use rw_proto::{
    Command, HelpCommand, Hold, InputEvent, LookCommand, MediaPacket, Refusal, Reply, ScreenState,
    SealedCommand, StreamId, StudentEvent, StudentStatus, ViewOptions, WallOptions, decode, encode,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    sync::{mpsc, watch},
    task::{JoinHandle, JoinSet},
};

use crate::{
    ConsolePort, Desk, DeskHandle, Platform, SessionId, Viewer,
    desk::{Answering, Order},
};

/// Pictures on their way to one console. With fewer the agent waits too often,
/// and with more they arrive late.
const PICTURES_AHEAD: u32 = 2;
/// Larger messages mean that the two sides no longer understand each other.
const LARGEST_MESSAGE: usize = 64 * 1024 * 1024;
