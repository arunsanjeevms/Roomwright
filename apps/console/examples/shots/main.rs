//! Draws the console's windows with made-up students, for the guide and for
//! spotting visual changes. Usage: `shots <folder> [name filter] [scale]`.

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
            eyes_up: false,
            locked: false,
            controlled: false,
        });
    }
    Ok(desks)
}

fn fill(window: &MainWindow, desks: Vec<DeskView>) {
    window.set_known_pcs(desks.len() as i32);
    window.set_desks(list(desks));
    window.set_plan_width(6.7);
    window.set_plan_height(4.0);
    window.set_class_title("Year 8 Geography".into());
    window.set_class_subtitle("22 of 24 connected".into());
    window.set_group_filters(words(&["Everyone", "Year 8 / Set 1", "Year 8 / Set 2"]));
    window.set_groups(words(&["Year 8 / Set 1", "Year 8 / Set 2"]));
    window.set_connected("22 of 24 connected".into());
    window.set_pace("New picture every second".into());
    window.set_clock("10:48".into());
    window.set_version("0.1.0".into());
    window.set_fingerprint("K7QM-2VXA-9DHT-R4WE".into());
    window.set_needs(list(vec![
        NeedView {
            id: 15,
            title: "Priya Nair".into(),
            note: "Hand up for 2 minutes".into(),
            state: DeskState::Live,
            hand: true,
        },
        NeedView {
            id: 5,
            title: "Femi Adeyemi".into(),
            note: "Lost connection at 10:42".into(),
            state: DeskState::Offline,
            hand: false,
        },
    ]));
    window.set_settings(SettingsView {
        display_name: "Ms Okonkwo".into(),
        school: "Hill Road School".into(),
        listen: false,
        port: "47801".into(),
        theme: 0,
        picture_seconds: 1,
        quality: 70,
        all_monitors: false,
    });
}

fn select(window: &MainWindow, mut desks: Vec<DeskView>, chosen: &[i32]) {
    for desk in &mut desks {
        desk.selected = chosen.contains(&desk.id);
    }
    let first = desks.iter().find(|desk| desk.selected).cloned();
    window.set_desks(list(desks));
    let Some(first) = first else { return };
    window.set_chosen_name(first.name.clone());
    window.set_chosen_pc_name("LAB-04".into());
    let fact = |label: &str, value: &str| FactView { label: label.into(), value: value.into() };
    window.set_selection(if chosen.len() == 1 {
        SelectionView {
            count: 1,
            online: 1,
            title: first.name,
            subtitle: "Live".into(),
            facts: list(vec![
                fact("PC", "LAB-04"),
                fact("Signed in", "d.patel"),
                fact("Using", "Tables"),
                fact("Group", "Year 8 / Set 1"),
                fact("Screens", "1920 × 1080, 1280 × 1024"),
            ]),
        }
    } else {
        SelectionView {
            count: chosen.len() as i32,
            online: chosen.len() as i32,
            title: format!("{} students", chosen.len()).into(),
            subtitle: "All connected".into(),
            facts: list(vec![]),
        }
    });
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(args.next().unwrap_or_else(|| "target/shots".into()));
    let filter = args.next().unwrap_or_default();
    let zoom: f32 = args.next().map_or(Ok(1.0), |scale| scale.parse())?;
    let stage = Stage::set_up()?;
    let class = desks(&stage)?;

    let shot = |name: &str,
                scale: f32,
                scheme: ColorScheme,
                set_up: &dyn Fn(&MainWindow)|
     -> Result<(), Box<dyn Error>> {
        if !name.contains(&filter) {
            return Ok(());
        }
        let window = MainWindow::new()?;
        Theme::get(&window).invoke_choose(scheme);
        fill(&window, class.clone());
        window.set_tile(124.0);
        set_up(&window);
        let actor = stage.show(&window, 1280.0, 800.0, scale * zoom)?;
        window.invoke_view_changed();
        actor.wait(std::time::Duration::from_millis(400));
        actor.save(&folder.join(format!("{name}.png")))?;
        window.hide()?;
        Ok(())
    };
    let light = ColorScheme::Light;
    let dark = ColorScheme::Dark;

    shot("room-plan", 1.0, light, &|_| {})?;
    shot("room-plan-dark", 1.0, dark, &|_| {})?;
    shot("room-grid", 1.0, light, &|w| {
        w.set_grid(true);
        w.set_tile(208.0);
    })?;
    shot("room-small", 1.0, light, &|w| w.set_tile(100.0))?;
    shot("room-one-chosen", 1.0, light, &|w| select(w, class.clone(), &[3]))?;
    shot("room-many-chosen", 1.0, dark, &|w| {
        select(w, class.clone(), &[0, 1, 2, 6, 7]);
        w.set_toast("Saved 5 pictures".into());
    })?;
    shot("room-arranging", 1.0, light, &|w| {
        select(w, class.clone(), &[4]);
        w.set_arranging(true);
    })?;
    shot("room-empty", 1.0, light, &|w| {
        w.set_known_pcs(0);
        w.set_desks(list(vec![]));
        w.set_needs(list(vec![]));
        w.set_class_title("No PCs yet".into());
        w.set_class_subtitle("".into());
        w.set_connected("0 connected".into());
    })?;
    shot("add-pcs", 1.0, light, &|w| {
        w.set_saved_to("Documents\\Hill Road.rwenrol".into());
        w.set_found(list(vec![
            FoundPc { name: "LAB-07".into(), address: "10.0.4.17".into() },
            FoundPc { name: "LAB-12".into(), address: "10.0.4.22".into() },
        ]));
        w.set_sheet(SheetKind::AddPcs);
    })?;
    for (name, kind) in [
        ("rename", SheetKind::Rename),
        ("regroup", SheetKind::Regroup),
        ("remove", SheetKind::Remove),
        ("settings", SheetKind::Settings),
        ("about", SheetKind::About),
    ] {
        shot(name, 1.0, light, &|w| {
            select(w, class.clone(), &[3]);
            w.set_sheet(kind);
        })?;
    }
    shot("action-log", 1.0, light, &|w| {
        let row = |time: &str, pc: &str, action: &str, outcome: &str, failed| LogRow {
            time: time.into(),
            who: "Ms Okonkwo".into(),
            pc: pc.into(),
            action: action.into(),
            outcome: outcome.into(),
            failed,
        };
        w.set_action_log(list(vec![
            row("Today 10:47", "Dev Patel", "Looked at the screen", "Done", false),
            row(
                "Today 10:44",
                "Quinn Murphy",
                "Saved a picture",
                "Windows is showing a protected screen",
                true,
            ),
            row("Today 10:41", "Amira Khan", "Saved a picture", "Done", false),
        ]));
        w.set_sheet(SheetKind::ActionLog);
    })?;
    shot("room-150", 1.5, light, &|_| {})?;

    if "look".contains(&filter) || filter.is_empty() {
        let window = LookWindow::new()?;
        window.set_student("Dev Patel".into());
        window.set_note("LAB-04 · using Tables".into());
        window.set_state(DeskState::Live);
        window.set_picture(class[3].picture.clone());
        window.set_monitors(words(&["Monitor 1", "Monitor 2"]));
        window.set_has_previous(true);
        window.set_has_next(true);
        window.set_rate("15 pictures a second · 1920 × 1080".into());
        stage.show(&window, 1120.0, 760.0, 1.0)?.save(&folder.join("look.png"))?;
    }
    Ok(())
}
