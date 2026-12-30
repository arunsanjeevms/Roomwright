//! A second person works on the same PC over Remote Desktop, as students do on a server.
//! Only Windows Server lets two people in at the same time.

use std::{
    fs,
    process::{Child, Command as Process},
    time::{Duration, Instant},
};

use anyhow::{Context, bail, ensure};
use rw_link::Identity;
use rw_policy::{
    apps::{AppPattern, AppPolicy, ListMode},
    ruleset::{DeviceRules, RuleSet},
    sites::{SitePattern, SitePolicy},
};
use rw_proto::{Command, Hold, Launch, Power, PowerAction, RunCommand};

use super::{ALLOWED, BLOCKED, Browsers, Lesson, Notes, eventually, output, policies, same};

const NAME: &str = "student1";
/// The same PC, but not under the address that Remote Desktop refuses.
const ADDRESS: &str = "127.0.0.2";
const CLIENT: &str = r"HKCU\Software\Microsoft\Terminal Server Client";
const SERVICE: &str = "RoomwrightStudent";

/// An account that exists only for this check, and the window through which it is used.
pub(super) struct Guest {
    window: Child,
}

fn run(program: &str, arguments: &[&str]) -> anyhow::Result<()> {
    let done = Process::new(program).args(arguments).output()?;
    // Not the arguments, because there may be a password among them.
    ensure!(done.status.success(), "{program}: {}", String::from_utf8_lossy(&done.stderr).trim());
    Ok(())
}

impl Guest {
    fn invite() -> anyhow::Result<Self> {
        let random = Identity::generate()?;
        let random: String =
            random.private_bytes().iter().take(5).map(|byte| format!("{byte:02x}")).collect();
        let password = format!("Rw1-{random}");
        run("net", &["user", NAME, &password, "/add"])?;
        run("net", &["localgroup", "Remote Desktop Users", NAME, "/add"])?;
        // The certificate that this PC has made for itself is good enough here.
        let quiet = ["/v", "AuthenticationLevelOverride", "/t", "REG_DWORD", "/d", "0", "/f"];
        run("reg", &[&["add", CLIENT][..], &quiet].concat())?;
        let user = format!(r"/user:{}\{NAME}", std::env::var("COMPUTERNAME")?);
        let server = format!("/generic:TERMSRV/{ADDRESS}");
        run("cmdkey", &[&server, &user, &format!("/pass:{password}")])?;
        let window = Process::new("mstsc")
            .args([&format!("/v:{ADDRESS}"), "/w:1024", "/h:768"])
            .spawn()
            .context("opening Remote Desktop")?;
        Ok(Self { window })
    }

    /// Whether their own settings are as they were, although they aren't signed in. Then
    /// the account goes.
    pub(super) fn say_goodbye(mut self) -> anyhow::Result<String> {
        let _ = self.window.kill();
        let _ = self.window.wait();
        let settings = format!(r"C:\Users\{NAME}\NTUSER.DAT");
        let place = r"HKU\RoomwrightCheck";
        let looked = run("reg", &["load", place, &settings]).and_then(|()| {
            let policies = format!(r"{place}\Software\Policies");
            let explorer = format!(r"{place}\Software\Microsoft\Windows\CurrentVersion\Policies");
            let mut left = output("reg", &["query", &policies, "/s"])?;
            left += &output("reg", &["query", &explorer, "/s"])?;
            run("reg", &["unload", place])?;
            Ok(left)
        });
        let _ = run("cmdkey", &[&format!("/delete:TERMSRV/{ADDRESS}")]);
        let _ = run("net", &["user", NAME, "/delete"]);
        let left = looked?;
        for word in [BLOCKED, "DisableTaskMgr", "Deny_Read"] {
            ensure!(!left.contains(word), "{word} is still there: {left}");
        }
        Ok(String::new())
    }
}

/// Whether Windows lets more than one person in.
fn is_server() -> bool {
    let place = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    output("reg", &["query", place, "/v", "InstallationType"])
        .is_ok_and(|kind| kind.contains("Server"))
}

/// What the owner of each account that is signed in may not do, by the account's number.
fn policies_of_all() -> anyhow::Result<Vec<(String, String)>> {
    let all = output("reg", &["query", "HKU"])?;
    let accounts = all.lines().map(str::trim).filter(|line| line.contains("S-1-5-21-"));
    let accounts = accounts.filter(|line| !line.ends_with("_Classes"));
    let read = |account: &str| {
        let own = output("reg", &["query", &format!(r"{account}\Software\Policies"), "/s"]);
        (account.to_owned(), own.unwrap_or_default())
    };
    Ok(accounts.map(read).collect())
}

impl Lesson<'_> {
    pub(super) async fn others(&mut self, notes: &mut Notes) {
        if !is_server() {
            println!("skip  two people at the same time: only Windows Server lets them in");
            return;
        }
        let server = self.pc;
        let came = self.second_person().await;
        let is_there = came.is_ok();
        notes.say("somebody else signs in over Remote Desktop, and has a desk", came);
        if is_there {
            let pictures = self.pictures.join("somebody-else");
            let own = std::mem::replace(&mut self.pictures, pictures);
            let _ = fs::create_dir_all(&self.pictures);
            notes
                .say("they are signed in, and their screen is live", self.see_who_is_there().await);
            notes.say("a picture of their screen", self.desktop().await);
            notes.say("eyes up is for them alone", self.eyes_up_for_one(server).await);
            notes.say("a message for them", self.message().await);
            notes.say("windows go away for their desktop", self.no_windows().await);
            notes.say("a program opens for them", self.open("notepad.exe").await);
            notes.say("typing for them, and their clipboard", self.help().await);
            notes.say("it closes", self.close("notepad.exe").await);
            notes.say("their command line", self.command_line().await);
            notes.say("they can't switch the server off", self.no_restart().await);
            notes.say("rules for them alone", self.rules_for_one(server).await);
            notes.say("they sign out, and their desk stays", self.sign_out().await);
            self.pictures = own;
        }
        self.pc = server;
    }

    async fn second_person(&mut self) -> anyhow::Result<String> {
        run("net", &["stop", SERVICE])?;
        let settings = std::env::var("ProgramData")? + r"\Roomwright\Student\student.toml";
        let text = fs::read_to_string(&settings)?;
        // Nobody else would work on this server otherwise, as far as Windows knows.
        fs::write(&settings, format!("workplaces = true\n{text}"))?;
        self.teacher.until("the PC is missed", |t, _| t.online().is_empty()).await?;
        run("net", &["start", SERVICE])?;
        self.teacher.until("it is back", |t, _| !t.online().is_empty()).await?;

        self.guest = Some(Guest::invite()?);
        let server = self.pc;
        let mut last = Ok(Duration::ZERO);
        // Windows makes a folder for a new account first, which takes a while.
        for _ in 0..4 {
            last = self
                .teacher
                .until("they have a desk", |t, _| t.online().iter().any(|pc| *pc != server))
                .await;
            if last.is_ok() {
                break;
            }
        }
        last.with_context(|| output("query", &["session"]).unwrap_or_default())?;
        let online = self.teacher.online();
        self.pc = *online.iter().find(|pc| **pc != server).context("they have gone again")?;
        let known = self.teacher.handle.settings().pc(&self.pc).cloned();
        let known = known.context("nobody knows them")?;
        ensure!(known.server == Some(server), "{known:?} doesn't belong to the server");
        ensure!(known.name.starts_with(NAME), "they are called {}", known.name);
        Ok(known.name)
    }

    async fn eyes_up_for_one(&mut self, server: rw_proto::PublicKey) -> anyhow::Result<String> {
        let words = Some("Only for you".to_owned());
        self.hold(Hold { lock_input: true, eyes_up: words }).await?;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let others = self.teacher.statuses.get(&server).is_some_and(|it| it.locked || it.eyes_up);
        let picture = self.picture("2-eyes-up").await;
        self.hold(Hold::default()).await?;
        picture?;
        ensure!(!others, "the server is held as well");
        Ok(String::new())
    }

    async fn no_restart(&self) -> anyhow::Result<String> {
        let restart = Power { action: PowerAction::Restart, seconds: 0, force: false };
        match self.ask(Command::Run(RunCommand::Power(restart))).await {
            Ok(_) => bail!("nobody refused"),
            Err(problem) => {
                let problem = problem.to_string();
                ensure!(problem.contains("server"), "{problem}");
                Ok(problem)
            }
        }
    }

    async fn rules_for_one(&mut self, server: rw_proto::PublicKey) -> anyhow::Result<String> {
        let browsers = Browsers::find()?;
        let page =
            |site: &str| format!("--no-first-run http://{site}:{}/", browsers.address.port());
        let visit = async |lesson: &Self, site: &str| {
            let launch = Launch { what: "msedge.exe".into(), arguments: page(site) };
            lesson.ask(Command::Run(RunCommand::Open(launch))).await?;
            anyhow::Ok(eventually(15, || browsers.was_asked_for(site)).await)
        };
        ensure!(visit(self, BLOCKED).await?, "the page can't be opened without rules either");
        browsers.forget();

        self.use_rules(RuleSet {
            name: "For one".into(),
            apps: AppPolicy {
                mode: ListMode::BlockListed,
                patterns: vec![AppPattern::parse("notepad.exe")?],
            },
            sites: SitePolicy {
                mode: ListMode::BlockListed,
                patterns: vec![SitePattern::parse(BLOCKED)?],
                ..SitePolicy::default()
            },
            devices: DeviceRules {
                block_usb_storage: true,
                block_task_manager: true,
                ..DeviceRules::default()
            },
            ..RuleSet::default()
        })
        .await?;
        let has_rules = || {
            let all = policies_of_all().unwrap_or_default();
            all.iter().filter(|(_, policies)| policies.contains(BLOCKED)).count() == 1
        };
        ensure!(eventually(20, has_rules).await, "{:?}", policies_of_all()?);
        same(&self.usual, &policies()).context("others notice")?;
        // This browser was open before there were rules, so it has to notice them.
        let since = Instant::now();
        while visit(self, BLOCKED).await? {
            ensure!(since.elapsed().as_secs() < 60, "their browser still opens it");
            browsers.forget();
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
        let noticed = since.elapsed().saturating_sub(Duration::from_secs(15));
        ensure!(visit(self, ALLOWED).await?, "their browser opens nothing any more");
        self.picture("7-rules").await?;

        // Whoever is at the server itself goes on as before.
        let guest = std::mem::replace(&mut self.pc, server);
        let opened = self.open("notepad.exe").await;
        let closed = self.close("notepad.exe").await;
        self.pc = guest;
        opened?;
        closed?;
        Ok(format!("their open browser knew after {noticed:.0?}"))
    }

    /// Their rules still apply then, and stay for the uninstaller.
    async fn sign_out(&mut self) -> anyhow::Result<String> {
        let leave = Power { action: PowerAction::SignOut, seconds: 0, force: true };
        self.ask(Command::Run(RunCommand::Power(leave))).await?;
        let pc = self.pc;
        let time =
            self.teacher.until("their desk is empty", |t, _| !t.online().contains(&pc)).await?;
        ensure!(self.teacher.handle.settings().pc(&pc).is_some(), "their desk has gone");
        Ok(format!("after {time:.1?}"))
    }
}
