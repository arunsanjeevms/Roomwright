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

fn desks(stage: &Stage) -> Result<Vec<DeskView>, Box<dyn Error>> {
    use DeskState::*;
    use Kind::*;
    let class: [(&str, &str, DeskState, Kind, &str, i32); 24] = [
        ("Amira Khan", "Writer", Live, Essay, "The water cycle", 0),
        ("Ben Otieno", "Writer", Live, Essay, "The water cycle", 1),
        ("Chloé Martin", "Browser", Live, Web, "Rivers of Europe", 0),
        ("Dev Patel", "Tables", Live, Sheet, "Rainfall", 0),
        ("Ella Novak", "Writer", Live, Essay, "Water on the move", 2),
        ("Femi Adeyemi", "Off since 10:42", Offline, Desktop, "", 0),
        ("Grace Lin", "Browser", Live, Web, "Clouds explained", 1),
        ("Hugo Silva", "Star Hopper", Live, Game, "", 0),
        ("Imani Brooks", "Writer", Live, Essay, "The water cycle", 2),
        ("Jonas Weber", "Graphs", Live, Maths, "Graph of the day", 0),
        ("Kira Tanaka", "Draw", Live, Paint, "Landscape", 0),
        ("Leo Rossi", "Idle for 6 minutes", Live, Desktop, "", 0),
        ("Maya Cohen", "Tables", Live, Sheet, "Rainfall", 0),
        ("Noah Fischer", "Browser", Live, Web, "Rivers of Europe", 0),
        ("Olivia Costa", "Code", Live, Code, "rain_gauge", 0),
        ("Priya Nair", "Writer", Live, Essay, "Where rain goes", 0),
        ("Quinn Murphy", "", Protected, Desktop, "", 0),
        ("Rosa Alvarez", "Browser", Live, Web, "Clouds explained", 1),
        ("Sam Okafor", "Writer", Live, Essay, "The water cycle", 0),
        ("Tala Haddad", "Graphs", Live, Maths, "Graph of the day", 0),
        ("Uma Berg", "Tables", Live, Sheet, "Rainfall", 0),
        ("Viktor Lund", "Code", Live, Code, "rain_gauge", 0),
        ("LAB-23", "", Nobody, Desktop, "", 0),
        ("Zoe Papadakis", "Draw", Live, Paint, "Landscape", 0),
    ];
    let mut desks = Vec::new();
    for (index, (name, note, state, kind, heading, variant)) in class.into_iter().enumerate() {
        let column = index % 6;
        // Pairs of desks with aisles between them.
        let aisle = (column / 2) as f32 * 0.35;
        desks.push(DeskView {
            id: index as i32,
            name: name.into(),
            note: note.into(),
            state,
            picture: if state == Live {
                draw(stage, kind, heading, variant)?
            } else {
                Image::default()
            },
            x: column as f32 + aisle,
            y: (index / 6) as f32,
            selected: false,
            current: false,
            hand: name == "Priya Nair",
        });
    }
    Ok(desks)
}
