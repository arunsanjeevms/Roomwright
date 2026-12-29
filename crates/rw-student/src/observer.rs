//! Looks at what the student is doing, in their own session, if this PC keeps notes.
//!
//! It passes on no more than may be noted. An address is cut down to that before it
//! leaves this process, and private windows are left out.

use std::{
    io,
    sync::{
        Arc,
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::Duration,
};

use rw_policy::sites::{page_address, site_name};
use rw_proto::{PageSeen, ScreenState, SiteDetail, UsageSettings};

use crate::{Platform, tally::Glance, warden::AWAY_AFTER};

const LOOK_EVERY: Duration = Duration::from_secs(5);

/// Looks on a thread of its own, for as long as it is held.
pub(crate) struct Observer(mpsc::Sender<UsageSettings>);

impl Observer {
    pub(crate) fn start(
        platform: Arc<dyn Platform>,
        mut what: UsageSettings,
        tell: impl Fn(Glance) + Send + 'static,
    ) -> io::Result<Self> {
        let (changes, changed) = mpsc::channel();
        thread::Builder::new().name("rw-observer".into()).spawn(move || {
            loop {
                if let Some(glance) = look(&*platform, &what) {
                    tell(glance);
                }
                match changed.recv_timeout(LOOK_EVERY) {
                    Ok(settings) => what = settings,
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        })?;
        Ok(Self(changes))
    }

    pub(crate) fn change(&self, what: UsageSettings) {
        let _ = self.0.send(what);
    }
}

fn look(platform: &dyn Platform, what: &UsageSettings) -> Option<Glance> {
    let status = platform.status();
    let is_there = matches!(status.screen, ScreenState::Live | ScreenState::Unavailable);
    let front = if is_there { platform.in_front() } else { None };
    let site = front.as_ref().and_then(|front| site_in(platform, front.window, what.sites));
    Some(Glance {
        user: status.user?,
        is_active: is_there && status.idle_seconds < AWAY_AFTER,
        program: front.filter(|_| what.programs).map(|front| (front.name, front.file)),
        site,
    })
}

fn site_in(
    platform: &dyn Platform,
    window: u64,
    detail: SiteDetail,
) -> Option<(String, Option<PageSeen>)> {
    if detail == SiteDetail::Nothing {
        return None;
    }
    let page = platform.page_in(window).filter(|page| !page.is_private)?;
    let address = page.address?;
    let seen = || Some(PageSeen { address: page_address(&address)?, title: page.title });
    Some((site_name(&address)?, if detail == SiteDetail::Pages { seen() } else { None }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{OpenPage, SimulatedPc};

    const NAMES: UsageSettings =
        UsageSettings { programs: true, sites: SiteDetail::Names, processes: false, keep_days: 30 };
    const PAGES: UsageSettings = UsageSettings { sites: SiteDetail::Pages, ..NAMES };

    #[test]
    fn only_what_may_be_noted_is_passed_on() {
        let pc = SimulatedPc::still(1);
        let glance = look(&pc, &PAGES).unwrap();
        assert_eq!((glance.user.as_str(), glance.is_active), ("student1", true));
        assert_eq!(glance.program, Some(("Writer".into(), "writer.exe".into())));
        assert_eq!(glance.site, None);

        pc.open_page("https://www.atlas.example/maps?user=amira#rivers", "Rivers");
        let page =
            PageSeen { address: "https://www.atlas.example/maps".into(), title: "Rivers".into() };
        let site = |what: &UsageSettings| look(&pc, what).unwrap().site;
        assert_eq!(site(&PAGES), Some(("atlas.example".into(), Some(page))));
        assert_eq!(site(&NAMES), Some(("atlas.example".into(), None)));
        let nothing = UsageSettings { sites: SiteDetail::Nothing, ..NAMES };
        assert_eq!(site(&nothing), None);
        let only_sites = UsageSettings { programs: false, ..NAMES };
        assert_eq!(look(&pc, &only_sites).unwrap().program, None);

        pc.change_page(|page| page.is_private = true);
        let glance = look(&pc, &PAGES).unwrap();
        assert_eq!(glance.site, None);
        assert_eq!(glance.program.unwrap().1, "browser.exe");
        pc.change_page(|page| {
            *page = OpenPage { is_private: false, address: None, ..page.clone() }
        });
        assert_eq!(site(&PAGES), None);
    }

    #[test]
    fn a_locked_screen_shows_nothing() {
        let pc = SimulatedPc::still(1);
        pc.change_status(|status| status.screen = ScreenState::Protected);
        let glance = look(&pc, &PAGES).unwrap();
        assert_eq!((glance.is_active, glance.program), (false, None));
        pc.change_status(|status| {
            (status.screen, status.idle_seconds) = (ScreenState::Live, AWAY_AFTER);
        });
        let glance = look(&pc, &PAGES).unwrap();
        assert!(!glance.is_active && glance.program.is_some());
        pc.change_status(|status| status.user = None);
        assert_eq!(look(&pc, &PAGES), None);
    }
}
