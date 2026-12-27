//! Draws the console's windows with made-up students, for the guide and for
//! spotting visual changes. Usage: `shots <folder> [name filter]`.

mod demo_screens;

use std::{error::Error, path::PathBuf, rc::Rc};

use demo_screens::{Kind, draw};
use roomwright_console::ui::{
    DeskState, DeskView, FactView, FoundPc, LogRow, LookWindow, MainWindow, NeedView,
    SelectionView, SettingsView, SheetKind, Theme,
};
use rw_ui::offscreen::Stage;
use slint::{
    ComponentHandle, Global, Image, ModelRc, SharedString, VecModel, language::ColorScheme,
};

fn list<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(items)))
}

fn words(items: &[&str]) -> ModelRc<SharedString> {
    list(items.iter().map(|&item| item.into()).collect())
}
