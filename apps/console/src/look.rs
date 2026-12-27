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

impl Look {
    pub fn open(app: &Rc<App>, pc: PublicKey) -> Result<Self, slint::PlatformError> {
        let window = LookWindow::new()?;
        Theme::get(&window).invoke_choose(scheme(app.console.settings().view.colours));
        let weak = Rc::downgrade(app);
        window.window().on_close_requested(move || {
            if let Some(app) = weak.upgrade() {
                app.with_look(|look| look.close(&app));
            }
            CloseRequestResponse::HideWindow
        });
        for forward in [false, true] {
            let weak = Rc::downgrade(app);
            let go = move || {
                if let Some(app) = weak.upgrade() {
                    app.look_at_neighbour(forward);
                }
            };
            if forward { window.on_next(go) } else { window.on_previous(go) }
        }
        let weak = Rc::downgrade(app);
        window.on_options_changed(move || {
            if let Some(app) = weak.upgrade() {
                app.with_look(|look| look.ask(&app));
            }
        });
        let weak = Rc::downgrade(app);
        window.on_save_picture(move || {
            if let Some(app) = weak.upgrade() {
                app.with_look(|look| app.save_pictures(vec![look.pc.get()], look.monitor()));
            }
        });
        let look = Self {
            window,
            pc: Cell::new(pc),
            is_open: Cell::new(true),
            monitors: RefCell::default(),
            has_picture: Cell::new(false),
            pictures: Cell::new(0),
            size: Cell::new((0, 0)),
        };
        look.start(app);
        look.window.show()?;
        Ok(look)
    }
}
