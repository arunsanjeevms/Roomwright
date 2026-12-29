//! Keeps programs and web pages within the rules, in the student's own session.
//!
//! It looks at what has a window every so often. A program that was open before the
//! rules came gets time to save. One that is opened later has to go at once, and
//! the teacher hears of it.

use std::{
    collections::HashMap,
    io,
    sync::{
        Arc,
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use jiff::{SignedDuration, Timestamp};
use rw_policy::{
    apps::{AppFacts, AppPolicy, BlockReason, TrustedDirs, Verdict},
    sites::{OnBlock, SitePolicy, site_name},
};
use rw_proto::Blocked;

use crate::Deed;

const LOOK_EVERY: Duration = Duration::from_millis(700);
/// How long people have to save their work in a program that they had open already.
const TIME_TO_SAVE: Duration = Duration::from_secs(60);
/// A program that is only just starting has nothing to save yet.
const JUST_STARTED: SignedDuration = SignedDuration::from_secs(30);
/// After this it no longer asks. Whoever was given time to save has a little longer
/// for the question that the program may ask.
const PATIENCE: Duration = Duration::from_secs(3);
const PATIENCE_WITH_WORK: Duration = Duration::from_secs(15);
/// A browser may need a moment to leave a page.
const BROWSER_PATIENCE: Duration = Duration::from_secs(3);
/// How long the same try counts as one.
const SAME_TRY: Duration = Duration::from_secs(30);
/// So often a page is asked to go before it becomes a problem.
const MOST_ASKS: u32 = 4;

/// A program with a window. Each copy counts by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenProgram {
    pub process: u32,
    pub started: Timestamp,
    /// What people call it.
    pub name: String,
    /// Its file, such as "game.exe".
    pub file: String,
    pub path: Option<String>,
    /// The name of the product, as written in the file.
    pub product: Option<String>,
}

/// The page in front of a browser window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenPage {
    pub window: u64,
    /// `None` while it can't be told, for example because someone is typing there.
    pub address: Option<String>,
    /// Without the name of the browser.
    pub title: String,
    /// It is in a private window, or it can't be told whether it is.
    pub is_private: bool,
}

/// The window that the student is using.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InFront {
    pub window: u64,
    /// What people call the program.
    pub name: String,
    /// Its file, such as "game.exe".
    pub file: String,
}

/// What the student has open, from Windows or from a stand-in during tests. Every
/// error is a sentence for the teacher.
pub trait InUse: Send + Sync + 'static {
    fn programs(&self) -> Vec<OpenProgram>;
    /// Asks a program to end, or ends it without asking.
    fn end(&self, process: u32, force: bool) -> Result<(), String>;
    fn pages(&self) -> Vec<OpenPage>;
    /// The page in this window, if it belongs to a browser.
    fn page_in(&self, window: u64) -> Option<OpenPage> {
        self.pages().into_iter().find(|page| page.window == window)
    }
    /// `None` if nothing is in front, or it can't be told.
    fn in_front(&self) -> Option<InFront>;
    /// Closes the tab with this page, and opens another in its place if there is one.
    /// That is always a full address on the web.
    fn leave(&self, page: &OpenPage, instead: Option<&str>) -> Result<(), String>;
    /// Where this PC keeps the programs that no rule may stop.
    fn trusted(&self) -> TrustedDirs;
}

/// The part of the rules that has to be watched over.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Guarded {
    pub(crate) apps: AppPolicy,
    pub(crate) sites: SitePolicy,
}

impl Guarded {
    pub(crate) fn is_nothing(&self) -> bool {
        self.apps.is_unrestricted() && self.sites.is_unrestricted()
    }
}

/// What the guard has seen or done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Caught {
    /// For the student, and for the teachers if the student has just tried it.
    Stopped { deed: Deed, tried: Option<Blocked> },
    /// The rules can't be kept here.
    Problem(String),
}

/// Watches on a thread of its own, for as long as it is held.
pub(crate) struct Guard(mpsc::Sender<Guarded>);

impl Guard {
    pub(crate) fn start(
        in_use: Arc<dyn InUse>,
        rules: Guarded,
        mut catch: impl FnMut(Caught) + Send + 'static,
    ) -> io::Result<Self> {
        let (changes, changed) = mpsc::channel();
        thread::Builder::new().name("rw-guard".into()).spawn(move || {
            let mut watcher = Watcher::new(rules);
            loop {
                watcher.look(Instant::now(), Timestamp::now(), &*in_use, &mut catch);
                match changed.recv_timeout(LOOK_EVERY) {
                    Ok(rules) => watcher.change(rules),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        })?;
        Ok(Self(changes))
    }

    pub(crate) fn change(&self, rules: Guarded) {
        let _ = self.0.send(rules);
    }
}

/// A program on its way out.
#[derive(Clone, Copy)]
enum Closing {
    /// The student may save until then.
    Soon(Instant),
    /// It was asked to end, and is made to then.
    Asked(Instant),
}

/// A page on its way out.
struct Leaving {
    page: OpenPage,
    until: Instant,
    asks: u32,
}

struct Watcher {
    rules: Guarded,
    /// What is open at the first look was opened before these rules.
    is_first: bool,
    closing: HashMap<(u32, Timestamp), Closing>,
    leaving: HashMap<u64, Leaving>,
    /// What was told a moment ago, and whether the student had just tried it.
    told: HashMap<(Blocked, bool), Instant>,
    problems: Vec<String>,
}

impl Watcher {
    fn new(rules: Guarded) -> Self {
        Self {
            rules,
            is_first: true,
            closing: HashMap::new(),
            leaving: HashMap::new(),
            told: HashMap::new(),
            problems: Vec::new(),
        }
    }

    fn change(&mut self, rules: Guarded) {
        self.rules = rules;
        self.is_first = true;
        self.problems.clear();
    }

    fn look(
        &mut self,
        now: Instant,
        clock: Timestamp,
        in_use: &dyn InUse,
        catch: &mut dyn FnMut(Caught),
    ) {
        self.told.retain(|_, at| now.saturating_duration_since(*at) < SAME_TRY);
        if self.rules.apps.is_unrestricted() {
            self.closing.clear();
        } else {
            self.look_at_programs(now, clock, in_use, catch);
        }
        if self.rules.sites.is_unrestricted() {
            self.leaving.clear();
        } else {
            self.look_at_pages(now, in_use, catch);
        }
        self.is_first = false;
    }

    fn look_at_programs(
        &mut self,
        now: Instant,
        clock: Timestamp,
        in_use: &dyn InUse,
        catch: &mut dyn FnMut(Caught),
    ) {
        let trusted = in_use.trusted();
        let mut programs = in_use.programs();
        programs.retain(|program| {
            let facts = AppFacts {
                exe_name: &program.file,
                full_path: program.path.as_deref(),
                product_name: program.product.as_deref(),
                trusted: &trusted,
            };
            !self.rules.apps.check(&facts).is_allowed()
        });
        self.closing.retain(|(process, started), _| {
            programs.iter().any(|open| open.process == *process && open.started == *started)
        });
        for program in programs {
            let key = (program.process, program.started);
            let force = match self.closing.get(&key) {
                None => {
                    let has_work = clock.duration_since(program.started) > JUST_STARTED;
                    let name = program.name.clone();
                    if self.is_first && has_work {
                        self.closing.insert(key, Closing::Soon(now + TIME_TO_SAVE));
                        let seconds = TIME_TO_SAVE.as_secs() as u32;
                        let deed = Deed::StoppingProgram { name, seconds };
                        catch(Caught::Stopped { deed, tried: None });
                        continue;
                    }
                    // Some programs start by themselves when somebody signs in.
                    let is_try = !self.is_first;
                    if self.is_new(&Blocked::Program(name.clone()), is_try, now) {
                        let tried = is_try.then(|| Blocked::Program(name.clone()));
                        catch(Caught::Stopped { deed: Deed::StoppedProgram(name), tried });
                    }
                    self.closing.insert(key, Closing::Asked(now + PATIENCE));
                    false
                }
                Some(Closing::Soon(at)) if *at <= now => {
                    self.closing.insert(key, Closing::Asked(now + PATIENCE_WITH_WORK));
                    false
                }
                Some(Closing::Asked(at)) if *at <= now => {
                    self.closing.insert(key, Closing::Asked(now + PATIENCE_WITH_WORK));
                    true
                }
                Some(_) => continue,
            };
            if let Err(reason) = in_use.end(program.process, force) {
                self.report_problem(format!("{} can't be closed: {reason}", program.name), catch);
            }
        }
    }

    fn look_at_pages(&mut self, now: Instant, in_use: &dyn InUse, catch: &mut dyn FnMut(Caught)) {
        let sites = &self.rules.sites;
        let mut pages = Vec::new();
        for page in in_use.pages() {
            let verdict = match &page.address {
                Some(address) => sites.check_page(address, &page.title),
                None => sites.check_title(&page.title),
            };
            let what = match verdict {
                Verdict::Allowed => continue,
                Verdict::Blocked(BlockReason::Keyword(word)) => Blocked::Word(word),
                Verdict::Blocked(_) => {
                    let site = page.address.as_deref().and_then(site_name);
                    Blocked::Site(site.unwrap_or_else(|| "a page that isn't on the web".into()))
                }
            };
            pages.push((page, what));
        }
        let instead = sites.redirect_address();
        let text = match &sites.on_block {
            OnBlock::ShowNotice(text) => Some(text.trim().to_owned()),
            OnBlock::Redirect(_) | OnBlock::CloseTab => None,
        };
        let text = text.filter(|text| !text.is_empty());
        self.leaving.retain(|window, _| pages.iter().any(|(page, _)| page.window == *window));
        for (page, what) in pages {
            let before = self.leaving.get(&page.window).filter(|before| before.page == page);
            if before.is_some_and(|before| now < before.until) {
                continue;
            }
            let asks = before.map_or(0, |before| before.asks) + 1;
            let result = in_use.leave(&page, instead.as_deref());
            let reason = match result {
                Err(reason) => Some(reason),
                Ok(()) if asks >= MOST_ASKS => Some("the browser stays there".into()),
                Ok(()) => None,
            };
            if let Some(reason) = reason {
                self.report_problem(format!("A blocked page can't be left: {reason}"), catch);
            }
            if asks == 1 {
                let is_try = !self.is_first;
                let tried = (self.is_new(&what, is_try, now) && is_try).then(|| what.clone());
                let deed = Deed::LeftPage { what, text: text.clone() };
                catch(Caught::Stopped { deed, tried });
            }
            let until = now + BROWSER_PATIENCE;
            self.leaving.insert(page.window, Leaving { page, until, asks });
        }
    }

    /// Whether this isn't the same as a moment ago. Trying something again that was open
    /// when the rules came isn't the same.
    fn is_new(&mut self, what: &Blocked, is_try: bool, now: Instant) -> bool {
        let key = (what.clone(), is_try);
        let is_new = !self.told.contains_key(&key);
        if is_new {
            self.told.insert(key, now);
        }
        is_new
    }

    fn report_problem(&mut self, problem: String, catch: &mut dyn FnMut(Caught)) {
        if !self.problems.contains(&problem) {
            self.problems.push(problem.clone());
            catch(Caught::Problem(problem));
        }
    }
}

#[cfg(test)]
mod tests {
    use rw_policy::{
        apps::{AppPattern, ListMode},
        sites::SitePattern,
    };

    use super::*;
    use crate::SimulatedPc;

    fn no_games() -> Guarded {
        let patterns = ["starhopper", "writer"].map(|name| AppPattern::parse(name).unwrap());
        let apps = AppPolicy { mode: ListMode::BlockListed, patterns: patterns.into() };
        Guarded { apps, ..Guarded::default() }
    }

    fn only_rivers(on_block: OnBlock) -> Guarded {
        let sites = SitePolicy {
            mode: ListMode::OnlyListed,
            patterns: vec![SitePattern::parse("rivers.example").unwrap()],
            keywords: vec!["game".into()],
            on_block,
        };
        Guarded { sites, ..Guarded::default() }
    }

    /// A made-up PC with somebody watching over it.
    struct Scene {
        pc: SimulatedPc,
        watcher: Watcher,
        now: Instant,
        caught: Vec<Caught>,
    }

    impl Scene {
        fn new(rules: Guarded) -> Self {
            let (pc, now) = (SimulatedPc::new(1), Instant::now());
            Self { pc, watcher: Watcher::new(rules), now, caught: Vec::new() }
        }

        /// Looks once more after this many seconds, and returns what is new.
        fn look(&mut self, seconds: u64) -> Vec<Caught> {
            self.now += Duration::from_secs(seconds);
            let caught = &mut self.caught;
            let mut catch = |more| caught.push(more);
            self.watcher.look(self.now, Timestamp::now(), &self.pc, &mut catch);
            std::mem::take(&mut self.caught)
        }

        fn open(&self) -> Vec<String> {
            InUse::programs(&self.pc).into_iter().map(|program| program.name).collect()
        }
    }

    fn stopped(name: &str) -> Caught {
        let deed = Deed::StoppedProgram(name.into());
        Caught::Stopped { deed, tried: Some(Blocked::Program(name.into())) }
    }

    fn left(site: &str, text: Option<&str>) -> Caught {
        let what = Blocked::Site(site.into());
        let deed = Deed::LeftPage { what: what.clone(), text: text.map(str::to_owned) };
        Caught::Stopped { deed, tried: Some(what) }
    }

    #[test]
    fn programs_from_before_get_a_minute_to_save() {
        let mut scene = Scene::new(no_games());
        assert_eq!(scene.open(), ["Writer", "Star Hopper"]);
        let stopping = |name: &str| {
            let deed = Deed::StoppingProgram { name: name.into(), seconds: 60 };
            Caught::Stopped { deed, tried: None }
        };
        assert_eq!(scene.look(0), [stopping("Writer"), stopping("Star Hopper")]);
        assert_eq!(scene.look(59), []);
        assert_eq!(scene.open(), ["Writer", "Star Hopper"]);
        // Writer asks whether to save, and gets a little more time for that.
        assert_eq!(scene.look(1), []);
        assert_eq!(scene.open(), ["Writer"]);
        assert_eq!(scene.look(14), []);
        assert_eq!(scene.open(), ["Writer"]);
        assert_eq!(scene.look(1), []);
        assert!(scene.open().is_empty());
    }

    #[test]
    fn programs_opened_later_go_at_once_and_the_teacher_hears_of_it() {
        let mut scene = Scene::new(no_games());
        scene.look(0);
        scene.look(60);
        scene.look(15);
        assert!(scene.open().is_empty());

        scene.pc.open_program("Star Hopper", "starhopper.exe");
        assert_eq!(scene.look(1), [stopped("Star Hopper")]);
        assert!(scene.open().is_empty());
        // Trying again and again is one try.
        for _ in 0..3 {
            scene.pc.open_program("Star Hopper", "starhopper.exe");
            assert_eq!(scene.look(1), []);
            assert!(scene.open().is_empty());
        }
        scene.pc.open_program("Star Hopper", "starhopper.exe");
        assert_eq!(scene.look(40), [stopped("Star Hopper")]);

        // One that asks something doesn't get far with that.
        scene.pc.open_program("Writer", "writer.exe");
        assert_eq!(scene.look(1), [stopped("Writer")]);
        assert_eq!((scene.look(2), scene.open()), (vec![], vec!["Writer".to_owned()]));
        assert_eq!((scene.look(1), scene.open()), (vec![], vec![]));
        scene.pc.open_program("Draw", "draw.exe");
        assert_eq!((scene.look(1), scene.open()), (vec![], vec!["Draw".to_owned()]));
    }

    #[test]
    fn a_program_that_cant_be_closed_is_a_problem_but_only_once() {
        let mut scene = Scene::new(no_games());
        scene.look(0);
        scene.pc.break_down(Some("it has more rights than the student"));
        let problems = scene.look(60);
        assert_eq!(problems.len(), 2);
        assert_eq!(
            problems[0],
            Caught::Problem("Writer can't be closed: it has more rights than the student".into())
        );
        assert_eq!(scene.look(20), []);
        // Kinder rules make it none.
        scene.pc.break_down(None);
        scene.watcher.change(Guarded::default());
        assert_eq!(scene.look(100), []);
        assert_eq!(scene.open(), ["Writer", "Star Hopper"]);
    }

    #[test]
    fn a_blocked_page_is_left_with_the_teachers_words() {
        let mut scene = Scene::new(only_rivers(OnBlock::ShowNotice("Back to the rivers!".into())));
        scene.pc.open_page("rivers.example/rhine", "The Rhine");
        assert_eq!(scene.look(1), []);
        scene.pc.open_page("https://www.starhopper.example/play", "Star Hopper");
        assert_eq!(scene.look(1), [left("starhopper.example", Some("Back to the rivers!"))]);
        let front = |scene: &Scene| scene.pc.pages()[0].address.clone().unwrap();
        assert_eq!(front(&scene), "rivers.example/rhine");
        assert_eq!(scene.look(1), []);
        // A word in the title is enough, even while the address can't be read.
        scene.pc.open_page("rivers.example/fun", "River games");
        let caught = scene.look(1);
        let Caught::Stopped { tried: Some(Blocked::Word(word)), .. } = &caught[0] else {
            panic!("{caught:?}");
        };
        assert_eq!((word.as_str(), front(&scene).as_str()), ("game", "rivers.example/rhine"));
    }

    #[test]
    fn pages_from_before_go_without_a_word_to_the_teacher() {
        let mut scene = Scene::new(only_rivers(OnBlock::Redirect("rivers.example/start".into())));
        scene.pc.open_page("starhopper.example", "Star Hopper");
        let caught = scene.look(0);
        assert!(matches!(&caught[..], [Caught::Stopped { tried: None, .. }]), "{caught:?}");
        let front = scene.pc.pages()[0].address.clone();
        assert_eq!(front.as_deref(), Some("https://rivers.example/start"));
        assert_eq!(scene.look(1), []);
        scene.pc.open_page("starhopper.example", "Star Hopper");
        assert_eq!(scene.look(60), [left("starhopper.example", None)]);
    }

    #[test]
    fn trying_again_what_was_open_when_the_rules_came_is_a_try() {
        let mut scene = Scene::new(no_games());
        scene.pc.open_program("Star Hopper", "starhopper.exe");
        let caught = scene.look(0);
        let is_told = |caught: &Caught| matches!(caught, Caught::Stopped { tried: None, .. });
        assert!(caught.iter().all(is_told), "{caught:?}");
        scene.look(60);
        scene.look(15);
        scene.pc.open_program("Star Hopper", "starhopper.exe");
        assert_eq!(scene.look(1), [stopped("Star Hopper")]);

        // The same for a page, only a moment later.
        let mut scene = Scene::new(only_rivers(OnBlock::CloseTab));
        scene.pc.open_page("starhopper.example", "Star Hopper");
        let caught = scene.look(0);
        assert!(!caught.is_empty() && caught.iter().all(is_told), "{caught:?}");
        assert_eq!(scene.look(1), []);
        scene.pc.open_page("starhopper.example", "Star Hopper");
        assert_eq!(scene.look(1), [left("starhopper.example", None)]);
    }

    #[test]
    fn a_browser_that_is_slow_isnt_hurried() {
        let mut scene = Scene::new(only_rivers(OnBlock::CloseTab));
        scene.look(0);
        scene.pc.open_page("starhopper.example", "Star Hopper");
        scene.pc.break_down(Some("it doesn't answer"));
        assert_eq!(scene.look(1).len(), 2, "what was tried, and that it didn't work");
        assert_eq!(scene.look(2), []);
        assert_eq!(scene.look(1), []);
        scene.pc.break_down(None);
        assert_eq!(scene.look(2), []);
        assert_eq!(scene.pc.pages().len(), 1);
        assert_eq!(scene.look(1), []);
        assert!(scene.pc.pages().is_empty());
    }
}
