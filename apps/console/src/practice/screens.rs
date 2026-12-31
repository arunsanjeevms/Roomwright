//! One thread that draws every made-up PC and lives its student's life: they
//! write, scroll and draw, read messages and answer questions.

use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU8, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::Context;
use jiff::{Timestamp, tz::TimeZone};
use roomwright_student::{OnlyDrawn, SceneInbox, StudentWindows, View};
use rw_media::Frame;
use rw_proto::{
    InputEvent, LetterKind, MessageId, Modifiers, PointerButton, Power, PowerAction, Reply,
    RunCommand, ScreenState, StreamId, StudentStatus,
};
use rw_student::{
    CameraStage, Deed, DeskHandle, InFront, News, OpenPage, OpenProgram, ProcessCost, Scene,
    VoiceStage,
};
use rw_ui::{
    hands,
    offscreen::{Canvas, Stage},
};
use slint::{
    ComponentHandle, LogicalPosition, Model, ModelRc, PlatformError, SharedString, VecModel,
    platform::{Key, PointerEventButton, WindowEvent},
};

use super::{
    files::{OwnFiles, begun, petals},
    pc::monitor,
    programs::{self, PAGES, Programs},
    share::ClassShare,
    texts::{CODE, ESSAYS, REMARKS},
    voice::Attention,
};
use crate::ui::{Dot, PracticeCaption, PracticeScreen, Program, Unsaved};

/// Made-up monitors have the shape of a desk on the board.
pub const SIZE: (u32, u32) = (1280, 800);
const FULL: (f32, f32) = (SIZE.0 as f32, SIZE.1 as f32);
const TASKBAR: f32 = 48.0;
const TICK: Duration = Duration::from_millis(100);
const LETTER_WIDTH: f32 = 480.0;
const SHARED_SIZE: (f32, f32) = (960.0, 640.0);
const CAPTION: f32 = 32.0;
const CLOSE_BUTTON: f32 = 46.0;
const NOTES_WIDTH: f32 = 380.0;
/// Between the notes and the edge of the screen.
const NOTES_MARGIN: f32 = 12.0;
/// A call, or a wish to see the student.
const ASKING_WIDTH: f32 = 400.0;
/// How far below the banner a call begins.
const CALL_TOP: f32 = 48.0;
/// Who has the sound switched off.
pub const SILENT: usize = 18;
const MONTHS: i32 = 12;
const MOST_DOTS: usize = 400;

/// What someone in the class is doing when the lesson begins.
#[derive(Clone, Copy)]
pub struct Work {
    pub name: &'static str,
    pub program: Program,
    /// Which essay or page it is.
    pub number: usize,
    /// How much of it is done, from 0 to 1.
    pub done: f32,
    /// Hasn't touched the PC for a while, and won't.
    pub idle: bool,
}

pub enum Job {
    /// Whose desk hears what this student does.
    Meet(usize, DeskHandle),
    Show(usize, Box<Scene>),
    /// The shared screen looks different.
    View,
    Input(usize, InputEvent),
    Press(usize, Modifiers, u16),
    Run {
        seat: usize,
        command: RunCommand,
        reply: mpsc::SyncSender<Result<Reply, String>>,
    },
    /// Shows a file or folder.
    LookAt(usize, PathBuf),
    /// How loud it may be at most.
    Limit(usize, Option<u8>),
    Tell(usize, News),
    /// What is open, for those who watch over the rules.
    InUse(usize, mpsc::SyncSender<InUse>),
    /// Rules close a program, by its number.
    End {
        seat: usize,
        process: u32,
        force: bool,
    },
    /// Rules close a page, or put another in its place.
    Leave {
        seat: usize,
        page: OpenPage,
        instead: Option<String>,
    },
    /// Whether rules keep this PC off the internet.
    Offline(usize, bool),
    Switch(usize, Switched),
    /// A picture, unless it is still the one with this number.
    Picture {
        seat: usize,
        seen: u64,
        reply: mpsc::SyncSender<Option<(u64, Frame)>>,
    },
    Stop,
}

#[derive(Default)]
pub struct InUse {
    pub programs: Vec<OpenProgram>,
    /// The browser never has more than one.
    pub page: Option<OpenPage>,
    pub front: Option<InFront>,
    /// What everything that runs has cost so far, with or without a window.
    pub costs: Vec<ProcessCost>,
}

/// What has just happened to a PC's power.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switched {
    Off,
    /// Everything is still open when it wakes up.
    Asleep,
    On,
}

/// What a made-up PC tells about itself from any thread.
#[derive(Default)]
pub struct Facts {
    pub status: Mutex<StudentStatus>,
    pub copied: Mutex<String>,
    /// How loud the PC is, in percent.
    pub volume: AtomicU8,
    pub attention: Mutex<Attention>,
}

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Ends the thread when it is dropped.
pub struct Screens {
    pub jobs: mpsc::Sender<Job>,
    pub facts: Vec<Arc<Facts>>,
    pub files: Vec<Arc<OwnFiles>>,
    pub share: Arc<ClassShare>,
}

impl Screens {
    /// `haste` divides the time the students take to read and answer, for tests.
    pub fn start(class: Vec<Work>, haste: u32) -> anyhow::Result<Self> {
        let (jobs, inbox) = mpsc::channel();
        let facts: Vec<Arc<Facts>> = class.iter().map(|_| Arc::default()).collect();
        let files = class.iter().enumerate();
        let files = files.map(|(seat, work)| OwnFiles::new(seat, *work, jobs.clone()));
        let files: Vec<_> = files.map(Arc::new).collect();
        let (ready, started) = mpsc::channel();
        let share = Arc::<ClassShare>::default();
        let own = facts.clone().into_iter().zip(files.clone());
        let own_share = Arc::clone(&share);
        thread::Builder::new()
            .name("rw-practice".into())
            .spawn(move || {
                let class = Stage::set_up().and_then(|stage| {
                    let students = class.iter().zip(own).enumerate();
                    let students = students.map(|(seat, (work, (facts, files)))| {
                        Student::new(seat, *work, facts, files, haste.max(1))
                    });
                    Ok(Class {
                        students: students.collect::<Result<_, _>>()?,
                        canvas: Canvas::new(SIZE.0, SIZE.1),
                        caption: PracticeCaption::new()?,
                        zone: TimeZone::system(),
                        share: own_share,
                        view: None,
                        stage,
                    })
                });
                match class {
                    Ok(class) => {
                        let _ = ready.send(Ok(()));
                        class.live(&inbox);
                    }
                    Err(error) => drop(ready.send(Err(error.to_string()))),
                }
            })
            .context("starting the made-up screens")?;
        match started.recv() {
            Ok(Ok(())) => Ok(Self { jobs, facts, files, share }),
            Ok(Err(problem)) => anyhow::bail!("the made-up screens can't be drawn: {problem}"),
            Err(_) => anyhow::bail!("the made-up screens ended at once"),
        }
    }

    pub fn meet(&self, seat: usize, desk: DeskHandle) {
        let _ = self.jobs.send(Job::Meet(seat, desk));
    }

    #[cfg(test)]
    pub fn picture(&self, seat: usize) -> Option<Frame> {
        let (reply, answer) = mpsc::sync_channel(1);
        self.jobs.send(Job::Picture { seat, seen: 0, reply }).ok()?;
        answer.recv().ok()?.map(|(_, frame)| frame)
    }
}

impl Drop for Screens {
    fn drop(&mut self) {
        let _ = self.jobs.send(Job::Stop);
    }
}

struct Class {
    stage: Stage,
    students: Vec<Student>,
    canvas: Canvas,
    caption: PracticeCaption,
    zone: TimeZone,
    share: Arc<ClassShare>,
    /// What the shared screen looks like.
    view: Option<(StreamId, View)>,
}

impl Class {
    fn live(mut self, jobs: &mpsc::Receiver<Job>) {
        let mut last = Instant::now();
        let mut next_tick = last;
        loop {
            let wait = next_tick.saturating_duration_since(Instant::now());
            let job = match jobs.recv_timeout(wait) {
                Ok(Job::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Ok(job) => Some(job),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
            };
            let time = last.elapsed();
            last += time;
            self.stage.skip(time);
            if let Some(job) = job {
                self.take(job);
            }
            let now = Instant::now();
            if now >= next_tick {
                next_tick = now + TICK;
                let time = Timestamp::now().to_zoned_datetime(self.zone.clone());
                let clock = SharedString::from(time.strftime("%H:%M").to_string());
                for student in &mut self.students {
                    student.screen.set_clock(clock.clone());
                    student.go_on(now);
                }
            }
        }
    }

    fn take(&mut self, job: Job) {
        match job {
            Job::Meet(seat, desk) => self.with(seat, |student| student.meet(desk)),
            Job::Show(seat, scene) => self.show(seat, *scene),
            Job::View => {
                self.view = self.share.take().or(self.view.take());
                if let Some((stream, view)) = &self.view {
                    self.students.iter_mut().for_each(|student| student.look(*stream, view));
                }
            }
            Job::Input(seat, event) => self.at_keyboard(seat, |student| student.input(event)),
            Job::Press(seat, modifiers, key) => {
                self.at_keyboard(seat, |student| student.press(modifiers, key));
            }
            Job::Run { seat, command, reply } => {
                let run = |student: &mut Student| student.run(&command);
                let nobody = || Err("this PC doesn't exist".into());
                let result = self.students.get_mut(seat).map_or_else(nobody, run);
                let _ = reply.send(result);
            }
            Job::LookAt(seat, what) => self.with(seat, |student| {
                student.rest(false);
                student.programs.look_at(&what);
            }),
            Job::Limit(seat, loudest) => self.with(seat, |student| {
                student.sound.limit(loudest);
                student.show_volume();
            }),
            Job::Tell(seat, news) => self.with(seat, |student| student.hear(news)),
            Job::InUse(seat, reply) => {
                let in_use = self.students.get(seat).map(|student| InUse {
                    programs: student.programs.in_use(),
                    page: student.programs.page(),
                    front: student.programs.in_front(),
                    costs: student.programs.costs(),
                });
                let _ = reply.send(in_use.unwrap_or_default());
            }
            Job::End { seat, process, force } => self.with(seat, |student| {
                if let Some(program) = student.programs.end_copy(process, force) {
                    student.refuse(program);
                }
            }),
            Job::Leave { seat, page, instead } => {
                self.with(seat, |student| student.turn_away(&page, instead.as_deref()));
            }
            Job::Offline(seat, offline) => {
                self.with(seat, |student| student.screen.set_offline(offline));
            }
            Job::Switch(seat, how) => self.with(seat, |student| student.switched(how)),
            Job::Picture { seat, seen, reply } => drop(reply.send(self.picture(seat, seen))),
            Job::Stop => {}
        }
    }

    fn show(&mut self, seat: usize, scene: Scene) {
        let is_on = |class: &Self| class.students.iter().any(|one| one.scene.shared.is_some());
        let was_on = is_on(self);
        let Some(student) = self.students.get_mut(seat) else { return };
        student.show(scene);
        // The others may have seen it for a while.
        if let Some((stream, view)) = &self.view {
            student.look(*stream, view);
        }
        if was_on && !is_on(self) {
            self.view = None;
            self.share.end();
        }
    }

    fn with(&mut self, seat: usize, action: impl FnOnce(&mut Student)) {
        if let Some(student) = self.students.get_mut(seat) {
            action(student);
        }
    }

    /// Every made-up PC has a clipboard of its own.
    fn at_keyboard(&mut self, seat: usize, action: impl FnOnce(&mut Student)) {
        let Some(student) = self.students.get_mut(seat) else { return };
        let clipboard = self.stage.clipboard();
        let before = lock(&student.facts.copied).clone();
        clipboard.borrow_mut().clone_from(&before);
        action(student);
        // The teacher may have put something else there in the meantime.
        if *clipboard.borrow() != before {
            clipboard.borrow().clone_into(&mut lock(&student.facts.copied));
        }
    }

    fn picture(&mut self, seat: usize, seen: u64) -> Option<(u64, Frame)> {
        let student = self.students.get_mut(seat)?;
        if student.has_changed(&self.stage) {
            student.number += 1;
        }
        if student.number == seen {
            return None;
        }
        if let Err(error) = student.draw(&self.stage, &mut self.canvas, &self.caption) {
            tracing::error!(%error, "a made-up screen could not be drawn");
            return None;
        }
        let frame = Frame::new(SIZE.0, SIZE.1, self.canvas.to_bgra()).ok()?;
        Some((student.number, frame))
    }
}

/// How loud a made-up PC is.
struct Sound {
    volume: u8,
    /// How loud it may be, and how loud the student had it before.
    limit: Option<(u8, u8)>,
}

impl Sound {
    fn set(&mut self, volume: u8) {
        self.volume = match &mut self.limit {
            Some((loudest, before)) => {
                *before = volume;
                volume.min(*loudest)
            }
            None => volume,
        };
    }

    fn limit(&mut self, loudest: Option<u8>) {
        let before = self.limit.map_or(self.volume, |(_, before)| before);
        self.limit = loudest.map(|loudest| (loudest, before));
        self.volume = before.min(loudest.unwrap_or(before));
    }
}

/// A message or question that this student is reading.
struct Reading {
    id: MessageId,
    /// When they get around to it.
    due: Instant,
    has_answer: bool,
}

/// What rules make a student do in a moment.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Plan {
    Close(Program),
    /// Although it has been closed before.
    TryAgain(Program),
    /// To what they were doing before the rules came.
    GoBack,
}

/// The windows on a made-up screen, from back to front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spot {
    Program,
    Shared,
    Letter,
    /// Only the question. The student's own picture is left out of what others see of
    /// the screen.
    Camera,
    Call,
}

/// Where a window is, without its title bar.
#[derive(Clone, Copy)]
struct Place {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
}

impl Place {
    const WHOLE: Self = Self { left: 0.0, top: 0.0, width: FULL.0, height: FULL.1 };

    /// In the middle of what the taskbar leaves free, together with its title bar.
    fn centred(width: f32, height: f32) -> Self {
        let top = ((FULL.1 - TASKBAR - height + CAPTION) / 2.0).round();
        let left = ((FULL.0 - width) / 2.0).round();
        Self { left, top: top.max(CAPTION + 40.0), width, height }
    }

    /// Where something asks the student for an answer.
    fn below_banner(top: f32, height: f32) -> Self {
        let left = ((FULL.0 - ASKING_WIDTH) / 2.0).round();
        Self { left, top, width: ASKING_WIDTH, height: height.round() }
    }

    fn has_caption(&self) -> bool {
        self.top >= CAPTION
    }

    fn contains(&self, (x, y): (f32, f32)) -> bool {
        (self.left..self.left + self.width).contains(&x)
            && (self.top..self.top + self.height).contains(&y)
    }

    fn is_on_close_button(&self, (x, y): (f32, f32)) -> bool {
        let right = self.left + self.width;
        self.has_caption()
            && (right - CLOSE_BUTTON..right).contains(&x)
            && (self.top - CAPTION..self.top).contains(&y)
    }
}

struct Student {
    seat: usize,
    haste: u32,
    work: Work,
    screen: PracticeScreen,
    inbox: SceneInbox,
    windows: Rc<StudentWindows>,
    programs: Rc<Programs>,
    desk: Rc<RefCell<Option<DeskHandle>>>,
    facts: Arc<Facts>,
    sound: Sound,
    scene: Scene,
    dots: Rc<VecModel<Dot>>,
    began: Instant,
    /// Goes up whenever the screen looks different.
    number: u64,

    /// What is still to be written.
    rest: std::str::Chars<'static>,
    next: Instant,
    /// Where the page or the curve is moving to.
    target: f32,
    reading: Option<Reading>,
    /// The shared screen that this student has had enough of, and since when.
    bored: Option<(StreamId, Instant)>,
    /// When they answer a call that is ringing.
    ringing: Option<Instant>,
    /// When they answer a teacher who would like to see them.
    wanted: Option<Instant>,
    /// When they get around to Writer's question.
    asked: Option<Instant>,
    /// When they move the mouse, so that the screensaver ends.
    resting: Option<Instant>,
    /// When they are back, after the PC was locked or they were signed out.
    back: Option<Instant>,
    /// What they do when no rules keep them from it.
    usual: Work,
    /// Rules made them do something else.
    is_kept_away: bool,
    /// What the rules have closed.
    refused: Vec<Program>,
    knows_of_notes: bool,
    plans: Vec<(Instant, Plan)>,
    is_on: bool,
    random: Random,

    pointer: Option<(f32, f32)>,
    /// Where the pointer and the keyboard are.
    over: Spot,
    typing_in: Spot,
    held: Vec<u16>,
    buttons: Vec<PointerButton>,
}

impl Student {
    fn new(
        seat: usize,
        work: Work,
        facts: Arc<Facts>,
        files: Arc<OwnFiles>,
        haste: u32,
    ) -> Result<Self, PlatformError> {
        let screen = PracticeScreen::new()?;
        let desk = Rc::<RefCell<Option<DeskHandle>>>::default();
        let act = Rc::clone(&desk);
        let act = Rc::new(move |action| {
            if let Some(desk) = &*act.borrow() {
                desk.student(action);
            }
        });
        let inbox = SceneInbox::new(|| ());
        let name = format!("LAB-{:02}", seat + 1);
        let windows = StudentWindows::new(&name, inbox.clone(), Box::new(OnlyDrawn), act)?;
        let programs = Rc::new(Programs::new(&screen, Arc::clone(&facts), files));
        lock(&facts.status).monitors = vec![monitor()];
        // Everyone likes it at a different volume, and the player likes it loud.
        let volume = match work.program {
            Program::Game => 90,
            _ if seat == SILENT => 0,
            _ => 20 + (seat * 13 % 50) as u8,
        };
        let now = Instant::now();
        let mut student = Self {
            seat,
            haste,
            work,
            screen,
            inbox,
            windows,
            programs,
            desk,
            facts,
            sound: Sound { volume, limit: None },
            scene: Scene::default(),
            dots: Rc::default(),
            began: now,
            number: 1,
            rest: "".chars(),
            next: now,
            target: 0.0,
            reading: None,
            bored: None,
            ringing: None,
            wanted: None,
            asked: None,
            resting: None,
            back: None,
            usual: work,
            is_kept_away: false,
            refused: Vec::new(),
            knows_of_notes: false,
            plans: Vec::new(),
            is_on: true,
            random: Random(seat as u64 + 1),
            pointer: None,
            over: Spot::Program,
            typing_in: Spot::Program,
            held: Vec::new(),
            buttons: Vec::new(),
        };
        student.set_up();
        Ok(student)
    }

    /// Gets the desk to where this student is when the lesson begins.
    fn set_up(&mut self) {
        self.screen.set_dots(ModelRc::from(Rc::clone(&self.dots)));
        let page = self.work.number % PAGES.len();
        self.screen.set_page(page as i32);
        self.show_volume();
        self.screen.set_essay_title("New document".into());
        self.screen.set_filled_rows((self.work.done * MONTHS as f32) as i32);
        self.screen.set_beat(self.seat as i32 * 37);
        self.screen.set_bend(self.work.done);
        match self.work.program {
            Program::Writer => self.begin_text(self.work.number, self.work.done),
            Program::Code => self.begin_text(0, self.work.done),
            Program::Graphs => self.target = self.work.done,
            Program::Draw => {
                for _ in 0..petals(self.work.done) {
                    self.paint_something();
                }
            }
            _ => {}
        }
        let programs = Rc::clone(&self.programs);
        self.screen.on_open(move |program| programs.show(program));
        let programs = Rc::clone(&self.programs);
        self.screen.on_leave(move |program| programs.leave(program));
        let programs = Rc::clone(&self.programs);
        self.screen.on_decided(move |what| programs.decide(what));
        let programs = Rc::clone(&self.programs);
        self.screen.on_visit(move |address| programs.visit(&address));
        let programs = Rc::clone(&self.programs);
        self.screen.on_look(move |row| programs.files.look_into(row as usize));
        let programs = Rc::clone(&self.programs);
        self.screen.on_go_up(move || programs.files.go_up());
        let dots = Rc::downgrade(&self.dots);
        let screen = self.screen.as_weak();
        self.screen.on_paint(move |x, y| {
            if let (Some(dots), Some(screen)) = (dots.upgrade(), screen.upgrade()) {
                dots.push(Dot { x, y, tint: screen.get_tint() });
            }
        });
        self.sign_in();
        // Not everyone does something in the same moment.
        self.next = self.began + self.takes(500, 5_000);
    }

    fn sign_in(&mut self) {
        lock(&self.facts.status).user = Some(super::account(self.work.name));
        self.programs.show(self.work.program);
        // Hardly anyone has only one program open.
        let another = match self.work.program {
            Program::Game | Program::Desktop => Some(Program::Writer),
            Program::Browser => None,
            _ => self.seat.is_multiple_of(3).then_some(Program::Browser),
        };
        if let Some(another) = another.filter(|program| !self.refused.contains(program)) {
            self.programs.show_behind(another);
        }
    }

    fn meet(&mut self, desk: DeskHandle) {
        *self.desk.borrow_mut() = Some(desk);
    }

    fn hear(&mut self, news: News) {
        match &news.deed {
            // They saw that when they signed in, before this class began.
            Deed::KeepsNotes(_) if !std::mem::replace(&mut self.knows_of_notes, true) => return,
            Deed::SetRules(_) | Deed::LiftedRules => self.start_over(),
            // Those who are there close it themselves.
            Deed::StoppingProgram { name, .. } if !self.work.idle => {
                if let Some(program) = programs::named(name) {
                    let due = Instant::now() + self.takes(6_000, 25_000);
                    self.plans.push((due, Plan::Close(program)));
                }
            }
            _ => {}
        }
        self.inbox.tell(news);
        self.update_notes(StudentWindows::update);
    }

    /// Shows or takes away notes. Nothing else notices when their window goes.
    fn update_notes(&mut self, update: impl FnOnce(&StudentWindows)) {
        let before = self.notes_height();
        update(&self.windows);
        if self.notes_height() != before {
            self.number += 1;
        }
    }

    /// How much room the notes take up, if there are any.
    fn notes_height(&self) -> Option<f32> {
        let notes = self.windows.notes();
        notes.window().is_visible().then(|| notes.get_wanted_height().round())
    }

    fn show(&mut self, scene: Scene) {
        self.inbox.put(scene.clone());
        self.windows.update();
        let had_to_wait = self.has_to_wait();
        self.scene = scene;
        if self.has_to_wait() && !had_to_wait {
            // Before anyone else gets to use the keyboard.
            self.finish_the_word();
        }
        // Something may have appeared or gone, which no single window notices.
        self.number += 1;
        for spot in [Spot::Call, Spot::Camera, Spot::Letter, Spot::Shared] {
            if self.place_of(spot).is_none() {
                let is_gone = |used: &mut Spot| {
                    if *used == spot {
                        *used = Spot::Program;
                    }
                };
                is_gone(&mut self.over);
                is_gone(&mut self.typing_in);
            }
        }
        if self.scene.watching.control.is_none() {
            self.pointer = None;
        }
    }

    /// Shows how the shared screen looks now, if this student sees it.
    fn look(&mut self, stream: StreamId, view: &View) {
        if self.scene.shared.as_ref().is_some_and(|shared| shared.options.stream == stream) {
            self.inbox.put_view(stream, view.clone());
            self.windows.update();
        }
    }

    // ---- What the student does

    /// How long something takes, in milliseconds.
    fn takes(&mut self, least: u64, most: u64) -> Duration {
        Duration::from_millis(least + self.random.next() % (most - least)) / self.haste
    }

    fn go_on(&mut self, now: Instant) {
        if !self.is_on {
            return;
        }
        self.update_notes(StudentWindows::tick);
        let is_moving = self.screen.get_program() == Program::Game && !self.has_to_wait();
        if is_moving || self.screen.get_screensaver() {
            self.screen.set_beat(self.screen.get_beat() + 1);
        }
        if self.screen.get_program() == Program::Files {
            self.programs.files.go_on(now);
        }
        if self.work.idle {
            let idle = now - self.began + Duration::from_secs(6 * 60);
            lock(&self.facts.status).idle_seconds = idle.as_secs() as u32;
            return;
        }
        if self.back.is_some_and(|back| now >= back) {
            self.come_back();
        }
        if self.resting.is_some_and(|until| now >= until) && self.is_free() {
            self.rest(false);
        }
        self.read(now);
        self.watch(now);
        self.answer_call(now);
        self.answer_for_camera(now);
        self.decide(now);
        if self.has_to_wait() {
            // They pick up where they left off, but not at once.
            self.next = now + Duration::from_millis(800);
            return;
        }
        self.follow_plans(now);
        self.take_up_what_is_there();
        self.move_along();
        if now >= self.next {
            let pause = self.work_a_little();
            self.next = now + pause;
        }
    }

    /// Something is in the way, or someone else is using this PC.
    fn has_to_wait(&self) -> bool {
        let shared = self.scene.shared.as_ref();
        !self.is_free()
            || shared.is_some_and(|shared| shared.options.full_screen)
            || self.is_talking()
            || !self.scene.letters.is_empty()
            || self.screen.get_screensaver()
            || self.screen.get_asks_to_save()
            || self.back.is_some()
    }

    /// Nobody can do anything with a teacher's hand on the mouse, or behind a cover.
    fn is_free(&self) -> bool {
        self.scene.locked_by.is_none()
            && self.scene.eyes_up.is_none()
            && self.scene.watching.control.is_none()
    }

    fn is_talking(&self) -> bool {
        self.scene.voice.as_ref().is_some_and(|voice| voice.stage == VoiceStage::Talking)
    }

    /// Someone may have closed what this student was working with.
    fn take_up_what_is_there(&mut self) {
        if self.programs.has_lost_work() && writes(self.work.program) {
            self.begin_text(self.work.number, 0.0);
        }
        let in_front = self.screen.get_program();
        let is_work = !matches!(in_front, Program::Desktop | Program::Files);
        if !is_work || self.programs.is_open(self.work.program) {
            return;
        }
        self.take_up(in_front);
    }

    /// Turns to a program, and goes on there from where it was left.
    fn take_up(&mut self, program: Program) {
        self.programs.show(program);
        if self.work.program != program {
            self.work.program = program;
            if writes(program) {
                self.go_on_writing();
            }
        }
    }

    // ---- What rules make a student do

    /// Rules have closed this program, or will do so in a moment.
    fn refuse(&mut self, program: Program) {
        self.is_kept_away = true;
        if self.refused.contains(&program) {
            return;
        }
        self.refused.push(program);
        // Whoever plays has to find out whether that is really true.
        if program == Program::Game {
            let due = Instant::now() + self.takes(6_000, 12_000);
            self.plans.push((due, Plan::TryAgain(program)));
        }
    }

    /// Rules don't let this student stay on a page.
    fn turn_away(&mut self, page: &OpenPage, instead: Option<&str>) {
        if self.programs.leave_page(page, instead) {
            self.is_kept_away = true;
            self.target = 0.0;
            if instead.is_none() {
                self.refuse(Program::Browser);
            }
        }
    }

    /// With other rules, or without any, something else may be allowed.
    fn start_over(&mut self) {
        self.refused.clear();
        self.plans.clear();
        if std::mem::take(&mut self.is_kept_away) {
            let due = Instant::now() + self.takes(3_000, 9_000);
            self.plans.push((due, Plan::GoBack));
        }
    }

    fn follow_plans(&mut self, now: Instant) {
        let Some(due) = self.plans.iter().position(|(due, _)| now >= *due) else { return };
        match self.plans.remove(due).1 {
            Plan::Close(program) => {
                if self.programs.is_open(program) {
                    self.refuse(program);
                    self.programs.leave(program);
                }
            }
            Plan::TryAgain(program) => self.take_up(program),
            Plan::GoBack => {
                if self.usual.program == Program::Browser {
                    self.programs.visit(PAGES[self.usual.number % PAGES.len()].0);
                    self.target = 0.0;
                }
                self.take_up(self.usual.program);
            }
        }
    }

    /// Does something that is allowed, if there is anything. Nobody tries everything.
    fn go_back_to_work(&mut self) {
        let is_offline = self.screen.get_offline();
        let can_use = |program: &Program| {
            !self.refused.contains(program) && !(is_offline && *program == Program::Browser)
        };
        let choices = [self.work.program, Program::Writer, Program::Browser];
        if let Some(program) = choices.into_iter().find(can_use) {
            self.take_up(program);
        }
    }

    // ---- What a student does with their work

    /// Answers Writer's question. Everyone wants to keep their essay.
    fn decide(&mut self, now: Instant) {
        if !self.screen.get_asks_to_save() {
            self.asked = None;
            return;
        }
        let due = match self.asked {
            Some(due) => due,
            None => now + self.takes(2_500, 6_000),
        };
        self.asked = Some(due);
        if now >= due && self.is_free() {
            self.screen.invoke_decided(Unsaved::Save);
        }
    }

    /// Small steps towards where the page or the curve should be.
    fn move_along(&mut self) {
        match self.screen.get_program() {
            Program::Browser => {
                let missing = self.target - self.screen.get_scroll();
                if missing.abs() > 1.0 {
                    self.screen.set_scroll(self.screen.get_scroll() + missing / 3.0);
                }
            }
            Program::Graphs => {
                let missing = self.target - self.screen.get_bend();
                if missing.abs() > 0.005 {
                    self.screen.set_bend(self.screen.get_bend() + missing / 5.0);
                }
            }
            _ => {}
        }
    }

    /// Does one small thing and says how long to wait before the next.
    fn work_a_little(&mut self) -> Duration {
        match self.screen.get_program() {
            // Nobody leaves the PC alone for long.
            Program::Desktop => {
                if self.random.next().is_multiple_of(4) {
                    self.go_back_to_work();
                }
                self.takes(1_500, 3_000)
            }
            // They have a look at what they got, and go back to their work.
            Program::Files => {
                if self.random.next().is_multiple_of(10) {
                    self.go_back_to_work();
                }
                self.takes(2_500, 4_500)
            }
            Program::Writer | Program::Code if self.screen.get_program() == self.work.program => {
                self.write_a_letter()
            }
            Program::Browser if self.screen.get_offline() => {
                self.is_kept_away = true;
                self.go_back_to_work();
                self.takes(4_000, 9_000)
            }
            Program::Browser => {
                // Down the page, and back up when it ends.
                self.target -= 90.0 + (self.random.next() % 120) as f32;
                if self.target < -460.0 {
                    self.target = 0.0;
                }
                self.takes(4_000, 9_000)
            }
            Program::Tables => {
                let filled = self.screen.get_filled_rows();
                if filled < MONTHS {
                    self.screen.set_filled_rows(filled + 1);
                    self.takes(2_500, 6_000)
                } else {
                    self.screen.set_filled_rows(3);
                    self.takes(20_000, 40_000)
                }
            }
            Program::Graphs => {
                self.target = 0.08 + (self.random.next() % 90) as f32 / 100.0;
                self.takes(4_000, 9_000)
            }
            Program::Draw => {
                if self.dots.row_count() > MOST_DOTS {
                    self.dots.set_vec(Vec::new());
                }
                self.paint_something();
                self.takes(150, 450)
            }
            _ => self.takes(1_000, 2_000),
        }
    }

    /// With their own text, or with one that somebody else began.
    fn go_on_writing(&mut self) {
        let (text, written) = match self.work.program {
            Program::Code => (CODE, self.screen.get_code()),
            _ => (ESSAYS[self.work.number % ESSAYS.len()].text, self.screen.get_essay()),
        };
        match text.strip_prefix(written.as_str()).filter(|_| !written.is_empty()) {
            Some(rest) => self.rest = rest.chars(),
            None => self.begin_text(self.work.number + self.seat, 0.25),
        }
    }

    fn begin_text(&mut self, number: usize, done: f32) {
        let text = if self.work.program == Program::Code {
            CODE
        } else {
            let essay = &ESSAYS[number % ESSAYS.len()];
            self.screen.set_essay_title(essay.title.into());
            essay.text
        };
        self.work.number = number;
        // Whole words look better at the beginning.
        let begun = begun(text, done);
        self.write(begun, true);
        self.rest = text[begun.len()..].chars();
    }

    fn write(&self, text: &str, anew: bool) {
        let is_code = self.work.program == Program::Code;
        let before =
            if is_code { self.screen.get_code() } else { self.screen.get_essay() }.to_string();
        let all = if anew { text.to_owned() } else { before + text };
        if is_code {
            self.screen.set_code(all.into());
        } else {
            self.screen.set_essay(all.into());
        }
        self.screen.set_typed(self.screen.get_typed() + 1);
    }

    fn write_a_letter(&mut self) -> Duration {
        let Some(letter) = self.rest.next() else {
            // The next one, after a rest.
            let next = self.work.number + 1;
            self.begin_text(next, 0.0);
            return self.takes(15_000, 30_000);
        };
        self.write(letter.encode_utf8(&mut [0; 4]), false);
        match letter {
            '.' | '!' | '?' | '\n' => self.takes(900, 3_500),
            ' ' if self.random.next().is_multiple_of(9) => self.takes(1_000, 4_000),
            _ => self.takes(100, 320),
        }
    }

    /// Nobody stops in the middle of a word.
    fn finish_the_word(&mut self) {
        let left = self.rest.as_str();
        let end = left.find(|letter: char| !letter.is_alphanumeric()).unwrap_or(left.len());
        let is_writing =
            self.screen.get_program() == self.work.program && writes(self.work.program);
        if end > 0 && is_writing && !self.is_at_word_start() {
            self.write(&left[..end], false);
            self.rest = left[end..].chars();
        }
    }

    fn is_at_word_start(&self) -> bool {
        let text = match self.work.program {
            Program::Code => self.screen.get_code(),
            _ => self.screen.get_essay(),
        };
        !text.ends_with(char::is_alphanumeric)
    }

    fn paint_something(&mut self) {
        self.dots.push(petal(self.seat, self.dots.row_count()));
    }

    /// Reads what the teacher sent, and answers it after a while.
    fn read(&mut self, now: Instant) {
        let Some(first) = self.scene.letters.first() else {
            self.reading = None;
            return;
        };
        let (id, can_close) = (first.letter.id, first.can_close);
        let kind = first.letter.kind.clone();
        if self.reading.as_ref().is_none_or(|reading| reading.id != id) {
            // Some are quick and some take their time.
            let slowness = self.seat as u64 * 7 % 11;
            let due = now + self.takes(1_800 + slowness * 700, 2_800 + slowness * 900);
            self.reading = Some(Reading { id, due, has_answer: false });
        }
        let is_free = self.is_free() && !self.screen.get_screensaver();
        let Some(reading) = &mut self.reading else { return };
        if now < reading.due || !is_free {
            return;
        }
        match kind {
            LetterKind::Message { .. } if can_close => self.windows.letter().invoke_dismiss(),
            LetterKind::Message { .. } => {}
            LetterKind::Question { .. } if reading.has_answer => {
                self.windows.letter().invoke_send();
                // Asked again in case it got lost.
                reading.due = now + Duration::from_secs(2);
            }
            LetterKind::Question { choices, several, own_words } => {
                reading.has_answer = true;
                self.think(choices.len(), several, own_words);
                let due = now + self.takes(700, 1_600);
                if let Some(reading) = &mut self.reading {
                    reading.due = due;
                }
            }
        }
    }

    /// A few close a shared screen after a while, if they may.
    fn watch(&mut self, now: Instant) {
        let Some(shared) = &self.scene.shared else { return };
        let stream = shared.options.stream;
        if self.seat % 9 != 4 || !shared.options.can_close {
            return;
        }
        match self.bored {
            // Someone who gets to see it again leaves it open.
            Some((seen, since)) if seen == stream => {
                if now >= since && self.scene.watching.control.is_none() {
                    self.windows.shared().invoke_dismiss();
                    self.bored = Some((stream, now + Duration::from_secs(3_600)));
                }
            }
            _ => self.bored = Some((stream, now + self.takes(8_000, 14_000))),
        }
    }

    /// Everyone likes to talk with the teacher, except in the middle of a game.
    fn answer_call(&mut self, now: Instant) {
        let voice = self.scene.voice.as_ref();
        if voice.is_none_or(|voice| voice.stage != VoiceStage::Ringing) {
            self.ringing = None;
            return;
        }
        let (due, answers) = self.hesitate(self.ringing, now);
        self.ringing = Some(due);
        match self.screen.get_program() {
            _ if !answers => {}
            Program::Game => self.windows.call().invoke_hang_up(),
            _ => self.windows.call().invoke_accept(),
        }
    }

    /// The same goes for being seen.
    fn answer_for_camera(&mut self, now: Instant) {
        let camera = self.scene.camera.as_ref();
        if camera.is_none_or(|camera| camera.stage != CameraStage::Asked) {
            self.wanted = None;
            return;
        }
        let (due, answers) = self.hesitate(self.wanted, now);
        self.wanted = Some(due);
        match self.screen.get_program() {
            _ if !answers => {}
            Program::Game => self.windows.camera().invoke_switch_off(),
            _ => self.windows.camera().invoke_switch_on(),
        }
    }

    /// When something is answered, and whether that is now.
    fn hesitate(&mut self, due: Option<Instant>, now: Instant) -> (Instant, bool) {
        let due = due.unwrap_or_else(|| now + self.takes(2_000, 4_500));
        let answers = now >= due && self.is_free();
        // Again after a while, in case it got lost.
        (if answers { now + Duration::from_secs(2) } else { due }, answers)
    }

    /// Fills in an answer. Most agree, and a few don't.
    fn think(&mut self, choices: usize, several: bool, own_words: bool) {
        let letter = self.windows.letter();
        if choices > 0 {
            // Yes, B, or somewhere in the middle.
            let favourite = if choices == 2 { 0 } else { choices / 2 };
            let other = 1 + self.random.next() as usize % (choices.max(2) - 1);
            let agrees = self.random.next() % 10 < 6;
            let picked = if agrees { favourite } else { (favourite + other) % choices };
            letter.invoke_pick(picked as i32);
            if several && self.random.next().is_multiple_of(3) && choices > 1 {
                letter.invoke_pick(((picked + 1) % choices) as i32);
            }
        }
        if own_words && (choices == 0 || self.random.next().is_multiple_of(3)) {
            let remark = REMARKS[(self.random.next() % REMARKS.len() as u64) as usize];
            letter.set_answer(remark.into());
            letter.invoke_answer_edited();
        }
    }

    // ---- What a teacher does from the console

    fn run(&mut self, command: &RunCommand) -> Result<Reply, String> {
        match command {
            RunCommand::Open(launch) => {
                self.rest(false);
                self.programs.launch(launch)?;
            }
            RunCommand::Programs => return Ok(Reply::Programs(self.programs.list())),
            RunCommand::Close { file, force } => return self.programs.close(file, *force),
            RunCommand::Volume(percent) => {
                self.sound.set(*percent);
                self.show_volume();
            }
            RunCommand::ShowDesktop => self.programs.show(Program::Desktop),
            RunCommand::Screensaver(on) => self.rest(*on),
            RunCommand::Power(Power { action: PowerAction::Lock, .. }) => {
                self.leave(ScreenState::Protected);
            }
            RunCommand::Power(Power { action: PowerAction::SignOut, .. }) => self.sign_out(),
            // The caretaker sees to these, and the desk to the limit.
            RunCommand::Power(_) | RunCommand::StayOn | RunCommand::LimitVolume(_) => {
                return Err("this can't be done for one user".into());
            }
        }
        Ok(Reply::Done)
    }

    fn show_volume(&self) {
        self.screen.set_volume(i32::from(self.sound.volume));
        self.facts.volume.store(self.sound.volume, Ordering::Relaxed);
    }

    /// Starts or ends the screensaver.
    fn rest(&mut self, on: bool) {
        self.screen.set_screensaver(on);
        self.resting = on.then(|| Instant::now() + self.takes(12_000, 25_000));
    }

    /// Nobody can see or use the PC for a while.
    fn leave(&mut self, why: ScreenState) {
        lock(&self.facts.status).screen = why;
        self.back = Some(Instant::now() + self.takes(9_000, 16_000));
    }

    fn sign_out(&mut self) {
        self.rest(false);
        self.programs.end_all();
        lock(&self.facts.status).user = None;
        self.leave(ScreenState::NoUser);
    }

    fn come_back(&mut self) {
        self.back = None;
        if lock(&self.facts.status).user.is_none() {
            self.sign_in();
        }
        lock(&self.facts.status).screen = ScreenState::Live;
        self.number += 1;
    }

    fn switched(&mut self, how: Switched) {
        self.is_on = how == Switched::On;
        match how {
            Switched::Off => self.sign_out(),
            Switched::Asleep => {}
            Switched::On => {
                self.back = self.back.map(|_| Instant::now() + self.takes(1_000, 4_000));
            }
        }
    }

    // ---- What a teacher does with their mouse and keyboard

    /// Where a window is, unless it is closed.
    fn place_of(&self, spot: Spot) -> Option<Place> {
        match spot {
            Spot::Program => Some(Place::WHOLE),
            Spot::Shared => {
                self.scene.shared.as_ref().map(|shared| match shared.options.full_screen {
                    true => Place::WHOLE,
                    false => Place::centred(SHARED_SIZE.0, SHARED_SIZE.1),
                })
            }
            Spot::Letter => (!self.scene.letters.is_empty()).then(|| {
                let height = self.windows.letter().get_wanted_height().round();
                Place::centred(LETTER_WIDTH, height)
            }),
            Spot::Camera => {
                let camera = self.windows.camera();
                let asks = camera.window().is_visible() && !camera.get_on();
                asks.then(|| {
                    let call = self.place_of(Spot::Call);
                    let top = call.map_or(CALL_TOP, |call| call.top + call.height + 8.0);
                    Place::below_banner(top, camera.get_wanted_height())
                })
            }
            Spot::Call => {
                let call = self.windows.call();
                let is_there = call.window().is_visible();
                is_there.then(|| Place::below_banner(CALL_TOP, call.get_wanted_height()))
            }
        }
    }

    fn input(&mut self, event: InputEvent) {
        let place = |x: u16, y: u16| {
            let part = |value: u16, size: f32| f32::from(value) / f32::from(u16::MAX) * size;
            (part(x, FULL.0), part(y, FULL.1))
        };
        if self.screen.get_screensaver() && event != InputEvent::ReleaseAll {
            return self.rest(false);
        }
        match event {
            InputEvent::Move { x, y } => self.move_to(place(x, y)),
            InputEvent::Button { button, down, x, y } => {
                self.move_to(place(x, y));
                self.click(button, down);
            }
            InputEvent::Wheel { dx, dy } => {
                // 120 units are a notch, which is 60 pixels here.
                let (delta_x, delta_y) = (-f32::from(dx) / 2.0, f32::from(dy) / 2.0);
                let position = self.position();
                self.send(WindowEvent::PointerScrolled { position, delta_x, delta_y }, self.over);
                self.target = self.screen.get_scroll();
            }
            InputEvent::Key { key, down } => self.key(key, down),
            InputEvent::Text(letter) => {
                let text = SharedString::from(letter);
                self.send(WindowEvent::KeyPressed { text: text.clone() }, self.typing_in);
                self.send(WindowEvent::KeyReleased { text }, self.typing_in);
            }
            InputEvent::ReleaseAll => {
                for key in std::mem::take(&mut self.held) {
                    self.key(key, false);
                }
                for button in std::mem::take(&mut self.buttons) {
                    self.click(button, false);
                }
            }
        }
    }

    fn press(&mut self, modifiers: Modifiers, key: u16) {
        let together = [
            (modifiers.control, 0xA2),
            (modifiers.alt, 0xA4),
            (modifiers.shift, 0xA0),
            (modifiers.windows, 0x5B),
        ];
        let together: Vec<u16> =
            together.into_iter().filter_map(|(used, key)| used.then_some(key)).collect();
        together.iter().for_each(|key| self.key(*key, true));
        self.key(key, true);
        self.key(key, false);
        together.iter().rev().for_each(|key| self.key(*key, false));
    }

    fn key(&mut self, key: u16, down: bool) {
        self.held.retain(|held| *held != key);
        if down {
            let has = |wanted: Key| {
                self.held.iter().any(|held| hands::heard(*held) == Some(char::from(wanted)))
            };
            // What Windows itself does with keys.
            if key == 0x73 && has(Key::Alt) {
                return self.programs.leave(self.screen.get_program());
            }
            if key == u16::from(b'D') && has(Key::Meta) {
                return self.programs.show(Program::Desktop);
            }
            self.held.push(key);
        }
        if let Some(letter) = hands::heard(key) {
            let text = SharedString::from(letter);
            let event = match down {
                true => WindowEvent::KeyPressed { text },
                false => WindowEvent::KeyReleased { text },
            };
            self.send(event, self.typing_in);
        }
    }

    fn position(&self) -> LogicalPosition {
        let (x, y) = self.pointer.unwrap_or_default();
        let Place { left, top, .. } = self.place_of(self.over).unwrap_or(Place::WHOLE);
        LogicalPosition::new(x - left, y - top)
    }

    fn move_to(&mut self, (x, y): (f32, f32)) {
        self.pointer = Some((x, y));
        self.number += 1;
        // While a button is down, the window it was pressed in keeps the pointer.
        if self.buttons.is_empty() {
            let is_here =
                |spot: &Spot| self.place_of(*spot).is_some_and(|place| place.contains((x, y)));
            let windows = [Spot::Call, Spot::Camera, Spot::Letter, Spot::Shared];
            let over = windows.into_iter().find(is_here).unwrap_or(Spot::Program);
            if over != self.over {
                self.send(WindowEvent::PointerExited, self.over);
                self.over = over;
            }
        }
        let position = self.position();
        self.send(WindowEvent::PointerMoved { position }, self.over);
    }

    fn click(&mut self, button: PointerButton, down: bool) {
        self.buttons.retain(|held| *held != button);
        if self.scene.eyes_up.is_some() {
            return;
        }
        if down {
            self.buttons.push(button);
            self.typing_in = self.over;
            let at = self.pointer.unwrap_or_default();
            let closes = |spot: &Spot| {
                self.place_of(*spot).is_some_and(|place| place.is_on_close_button(at))
            };
            if let Some(spot) = [Spot::Letter, Spot::Shared].into_iter().find(closes) {
                return self.send(WindowEvent::CloseRequested, spot);
            }
        }
        let position = self.position();
        let button = match button {
            PointerButton::Left => PointerEventButton::Left,
            PointerButton::Right => PointerEventButton::Right,
            PointerButton::Middle => PointerEventButton::Middle,
            PointerButton::Back => PointerEventButton::Back,
            PointerButton::Forward => PointerEventButton::Forward,
        };
        let event = match down {
            true => WindowEvent::PointerPressed { position, button },
            false => WindowEvent::PointerReleased { position, button },
        };
        self.send(event, self.over);
    }

    fn send(&self, event: WindowEvent, to: Spot) {
        match to {
            Spot::Program => self.screen.window().dispatch_event(event),
            Spot::Shared => self.windows.shared().window().dispatch_event(event),
            Spot::Letter => self.windows.letter().window().dispatch_event(event),
            Spot::Camera => self.windows.camera().window().dispatch_event(event),
            Spot::Call => self.windows.call().window().dispatch_event(event),
        }
    }

    // ---- What it looks like

    fn has_changed(&self, stage: &Stage) -> bool {
        let covers = self.windows.covers();
        let changed = [
            stage.has_changed(&self.screen),
            stage.has_changed(self.windows.shared()),
            stage.has_changed(self.windows.letter()),
            stage.has_changed(self.windows.banner()),
            stage.has_changed(self.windows.call()),
            stage.has_changed(self.windows.camera()),
            stage.has_changed(self.windows.notes()),
            covers.iter().any(|cover| stage.has_changed(cover)),
        ];
        changed.contains(&true)
    }

    fn draw(
        &self,
        stage: &Stage,
        canvas: &mut Canvas,
        caption: &PracticeCaption,
    ) -> Result<(), PlatformError> {
        let shared = self.place_of(Spot::Shared);
        if let Some(cover) = self.windows.covers().first() {
            canvas.draw(stage, cover, (0, 0), FULL)?;
        } else {
            if shared.is_none_or(|place| place.has_caption()) {
                canvas.draw(stage, &self.screen, (0, 0), FULL)?;
            }
            if let Some(place) = shared {
                draw_frame(stage, canvas, caption, "Shared screen", place)?;
                draw_in(stage, canvas, self.windows.shared(), place)?;
            }
            if let Some(place) = self.place_of(Spot::Letter) {
                let letter = self.windows.letter();
                let what = if letter.get_question() { "Question" } else { "Message" };
                let title = format!("{what} from {}", letter.get_from());
                draw_frame(stage, canvas, caption, &title, place)?;
                draw_in(stage, canvas, letter, place)?;
            }
        }
        let banner = self.windows.banner();
        if banner.window().is_visible() {
            let width = banner.get_wanted_width().ceil();
            canvas.draw(stage, banner, (((FULL.0 - width) / 2.0) as u32, 0), (width, 38.0))?;
        }
        if let Some(place) = self.place_of(Spot::Camera) {
            draw_in(stage, canvas, self.windows.camera(), place)?;
        }
        if let Some(place) = self.place_of(Spot::Call) {
            draw_in(stage, canvas, self.windows.call(), place)?;
        }
        if let Some(height) = self.notes_height() {
            let left = FULL.0 - NOTES_WIDTH - NOTES_MARGIN;
            let top = FULL.1 - TASKBAR - NOTES_MARGIN - height;
            let corner = (left as u32, top.max(0.0) as u32);
            canvas.draw(stage, self.windows.notes(), corner, (NOTES_WIDTH, height))?;
        }
        if let Some((x, y)) = self.pointer {
            draw_pointer(canvas, x as u32, y as u32);
        }
        Ok(())
    }
}

/// Flowers for a meadow, petal by petal. Everyone paints other ones.
pub fn petal(seat: usize, index: usize) -> Dot {
    let (flower, petal) = (index / 6, index % 6);
    let mut place = Random((seat as u64) << 32 | flower as u64);
    let x = 0.04 + (place.next() % 92) as f32 / 100.0;
    let y = 0.84 + (place.next() % 13) as f32 / 100.0;
    let tint = [0, 1, 4, 5, 6][(place.next() % 5) as usize];
    let angle = petal as f32 * std::f32::consts::TAU / 5.0;
    match petal {
        5 => Dot { x, y, tint: 2 },
        _ => Dot { x: x + angle.sin() * 0.011, y: y + angle.cos() * 0.019, tint },
    }
}

/// Whether a student types in it.
fn writes(program: Program) -> bool {
    matches!(program, Program::Writer | Program::Code)
}

/// A title bar and a shadow, as Windows gives them to a window.
fn draw_frame(
    stage: &Stage,
    canvas: &mut Canvas,
    caption: &PracticeCaption,
    title: &str,
    place: Place,
) -> Result<(), PlatformError> {
    if !place.has_caption() {
        return Ok(());
    }
    let (left, top) = (place.left as u32, (place.top - CAPTION) as u32);
    let (width, height) = (place.width as u32, (place.height + CAPTION) as u32);
    for spread in 1..=6 {
        let size = (width + 2 * spread, height + 2 * spread);
        canvas.fill((left - spread, top - spread + 3), size, [0, 0, 0, 12]);
    }
    caption.set_text(title.into());
    canvas.draw(stage, caption, (left, top), (place.width, CAPTION))
}

fn draw_in(
    stage: &Stage,
    canvas: &mut Canvas,
    window: &impl ComponentHandle,
    place: Place,
) -> Result<(), PlatformError> {
    let corner = (place.left as u32, place.top as u32);
    canvas.draw(stage, window, corner, (place.width, place.height))
}

/// An arrow with a white edge. `#` is dark, `.` is white.
const ARROW: [&str; 19] = [
    ".",
    "..",
    ".#.",
    ".##.",
    ".###.",
    ".####.",
    ".#####.",
    ".######.",
    ".#######.",
    ".########.",
    ".#########.",
    ".######.....",
    ".###.##.",
    ".##..##.",
    ".#.  .##.",
    "..   .##.",
    ".     .##.",
    "      .##.",
    "       ..",
];

fn draw_pointer(canvas: &mut Canvas, x: u32, y: u32) {
    for (row, line) in ARROW.iter().enumerate() {
        for (column, dot) in line.bytes().enumerate() {
            let colour = match dot {
                b'#' => [20, 26, 32, 255],
                b'.' => [255, 255, 255, 255],
                _ => continue,
            };
            canvas.fill((x + column as u32, y + row as u32), (1, 1), colour);
        }
    }
}

/// SplitMix64: small, and the same every time.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use jiff::SignedDuration;
    use rw_proto::{Letter, MonitorChoice};
    use rw_student::{Deed, EyesUp, Leaving, Platform, Received, Watching};

    use super::{super::pc::PracticePc, *};

    const PATIENCE: Duration = Duration::from_secs(10);

    pub fn working(program: Program) -> Work {
        Work { name: "Amira Khan", program, number: 0, done: 0.5, idle: false }
    }

    pub fn eventually(what: &str, mut check: impl FnMut() -> bool) {
        let end = Instant::now() + PATIENCE;
        while !check() {
            assert!(Instant::now() < end, "gave up waiting until {what}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn helped() -> Scene {
        let watching = Watching { control: Some("Ms Okonkwo".into()), ..Watching::default() };
        Scene { watching, ..Scene::default() }
    }

    /// Saves the picture of every program and window, to look at them.
    /// `PRACTICE_PICTURES=<folder> cargo test -p roomwright-console -- pictures`
    #[test]
    fn pictures_of_everything_can_be_drawn() {
        let folder = std::env::var_os("PRACTICE_PICTURES").map(std::path::PathBuf::from);
        let programs = [
            Program::Desktop,
            Program::Writer,
            Program::Browser,
            Program::Tables,
            Program::Graphs,
            Program::Draw,
            Program::Code,
            Program::Game,
            Program::Files,
        ];
        let screens = Screens::start(programs.map(working).to_vec(), 1).unwrap();
        let letter = |id, text: &str, kind| {
            let letter = Letter { id: MessageId(id), text: text.into(), kind };
            vec![Received { from: "Ms Okonkwo".into(), letter, can_close: true }]
        };
        let choices = ["Evaporation", "Condensation", "Precipitation"].map(String::from).to_vec();
        let question = LetterKind::Question { choices, several: false, own_words: true };
        let message = LetterKind::Message { keep_open: false, lock_input: false };
        let scenes = [
            Scene::default(),
            Scene {
                watching: Watching { close_up: vec!["Ms Okonkwo".into()], ..Watching::default() },
                letters: letter(1, "Which step makes clouds?", question),
                ..Scene::default()
            },
            Scene {
                locked_by: Some("Ms Okonkwo".into()),
                letters: letter(2, "Five more minutes. Then we look at your drawings.", message),
                ..Scene::default()
            },
            Scene {
                eyes_up: Some(EyesUp { from: "Ms Okonkwo".into(), text: "Eyes up, please".into() }),
                ..Scene::default()
            },
        ];
        let mut seen = Vec::new();
        for (number, scene) in scenes.into_iter().enumerate() {
            for seat in 0..programs.len() {
                if number > 0 && seat != 1 {
                    continue;
                }
                screens.jobs.send(Job::Show(seat, Box::new(scene.clone()))).unwrap();
                let frame = screens.picture(seat).unwrap();
                assert!(!seen.contains(&frame.pixels), "{number} {seat} looks like another one");
                if let Some(folder) = &folder {
                    let mut rgba = slint::SharedPixelBuffer::new(frame.width, frame.height);
                    frame.write_rgba(rgba.make_mut_bytes());
                    let name = format!("practice-{number}-{seat}.png");
                    rw_ui::offscreen::save_png(&folder.join(name), &rgba).unwrap();
                }
                seen.push(frame.pixels);
            }
        }
    }

    #[test]
    fn a_picture_comes_only_when_something_has_changed() {
        let idle = Work { idle: true, ..working(Program::Writer) };
        let screens = Screens::start(vec![idle], 1).unwrap();
        let ask = |seen| {
            let (reply, answer) = mpsc::sync_channel(1);
            screens.jobs.send(Job::Picture { seat: 0, seen, reply }).unwrap();
            answer.recv().unwrap().map(|(number, _)| number)
        };
        let first = ask(0).unwrap();
        // The cursor and the clock may have to settle first.
        let mut last = first;
        eventually("nothing changes any more", || match ask(last) {
            Some(number) => {
                last = number;
                false
            }
            None => true,
        });
        screens.jobs.send(Job::Input(0, InputEvent::Move { x: 9000, y: 9000 })).unwrap();
        assert!(ask(last).unwrap() > last, "the pointer can be seen");
    }

    #[test]
    fn a_helping_teacher_types_and_pastes_into_an_essay() {
        let screens = Screens::start(vec![working(Program::Writer)], 1).unwrap();
        let (pc, _) = PracticePc::new(&screens, 0);
        let send = |job| screens.jobs.send(job).unwrap();
        send(Job::Show(0, Box::new(helped())));
        let before = screens.picture(0).unwrap();
        let control = Modifiers { control: true, ..Modifiers::default() };
        send(Job::Press(0, control, u16::from(b'A')));
        send(Job::Press(0, control, u16::from(b'C')));
        eventually("the essay is on the clipboard", || {
            pc.clipboard().unwrap().starts_with("Water never stops moving.")
        });
        pc.set_clipboard("Well done!").unwrap();
        send(Job::Press(0, control, u16::from(b'V')));
        " Go on."
            .chars()
            .for_each(|letter| pc.input(InputEvent::Text(letter), MonitorChoice::Primary));
        send(Job::Press(0, control, u16::from(b'A')));
        send(Job::Press(0, control, u16::from(b'X')));
        eventually("the new text is", || pc.clipboard().unwrap() == "Well done! Go on.");
        assert!(screens.picture(0).unwrap() != before);
    }

    #[test]
    fn a_student_who_is_helped_writes_nothing_more() {
        // Some are in the middle of a word, and some between two.
        let work = |done| Work { done, ..working(Program::Writer) };
        let class: Vec<Work> = (0..12).map(|index| work(0.4 + 0.01 * index as f32)).collect();
        let seats = 0..class.len();
        let screens = Screens::start(class, 1).unwrap();
        let send = |job| screens.jobs.send(job).unwrap();
        let control = Modifiers { control: true, ..Modifiers::default() };
        let cut_everything = |seat| {
            send(Job::Press(seat, control, u16::from(b'A')));
            send(Job::Press(seat, control, u16::from(b'X')));
        };
        for seat in seats.clone() {
            send(Job::Show(seat, Box::new(helped())));
            cut_everything(seat);
            "Rain".chars().for_each(|letter| send(Job::Input(seat, InputEvent::Text(letter))));
        }
        thread::sleep(TICK * 4);
        for seat in seats {
            cut_everything(seat);
            screens.picture(seat).unwrap();
            assert_eq!(*lock(&screens.facts[seat].copied), "Rain", "{seat}");
        }
    }

    #[test]
    fn programs_open_and_close_like_real_ones() {
        let screens = Screens::start(vec![working(Program::Tables)], 1).unwrap();
        let (pc, _) = PracticePc::new(&screens, 0);
        let program = || pc.status().active_app;
        assert_eq!(program().as_deref(), Some("Tables"));
        // Behind it is what this student looked at before.
        let alt = Modifiers { alt: true, ..Modifiers::default() };
        screens.jobs.send(Job::Show(0, Box::new(helped()))).unwrap();
        screens.jobs.send(Job::Press(0, alt, 0x73)).unwrap();
        eventually("the program is closed", || program().as_deref() == Some("Browser"));
        screens.jobs.send(Job::Press(0, alt, 0x73)).unwrap();
        eventually("the desktop is all there is", || program().is_none());
        screens.picture(0).unwrap();
        // The second button along the bottom.
        click(&pc, 87, 776);
        eventually("the browser is open", || program().as_deref() == Some("Browser"));
    }

    /// Where the button is on the made-up monitor.
    fn click(pc: &PracticePc, x: u32, y: u32) {
        let (x, y) = ((65_535 * x / SIZE.0) as u16, (65_535 * y / SIZE.1) as u16);
        for down in [true, false] {
            let click = InputEvent::Button { button: PointerButton::Left, down, x, y };
            pc.input(click, MonitorChoice::Primary);
        }
    }

    #[test]
    fn writer_asks_the_helping_teacher_before_it_closes() {
        let screens = Screens::start(vec![working(Program::Writer)], 40).unwrap();
        let (pc, _) = PracticePc::new(&screens, 0);
        let browser = || pc.status().active_app.as_deref() == Some("Browser");
        let ask = || {
            let alt = Modifiers { alt: true, ..Modifiers::default() };
            screens.jobs.send(Job::Press(0, alt, 0x73)).unwrap();
            // The question has to be drawn before anyone can click on it.
            screens.picture(0).unwrap();
        };
        screens.jobs.send(Job::Show(0, Box::new(helped()))).unwrap();
        ask();
        // "Go on writing" is the last of the three, and nobody else decides.
        thread::sleep(TICK * 3);
        assert!(!browser());
        click(&pc, 769, 422);
        screens.picture(0).unwrap();
        click(&pc, 635, 422);
        thread::sleep(TICK);
        assert!(!browser(), "the question had gone");
        ask();
        click(&pc, 635, 422);
        eventually("it is closed", browser);
    }

    #[test]
    fn a_limit_keeps_the_volume_the_student_had() {
        let mut sound = Sound { volume: 90, limit: None };
        sound.limit(Some(30));
        assert_eq!(sound.volume, 30);
        sound.set(20);
        assert_eq!(sound.volume, 20, "quieter is fine");
        sound.set(70);
        assert_eq!(sound.volume, 30);
        sound.limit(Some(0));
        assert_eq!(sound.volume, 0);
        sound.limit(None);
        assert_eq!(sound.volume, 70);
        sound.limit(None);
        assert_eq!(sound.volume, 70);
    }

    #[test]
    fn a_locked_pc_and_a_signed_out_one_show_nothing_for_a_while() {
        let screens = Screens::start(vec![working(Program::Browser)], 20).unwrap();
        let (pc, _) = PracticePc::new(&screens, 0);
        let screen = || pc.status().screen;
        let go = |action| {
            let power = Power { action, seconds: 0, force: false };
            assert_eq!(pc.run(&RunCommand::Power(power)), Ok(Reply::Done));
        };
        go(PowerAction::Lock);
        assert_eq!(screen(), ScreenState::Protected);
        assert_eq!(pc.status().active_app.as_deref(), Some("Browser"));
        eventually("the student unlocks it", || screen() == ScreenState::Live);

        go(PowerAction::SignOut);
        assert_eq!(screen(), ScreenState::NoUser);
        assert_eq!((pc.status().user, pc.status().active_app), (None, None));
        eventually("the student signs in", || screen() == ScreenState::Live);
        assert_eq!(pc.status().user.as_deref(), Some("amira.khan"));
        assert_eq!(pc.status().active_app.as_deref(), Some("Browser"));
    }

    #[test]
    fn a_screensaver_ends_when_the_student_is_back() {
        let screens = Screens::start(vec![working(Program::Browser)], 20).unwrap();
        let (pc, _) = PracticePc::new(&screens, 0);
        let before = screens.picture(0).unwrap();
        pc.run(&RunCommand::Screensaver(true)).unwrap();
        let resting = screens.picture(0).unwrap();
        // Nearly all of it is dark.
        let dark = |frame: &Frame| {
            let dark = frame.pixels.chunks_exact(4).filter(|dot| dot[..3].iter().all(|c| *c < 60));
            dark.count() as f32 / (SIZE.0 * SIZE.1) as f32
        };
        assert!(dark(&resting) > 0.9 && dark(&before) < 0.5);
        eventually("it ends", || dark(&screens.picture(0).unwrap()) < 0.5);
    }

    #[test]
    fn students_see_the_countdown_and_what_was_done() {
        let screens = Screens::start(vec![working(Program::Tables)], 1).unwrap();
        let (pc, _) = PracticePc::new(&screens, 0);
        // The clock along the bottom may change at any time.
        let corner = || {
            let frame = screens.picture(0).unwrap();
            let line = |y: usize| {
                let start = (y * SIZE.0 as usize + 900) * 4;
                frame.pixels[start..start + 380 * 4].to_vec()
            };
            (500..750).flat_map(line).collect::<Vec<u8>>()
        };
        screens.jobs.send(Job::Show(0, Box::new(helped()))).unwrap();
        let before = corner();
        let from = "Ms Okonkwo".to_owned();
        let end = Timestamp::now() + SignedDuration::from_secs(90);
        let leaving = Leaving { from: from.clone(), action: PowerAction::ShutDown, at: end };
        let scene = Scene { leaving: Some(leaving), ..helped() };
        screens.jobs.send(Job::Show(0, Box::new(scene))).unwrap();
        let counting = corner();
        assert!(counting != before);
        screens.jobs.send(Job::Show(0, Box::new(helped()))).unwrap();
        assert!(corner() == before, "it goes away when it is called off");
        pc.tell(&News { from, deed: Deed::Opened("example.org".into()) });
        eventually("the note is there", || corner() != before);
    }
}
