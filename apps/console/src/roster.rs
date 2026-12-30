//! Lists that say which name and which group belongs to which PC.
//!
//! Schools have them already, usually in Excel. Before a list changes anything, the
//! teacher sees what it would change.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use jiff::tz::TimeZone;
use rw_console::KnownPc;
use rw_proto::PublicKey;
use rw_report::{Cell, Column, Table, Width, read_csv, to_csv};

use crate::{
    app::{App, NewFile, list, on},
    files::Wanted,
    room::parse_group,
    text_file::read_text,
    ui::{NameRow, SheetKind},
};

/// What the columns may be called.
const PC: [&str; 8] =
    ["pc", "pc name", "computer", "computer name", "device", "device name", "host", "hostname"];
const NAME: [&str; 6] = ["name", "student", "student name", "display name", "full name", "label"];
const FIRST: [&str; 3] = ["first name", "forename", "given name"];
const LAST: [&str; 3] = ["last name", "surname", "family name"];
const GROUP: [&str; 4] = ["group", "class", "room", "set"];
/// Longer names don't fit on a desk anyway.
const LONGEST_NAME: usize = 80;

/// One PC that gets another name or group.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Change {
    pc: PublicKey,
    /// What the PC calls itself.
    own_name: String,
    /// What it is called now and from then on. The same if only the group changes.
    name: (String, String),
    group: (Vec<String>, Vec<String>),
}

/// What a list would change.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Plan {
    changes: Vec<Change>,
    /// How many lines say what is so already.
    same: usize,
    /// Why some lines are left out.
    left_out: Vec<String>,
}

/// Where a list says what.
struct Columns {
    pc: usize,
    /// More than one belong together, such as a first and a last name.
    name: Vec<usize>,
    group: Option<usize>,
}

impl Columns {
    /// From the titles in the first line, if they are titles.
    fn titled(titles: &[String]) -> Option<Self> {
        let find = |names: &[&str]| {
            titles.iter().position(|title| names.contains(&title.to_lowercase().as_str()))
        };
        let name = find(&NAME).map_or_else(
            || find(&FIRST).into_iter().chain(find(&LAST)).collect(),
            |name| vec![name],
        );
        Some(Self { pc: find(&PC)?, name, group: find(&GROUP) })
    }
}

fn plan(text: &str, pcs: &[KnownPc]) -> Result<Plan, String> {
    let rows = read_csv(text);
    let mut known: HashMap<String, Vec<&KnownPc>> = HashMap::new();
    for pc in pcs {
        known.entry(pc.name.to_lowercase()).or_default().push(pc);
    }
    let cell =
        |row: &[String], column: usize| row.get(column).map_or("", String::as_str).to_owned();
    let (columns, rows) = match rows.first().and_then(|first| Columns::titled(first)) {
        Some(columns) => (columns, &rows[1..]),
        // Without titles, the usual order has to make sense.
        None if rows.iter().any(|row| known.contains_key(&cell(row, 0).to_lowercase())) => {
            (Columns { pc: 0, name: vec![1], group: Some(2) }, &rows[..])
        }
        None => {
            return Err("It needs a column called “PC”, with the names that the PCs have in \
                        Windows, and one called “Name” or “Group”."
                .into());
        }
    };
    if columns.name.is_empty() && columns.group.is_none() {
        return Err("It has a column with PCs, but none called “Name” or “Group”.".into());
    }
    let mut plan = Plan::default();
    let (mut done, mut unknown, mut nameless) = (HashSet::new(), Vec::new(), 0);
    for row in rows {
        let wanted = cell(row, columns.pc);
        let pc = match known.get(&wanted.to_lowercase()).map(Vec::as_slice) {
            _ if wanted.is_empty() => {
                nameless += 1;
                continue;
            }
            None => {
                unknown.push(wanted);
                continue;
            }
            Some([pc]) => *pc,
            Some(several) => {
                let count = several.len();
                plan.left_out.push(format!("{count} PCs are called {wanted}."));
                continue;
            }
        };
        if !done.insert(pc.key) {
            plan.left_out.push(format!("{} is there twice. The first line counts.", pc.name));
            continue;
        }
        let parts: Vec<String> = columns.name.iter().map(|column| cell(row, *column)).collect();
        let name = one_line(&parts.join(" "));
        let group = columns.group.map(|column| parse_group(&one_line(&cell(row, column))));
        // An empty cell changes nothing.
        let now = pc.label().to_owned();
        let change = Change {
            pc: pc.key,
            own_name: pc.name.clone(),
            name: (now.clone(), if name.is_empty() { now } else { name }),
            group: (
                pc.group.clone(),
                group.filter(|group| !group.is_empty()).unwrap_or_else(|| pc.group.clone()),
            ),
        };
        if change.name.0 == change.name.1 && change.group.0 == change.group.1 {
            plan.same += 1;
        } else {
            plan.changes.push(change);
        }
    }
    if nameless > 0 {
        let lines =
            if nameless == 1 { "1 line doesn't" } else { &format!("{nameless} lines don't") };
        plan.left_out.push(format!("{lines} say which PC is meant."));
    }
    if !unknown.is_empty() {
        plan.left_out.push(unknown_in_words(&unknown));
    }
    Ok(plan)
}

/// A few of them by name, the rest as a number.
fn unknown_in_words(names: &[String]) -> String {
    const MOST: usize = 5;
    match names {
        [one] => format!("{one} isn't one of your PCs."),
        few if few.len() <= MOST => {
            let (last, rest) = few.split_last().expect("there are at least two");
            format!("{} and {last} aren't among your PCs.", rest.join(", "))
        }
        many => {
            let (some, rest) = many.split_at(MOST);
            format!("{} and {} others aren't among your PCs.", some.join(", "), rest.len())
        }
    }
}

fn one_line(text: &str) -> String {
    let words: Vec<&str> = text
        .split(|letter: char| letter.is_whitespace() || letter.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    words.join(" ").chars().take(LONGEST_NAME).collect()
}

/// The same kind of list, with everyone in it.
fn roster(pcs: &[KnownPc]) -> Table {
    let text = |text: &str| Cell::Text(text.to_owned());
    let mut rows: Vec<Vec<Cell>> = pcs
        .iter()
        .map(|pc| vec![text(&pc.name), text(pc.label()), text(&pc.group.join(" / "))])
        .collect();
    rows.sort_by_cached_key(|row| match &row[0] {
        Cell::Text(name) => name.to_lowercase(),
        _ => String::new(),
    });
    let column = |title| Column { title, width: Width::Name };
    Table { columns: vec![column("PC"), column("Name"), column("Group")], rows, measure: 0 }
}

impl Plan {
    fn in_words(&self) -> String {
        match (self.changes.len(), self.same) {
            (0, 0) => "Nothing in this list fits your PCs.".into(),
            (0, _) => "Your PCs have these names and groups already.".into(),
            (1, 0) => "1 PC changes.".into(),
            (count, 0) => format!("{count} PCs change."),
            (1, 1) => "1 PC changes. 1 stays as it is.".into(),
            (1, same) => format!("1 PC changes. {same} stay as they are."),
            (count, 1) => format!("{count} PCs change. 1 stays as it is."),
            (count, same) => format!("{count} PCs change. {same} stay as they are."),
        }
    }
}

impl App {
    pub(crate) fn connect_roster(self: &std::rc::Rc<Self>) {
        on!(self, on_ask_for_names() => |app| app.ask_for_names());
        on!(self, on_use_names() => |app| app.use_names());
        on!(self, on_save_names() => |app| app.save_names());
    }

    /// Asks for a list and shows what it would change.
    fn ask_for_names(&self) {
        let mailbox = self.mailbox.clone();
        let done = move |paths: Vec<PathBuf>| {
            let Some(path) = paths.into_iter().next() else { return };
            let text = read_text(&path);
            mailbox.post(move |app| {
                let name = path.file_name().unwrap_or(path.as_os_str());
                app.show_names(&name.to_string_lossy(), text);
            });
        };
        (self.around.ask_which)(Wanted::Names, Box::new(done));
    }

    fn show_names(&self, file: &str, text: Result<String, String>) {
        let window = &self.window;
        let plan = match text {
            Ok(text) => plan(&text, &self.console.settings().pcs),
            Err(reason) => Err(format!("The file can't be read: {reason}.")),
        };
        let (plan, problem) = match plan {
            Ok(plan) => (plan, String::new()),
            Err(problem) => (Plan::default(), problem),
        };
        let rows = plan.changes.iter().map(|change| NameRow {
            pc: change.own_name.as_str().into(),
            name: change.name.1.as_str().into(),
            old_name: match change.name.0 == change.name.1 {
                true => "".into(),
                false => change.name.0.as_str().into(),
            },
            group: change.group.1.join(" / ").into(),
            old_group: match change.group.0.as_slice() {
                group if group == change.group.1 => "".into(),
                [] => "no group".into(),
                group => group.join(" / ").into(),
            },
        });
        window.set_names(list(rows.collect()));
        window.set_names_file(file.into());
        window.set_names_words(if problem.is_empty() { plan.in_words().into() } else { "".into() });
        window.set_names_left_out(plan.left_out.join("\n").into());
        self.names.replace(plan);
        window.invoke_open(SheetKind::Names);
        window.set_problem(problem.into());
    }

    fn use_names(&self) {
        let changes = self.names.take().changes;
        let count = changes.len();
        let mut changes: HashMap<PublicKey, Change> =
            changes.into_iter().map(|change| (change.pc, change)).collect();
        self.change_settings(|settings| {
            for pc in &mut settings.pcs {
                if let Some(Change { name: (_, name), group: (_, group), .. }) =
                    changes.remove(&pc.key)
                {
                    pc.nickname = (name != pc.name).then_some(name);
                    pc.group = group;
                }
            }
        });
        self.sync_room();
        self.toast(&match count {
            1 => "1 PC changed".to_owned(),
            count => format!("{count} PCs changed"),
        });
    }

    fn save_names(&self) {
        let bytes = to_csv(&roster(&self.console.settings().pcs), &TimeZone::UTC);
        let mailbox = self.mailbox.clone();
        let done = move |path: Option<PathBuf>| {
            let Some(path) = path else { return };
            let saved = std::fs::write(&path, bytes);
            mailbox.post(move |app| {
                app.toast(&match saved {
                    Ok(()) => format!("Saved {}", path.display()),
                    Err(error) => format!("The list wasn't saved: {error}"),
                });
            });
        };
        (self.around.ask_where)(NewFile::Names, "Names and groups.csv".into(), Box::new(done));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcs() -> Vec<KnownPc> {
        let pc = |number: u8, nickname: Option<&str>, group: &str| KnownPc {
            key: PublicKey([number; 32]),
            name: format!("LAB-{number:02}"),
            nickname: nickname.map(str::to_owned),
            address: None,
            group: parse_group(group),
            place: None,
            cards: Vec::new(),
            server: None,
        };
        vec![pc(1, Some("Amira Khan"), "Year 8 / Set 2"), pc(2, None, ""), pc(3, None, "Year 8")]
    }

    /// Who gets which name and group.
    fn new(plan: &Plan) -> Vec<(&str, &str, String)> {
        let new = |change: &Change| change.group.1.join(" / ");
        plan.changes.iter().map(|it| (it.own_name.as_str(), it.name.1.as_str(), new(it))).collect()
    }

    #[test]
    fn a_list_names_pcs_in_whatever_order_it_has() {
        let text = "Class;Computer;Student;Phone\n\
                    Year 9/Set 1;lab-02;Ben  Otieno;123\n\
                    ;LAB-01;Amira Khan;\n\
                    Year 8;LAB-03;;\n";
        let plan = plan(text, &pcs()).unwrap();
        assert_eq!(new(&plan), [("LAB-02", "Ben Otieno", "Year 9 / Set 1".to_owned())]);
        // An empty cell changes nothing.
        assert_eq!((plan.same, plan.left_out.len()), (2, 0));
        assert_eq!(plan.in_words(), "1 PC changes. 2 stay as they are.");
    }

    #[test]
    fn first_and_last_names_are_put_together() {
        let plan = plan("Surname,Forename,PC\nOtieno,Ben,LAB-02\n,Chloé,LAB-03", &pcs()).unwrap();
        let wanted =
            [("LAB-02", "Ben Otieno", String::new()), ("LAB-03", "Chloé", "Year 8".into())];
        assert_eq!(new(&plan), wanted);
    }

    #[test]
    fn a_list_without_titles_needs_the_usual_order() {
        let sorted = plan("LAB-02,Ben,Year 8\nLAB-09,Zoe", &pcs()).unwrap();
        assert_eq!(new(&sorted), [("LAB-02", "Ben", "Year 8".to_owned())]);
        assert_eq!(sorted.left_out, ["LAB-09 isn't one of your PCs."]);
        for strange in ["", "Ben,LAB-02", "First,Second\n1,2"] {
            assert!(plan(strange, &pcs()).unwrap_err().contains("a column called"), "{strange}");
        }
        assert!(plan("PC,Phone\nLAB-02,1", &pcs()).unwrap_err().contains("none called"));
    }

    #[test]
    fn lines_that_fit_nothing_are_left_out_with_a_reason() {
        let mut pcs = pcs();
        pcs.push(KnownPc { key: PublicKey([9; 32]), name: "lab-03".into(), ..pcs[2].clone() });
        let text = "PC,Name\nLAB-02,Ben\nLAB-02,Zoe\nLAB-03,Ann\n,Nobody\nA,a\nB,b\nC,c";
        let few = plan(text, &pcs).unwrap();
        assert_eq!(new(&few), [("LAB-02", "Ben", String::new())]);
        let reasons = [
            "LAB-02 is there twice. The first line counts.",
            "2 PCs are called LAB-03.",
            "1 line doesn't say which PC is meant.",
            "A, B and C aren't among your PCs.",
        ];
        assert_eq!(few.left_out, reasons);
        let many: String = (10..20).map(|number| format!("X{number},x\n")).collect();
        let many = plan(&format!("PC,Name\n{many}"), &pcs).unwrap();
        assert_eq!(many.left_out, ["X10, X11, X12, X13, X14 and 5 others aren't among your PCs."]);
        assert_eq!(many.in_words(), "Nothing in this list fits your PCs.");
    }

    #[test]
    fn a_saved_list_changes_nothing_when_it_comes_back() {
        let mut pcs = pcs();
        pcs[1].nickname = Some("=Ben, \"the\" 2nd".into());
        let saved = String::from_utf8(to_csv(&roster(&pcs), &TimeZone::UTC)).unwrap();
        assert!(saved.contains("LAB-01,Amira Khan,Year 8 / Set 2\r\n"), "{saved}");
        let again = plan(&saved, &pcs).unwrap();
        assert_eq!((again.changes.len(), again.same, again.left_out.len()), (0, 3, 0));
        // Names that a PC has of its own are nothing special.
        pcs[0].nickname = None;
        let back = plan("PC,Name\nLAB-01,LAB-01", &pcs).unwrap();
        assert_eq!(back.same, 1);
    }
}
