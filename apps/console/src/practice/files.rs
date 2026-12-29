//! The files on a made-up PC: what its student has done so far, and whatever a
//! teacher sends.
//!
//! They are real files, so that everything works as it would in a classroom, but in
//! a folder that goes away together with the class.

use std::{
    cell::{Cell, RefCell},
    fmt::Write,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, mpsc},
    time::{Duration, Instant, SystemTime},
};

use rw_proto::files::{Folder, Location, amount};
use rw_student::{Disk, SPARE_ROOM, SimulatedDisk};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel, Weak};

use super::{
    CLASS,
    screens::{Job, Work, petal},
    texts::{CODE, ESSAYS, NOTES, QUIZ, RAINFALL, SCORES, TIPS},
};
use crate::ui::{FileRow, PracticeScreen, Program, Sight};

/// This much stays free on the teacher's own drive, whatever the class gets.
const RESERVE: u64 = 3 << 30;
/// No made-up PC has more room than this.
const MOST_ROOM: u64 = 1 << 30;
/// How much of a text fits on its page.
const PAGE: u64 = 4_000;
/// Bigger pictures would hold up the whole class.
const LARGEST_PICTURE: u64 = 12 << 20;
/// How soon a folder shows what has arrived in it.
const LOOK_AGAIN: Duration = Duration::from_secs(1);
/// The colours that a landscape is painted with, as on the screen.
const PALETTE: [&str; 7] =
    ["#c0392b", "#d98324", "#e8c33b", "#3f8f5b", "#2f6fb0", "#7a4a93", "#ffffff"];

/// A made-up student's folders. They come into being when someone first needs them.
pub struct OwnFiles {
    seat: usize,
    work: Work,
    jobs: mpsc::Sender<Job>,
    disk: OnceLock<SimulatedDisk>,
}

impl OwnFiles {
    pub fn new(seat: usize, work: Work, jobs: mpsc::Sender<Job>) -> Self {
        Self { seat, work, jobs, disk: OnceLock::new() }
    }

    /// The folder that has all the others in it.
    pub fn home(&self) -> PathBuf {
        self.disk().home().to_owned()
    }

    fn disk(&self) -> &SimulatedDisk {
        self.disk.get_or_init(|| {
            let disk = SimulatedDisk::new();
            if let Err(error) = fill(&disk, self.seat, &self.work) {
                tracing::warn!(%error, "a made-up student has lost some files");
            }
            disk
        })
    }
}

impl Disk for OwnFiles {
    fn folder(&self, folder: &Folder) -> Result<PathBuf, String> {
        self.disk().folder(folder)
    }

    fn incoming(&self) -> Result<PathBuf, String> {
        self.disk().incoming()
    }

    fn room(&self, folder: &Path) -> Result<u64, String> {
        let free = rw_win::files::room(folder).map_err(|error| error.to_string())?;
        Ok(room_for_each(free))
    }

    fn settle_in(&self, file: &Path) {
        self.disk().settle_in(file);
    }

    fn recycle(&self, files: &[PathBuf]) -> Vec<Result<(), String>> {
        self.disk().recycle(files)
    }

    fn open(&self, what: &Path) -> Result<(), String> {
        // Nobody looks any more while the class is leaving.
        let _ = self.jobs.send(Job::LookAt(self.seat, what.to_owned()));
        Ok(())
    }
}

/// What each PC may take if this much is really free.
fn room_for_each(free: u64) -> u64 {
    let share = free.saturating_sub(RESERVE) / CLASS.len() as u64;
    SPARE_ROOM + share.min(MOST_ROOM)
}

fn documents(below: &str) -> Location {
    Location { folder: Folder::Documents, below: below.into() }
}

/// What matches the program that this student has in front of them.
fn fill(disk: &SimulatedDisk, seat: usize, work: &Work) -> io::Result<()> {
    let put = |name: &str, text: &str| disk.put(&documents(""), name, text);
    match work.program {
        // Who hasn't begun anything hasn't done any homework either.
        Program::Desktop | Program::Files => return Ok(()),
        Program::Game => {
            let downloads = Location { folder: Folder::Downloads, below: String::new() };
            disk.put(&downloads, "Star Hopper tips.txt", TIPS)?;
            return put("High scores.txt", SCORES).map(drop);
        }
        Program::Writer => {
            let essay = &ESSAYS[work.number % ESSAYS.len()];
            let text = format!("{}\n\n{}\n", essay.title, begun(essay.text, work.done));
            put(&format!("{}.txt", essay.title), &text)?;
        }
        Program::Browser => {
            let (name, notes) = NOTES[work.number % NOTES.len()];
            put(name, notes)?;
        }
        Program::Tables => {
            let months = (work.done * RAINFALL.len() as f32) as usize;
            let mut table = String::from("Month,Rain (mm),Rainy days\n");
            for (month, rain, days) in &RAINFALL[..months] {
                let _ = writeln!(table, "{month},{rain},{days}");
            }
            put("Rainfall.csv", &table)?;
        }
        Program::Graphs => {
            let mut table = String::from("x,y\n");
            for x in -5..=5 {
                let _ = writeln!(table, "{x},{:.2}", work.done * (x * x) as f32 - 3.0);
            }
            put("Graph of the day.csv", &table)?;
        }
        Program::Draw => {
            let pictures = Location { folder: Folder::Pictures, below: String::new() };
            disk.put(&pictures, "Landscape.svg", landscape(seat, work.done))?;
        }
        Program::Code => {
            put("rain_gauge.py", begun(CODE, work.done))?;
        }
    }
    let quiz = disk.put(&documents("Homework"), "Water quiz.txt", quiz(seat, work.name))?;
    // Done yesterday, by some much later than by others.
    let ago = Duration::from_secs(14 * 3600 + seat as u64 * 17 * 60);
    let file = File::options().write(true).open(quiz)?;
    file.set_modified(SystemTime::now() - ago)
}

/// The first part of a text, up to the end of a word.
pub fn begun(text: &str, done: f32) -> &str {
    let wanted = (text.len() as f32 * done) as usize;
    let starts = text.char_indices().map(|(at, _)| at).filter(|at| *at <= wanted);
    let end = starts.rev().find(|at| text[..*at].ends_with([' ', '\n'])).unwrap_or(0);
    &text[..end]
}

/// Homework that everyone got, with answers of their own.
fn quiz(seat: usize, name: &str) -> String {
    let mut text = format!("Water quiz\n\nName: {name}\n");
    for (number, (question, answers)) in QUIZ.iter().enumerate() {
        let answer = answers[(seat * 5 + number * 7 + seat / 3) % answers.len()];
        let _ = write!(text, "\n{}. {question}\n{answer}\n", number + 1);
    }
    text
}

/// The same picture as on the screen, for any browser.
fn landscape(seat: usize, done: f32) -> String {
    let mut picture = String::from(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1140" height="664" viewBox="0 0 1140 664">
<rect width="1140" height="664" fill="#bfe3f5"/>
<circle cx="945" cy="125" r="65" fill="#f7d154"/>
<rect x="180" y="96" width="190" height="58" rx="29" fill="#ffffff"/>
<rect x="230" y="66" width="100" height="70" rx="35" fill="#ffffff"/>
<circle cx="310" cy="850" r="430" fill="#6fae62"/>
<circle cx="980" cy="970" r="500" fill="#4f9152"/>
<rect x="330" y="330" width="180" height="160" fill="#d9775a"/>
<rect x="310" y="296" width="220" height="40" rx="6" fill="#8c3b2a"/>
<rect x="398" y="408" width="46" height="82" fill="#6b3a2a"/>
<rect x="350" y="360" width="36" height="36" fill="#fdf3c8"/>
"##,
    );
    for dot in (0..petals(done)).map(|index| petal(seat, index)) {
        let (x, y) = (dot.x * 1140.0, dot.y * 664.0);
        let colour = PALETTE[dot.tint as usize % PALETTE.len()];
        let _ = writeln!(picture, r#"<circle cx="{x:.0}" cy="{y:.0}" r="9" fill="{colour}"/>"#);
    }
    picture.push_str("</svg>\n");
    picture
}

/// How many petals somebody has painted who is this far.
pub fn petals(done: f32) -> usize {
    (done * 120.0) as usize
}

/// What can be seen of a file on a made-up screen.
enum Seen {
    Text(String),
    Picture(Image),
    Nothing,
}

fn look(file: &Path) -> Seen {
    let ending = file.extension().map(|ending| ending.to_string_lossy().to_lowercase());
    let seen = match ending.as_deref() {
        Some("txt" | "md" | "csv" | "py" | "html" | "css" | "js" | "json" | "xml" | "log") => {
            read(file).ok().map(Seen::Text)
        }
        Some("png" | "jpg" | "jpeg" | "svg") => picture(file).map(Seen::Picture),
        _ => None,
    };
    seen.unwrap_or(Seen::Nothing)
}

fn read(file: &Path) -> io::Result<String> {
    let mut bytes = Vec::new();
    File::open(file)?.take(PAGE).read_to_end(&mut bytes)?;
    Ok(in_letters(&bytes).replace("\r\n", "\n"))
}

/// Whatever program a text comes from. Its end may be missing.
fn in_letters(bytes: &[u8]) -> String {
    if let Some(wide) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> =
            wide.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
        return String::from_utf16_lossy(&units);
    }
    let bytes = bytes.strip_prefix("\u{FEFF}".as_bytes()).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(error) if error.error_len().is_none() => {
            String::from_utf8_lossy(&bytes[..error.valid_up_to()]).into_owned()
        }
        // From before everyone agreed on UTF-8.
        Err(_) => bytes.iter().map(|byte| char::from(*byte)).collect(),
    }
}

fn picture(file: &Path) -> Option<Image> {
    type Known = (PathBuf, u64, SystemTime, Image);
    thread_local! {
        // The whole class often gets the same one, and one thread draws them all.
        static LAST: RefCell<Option<Known>> = const { RefCell::new(None) };
    }
    let facts = file.metadata().ok()?;
    let (name, size, modified) = (file.file_name()?, facts.len(), facts.modified().ok()?);
    if size > LARGEST_PICTURE {
        return None;
    }
    LAST.with_borrow_mut(|last| {
        if let Some((known, its_size, its_time, image)) = last
            && (known.as_os_str(), *its_size, *its_time) == (name, size, modified)
        {
            return Some(image.clone());
        }
        let image = Image::load_from_path(file).ok()?;
        *last = Some((name.into(), size, modified, image.clone()));
        Some(image)
    })
}

/// The Files program: a folder, or a file in it.
pub struct FileWindow {
    screen: Weak<PracticeScreen>,
    files: Arc<OwnFiles>,
    /// Empty before anyone has looked at anything.
    at: RefCell<PathBuf>,
    looked: Cell<Instant>,
}

impl FileWindow {
    pub fn new(screen: &PracticeScreen, files: Arc<OwnFiles>) -> Self {
        let looked = Cell::new(Instant::now());
        Self { screen: screen.as_weak(), files, at: RefCell::default(), looked }
    }

    /// When someone opens the program without saying what they want to see.
    pub fn open(&self) {
        let at = self.at.borrow().clone();
        if at.as_os_str().is_empty() || !at.exists() {
            self.look_at(&self.files.disk().path(&documents("")));
        } else {
            self.look_at(&at);
        }
    }

    pub fn look_at(&self, what: &Path) {
        let Some(screen) = self.screen.upgrade() else { return };
        what.clone_into(&mut self.at.borrow_mut());
        let place = what.strip_prefix(self.files.disk().home()).unwrap_or(what);
        screen.set_file_place(place.display().to_string().into());
        let name = what.file_name().unwrap_or_default();
        screen.set_file_name(name.to_string_lossy().as_ref().into());
        screen.set_file_has_parent(place.components().count() > 1);
        self.looked.set(Instant::now());
        let sight = if what.is_dir() {
            screen.set_file_rows(ModelRc::new(VecModel::from(rows(what))));
            Sight::Folder
        } else {
            match look(what) {
                Seen::Text(text) => {
                    screen.set_file_text(text.into());
                    Sight::Text
                }
                Seen::Picture(image) => {
                    screen.set_file_picture(image);
                    Sight::Picture
                }
                Seen::Nothing => Sight::Nothing,
            }
        };
        screen.set_file_sight(sight);
    }

    /// Opens what is in one of the rows.
    pub fn look_into(&self, row: usize) {
        let Some(screen) = self.screen.upgrade() else { return };
        if let Some(row) = screen.get_file_rows().row_data(row) {
            let what = self.at.borrow().join(row.name.as_str());
            self.look_at(&what);
        }
    }

    pub fn go_up(&self) {
        let parent = self.at.borrow().parent().map(Path::to_owned);
        if let Some(parent) = parent
            && parent != self.files.disk().home()
        {
            self.look_at(&parent);
        }
    }

    /// Files come and go while somebody has the folder open.
    pub fn go_on(&self, now: Instant) {
        if now.saturating_duration_since(self.looked.get()) < LOOK_AGAIN {
            return;
        }
        self.looked.set(now);
        let Some(screen) = self.screen.upgrade() else { return };
        if screen.get_file_sight() == Sight::Folder {
            let rows = rows(&self.at.borrow());
            if !screen.get_file_rows().iter().eq(rows.iter().cloned()) {
                screen.set_file_rows(ModelRc::new(VecModel::from(rows)));
            }
        }
    }
}

/// What is in a folder, with other folders first.
fn rows(folder: &Path) -> Vec<FileRow> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut entries: Vec<_> = entries
        .filter_map(|entry| Some((entry.metadata().ok()?, entry.file_name())))
        .map(|(facts, name)| (facts.is_file(), name.to_string_lossy().into_owned(), facts.len()))
        .collect();
    entries.sort_by_key(|(is_file, name, _)| (*is_file, name.to_lowercase()));
    entries
        .into_iter()
        .map(|(is_file, name, size)| FileRow {
            name: name.into(),
            size: if is_file { amount(size).into() } else { "".into() },
            is_folder: !is_file,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use rw_student::Platform;
    use rw_ui::offscreen::Stage;

    use super::{
        super::{
            pc::PracticePc,
            screens::{
                Screens,
                tests::{eventually, working},
            },
        },
        *,
    };

    fn files_of(seat: usize, program: Program) -> OwnFiles {
        // Nobody has to look at anything.
        OwnFiles::new(seat, working(program), mpsc::channel().0)
    }

    #[test]
    fn everyone_has_the_files_that_go_with_their_work() {
        for (program, folder, name) in [
            (Program::Writer, Folder::Documents, "The water cycle.txt"),
            (Program::Browser, Folder::Documents, "Notes on rivers.txt"),
            (Program::Tables, Folder::Documents, "Rainfall.csv"),
            (Program::Graphs, Folder::Documents, "Graph of the day.csv"),
            (Program::Draw, Folder::Pictures, "Landscape.svg"),
            (Program::Code, Folder::Documents, "rain_gauge.py"),
        ] {
            let files = files_of(3, program);
            let own = files.folder(&folder).unwrap().join(name);
            assert!(fs::metadata(own).unwrap().len() > 40, "{name}");
            let quiz = files.disk().path(&documents("Homework")).join("Water quiz.txt");
            assert!(fs::read_to_string(&quiz).unwrap().contains("Name: Amira Khan"), "{name}");
            let age = quiz.metadata().unwrap().modified().unwrap().elapsed().unwrap();
            assert!(age > Duration::from_secs(12 * 3600));
        }
        let files = files_of(0, Program::Desktop);
        assert_eq!(files.disk().list(&documents("")), [""; 0]);
        let files = files_of(0, Program::Game);
        assert_eq!(files.disk().list(&documents("")), ["High scores.txt"]);
        // Not everyone knows the same.
        assert_ne!(quiz(0, "A"), quiz(1, "A"));
    }

    #[test]
    fn a_class_never_fills_the_teachers_drive() {
        let usable = |free| room_for_each(free) - SPARE_ROOM;
        assert_eq!(usable(0), 0);
        assert_eq!(usable(RESERVE), 0);
        assert_eq!(usable(RESERVE + 24 * 1000), 1000);
        assert_eq!(usable(2 << 40), MOST_ROOM);
    }

    #[test]
    fn texts_from_any_program_can_be_read() {
        assert_eq!(in_letters("Größe".as_bytes()), "Größe");
        assert_eq!(in_letters("\u{FEFF}Größe".as_bytes()), "Größe");
        // The page ends in the middle of a letter.
        assert_eq!(in_letters(&"Größe".as_bytes()[..3]), "Gr");
        assert_eq!(in_letters(b"Gr\xF6\xDFe"), "Größe");
        let wide = "\u{FEFF}Größe".encode_utf16().flat_map(u16::to_le_bytes);
        assert_eq!(in_letters(&wide.collect::<Vec<u8>>()), "Größe");
    }

    #[test]
    fn files_shows_folders_texts_and_pictures() {
        let _stage = Stage::set_up().unwrap();
        let screen = PracticeScreen::new().unwrap();
        let window = FileWindow::new(&screen, Arc::new(files_of(0, Program::Draw)));
        let names = || -> Vec<String> {
            screen.get_file_rows().iter().map(|row| row.name.into()).collect()
        };
        window.open();
        assert_eq!(
            (screen.get_file_place().as_str(), names()),
            ("Documents", vec!["Homework".into()])
        );
        assert!(!screen.get_file_has_parent());
        window.go_up();
        assert_eq!(screen.get_file_place(), "Documents", "there is nothing above it");

        window.look_into(0);
        assert_eq!(screen.get_file_place(), r"Documents\Homework");
        window.look_into(0);
        assert_eq!(
            (screen.get_file_name().as_str(), screen.get_file_sight()),
            ("Water quiz.txt", Sight::Text)
        );
        assert!(screen.get_file_text().starts_with("Water quiz\n\nName: Amira Khan"));
        window.go_up();
        assert_eq!(screen.get_file_sight(), Sight::Folder);

        // Something arrives in the folder.
        let disk = window.files.disk();
        disk.put(&documents("Homework"), "Plan.pdf", "%PDF").unwrap();
        window.go_on(Instant::now());
        assert_eq!(names(), ["Water quiz.txt"], "it doesn't look all the time");
        window.go_on(Instant::now() + LOOK_AGAIN);
        assert_eq!(names(), ["Plan.pdf", "Water quiz.txt"]);
        window.look_into(0);
        assert_eq!(screen.get_file_sight(), Sight::Nothing);

        let pictures = Location { folder: Folder::Pictures, below: String::new() };
        window.look_at(&disk.path(&pictures).join("Landscape.svg"));
        assert_eq!(screen.get_file_sight(), Sight::Picture);
        assert_eq!(screen.get_file_picture().size().width, 1140);
    }

    #[test]
    fn what_a_teacher_opens_is_in_front_until_they_go_back_to_work() {
        // Slow enough to be seen on a busy PC as well.
        let screens = Screens::start(vec![working(Program::Writer)], 8).unwrap();
        let (pc, _) = PracticePc::new(&screens, 0);
        let disk = pc.disk();
        let plan = disk.folder(&Folder::Documents).unwrap().join("Plan.txt");
        fs::write(&plan, "Day 1: rain").unwrap();
        assert_eq!(pc.status().active_app.as_deref(), Some("Writer"));
        disk.open(&plan).unwrap();
        let front = |name: &'static str| {
            eventually(name, || pc.status().active_app.as_deref() == Some(name));
        };
        front("Files");
        front("Writer");
    }
}
