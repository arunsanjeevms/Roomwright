//! The window that shows one student's screen, large.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use rw_console::LinkState;
use rw_proto::{Codec, Command, LookCommand, MonitorChoice, PublicKey, ScreenState, ViewOptions};
use slint::{CloseRequestResponse, ComponentHandle, Global, Image, SharedString};

use crate::{
    app::{App, list, scheme},
    pictures::{CLOSE_UP, Shown},
    ui::{DeskState, LookWindow, Theme},
};

pub struct Look {
    window: LookWindow,
    pc: Cell<PublicKey>,
    /// A closed window is kept, ready for the next time.
    is_open: Cell<bool>,
    /// What the monitor list was last filled with.
    monitors: RefCell<Vec<String>>,
    has_picture: Cell<bool>,
    pictures: Cell<u32>,
    size: Cell<(u32, u32)>,
}
