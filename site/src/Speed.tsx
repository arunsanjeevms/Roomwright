import { type CSSProperties, useEffect, useState } from "react";

import { Count } from "./Count";
import { Icon } from "./Icon";
import { Title } from "./Title";
import { useCalm, useSeen } from "./hooks";
import { about, lines } from "./lines";
import { REPOSITORY } from "./links";
import { measured, release } from "./measured";

const PCS = Array.from({ length: 30 }, (_, index) => index);

/** The replay is this much slower. Otherwise there would be nothing to see. */
const SLOWER = 20;

const events = [
  { name: "Lock every PC", ms: measured.lock, tone: "orange" },
  { name: "Ask everyone a question", ms: measured.question, tone: "blue" },
  { name: "See every screen", ms: measured.pictures, tone: "green" },
  { name: "Connect the whole lab", ms: measured.connect, tone: "green" },
] as const;

const facts: [title: string, text: string][] = [
  [
    "No waiting for a clean-up",
    "Programs in many languages stop now and then to tidy up their memory. Rust frees memory as it goes, so nothing has to wait for that while 30 screens come in.",
  ],
  [
    "Light on old lab PCs",
    `Watching 30 students takes the console’s core ${measured.processor}% of our test PC’s processor and ${measured.memory}\u00a0MB of memory. One student’s side takes ${measured.student.processor}% and ${measured.student.memory}\u00a0MB.`,
  ],
  [
    "Whole kinds of bugs ruled out",
    "Rust’s compiler rejects most of the memory mistakes that make remote-control software dangerous. Where Windows calls need an exception, the code has to say why it is safe.",
  ],
  [
    "Built with one command",
    "You need Rust and Git to build it. No C compiler, no Visual Studio, no build server.",
  ],
];

/** What the program is made of, by lines. */
function Ingredients() {
  const [ref, seen] = useSeen<HTMLDivElement>();
  return (
    <div className="ingredients" ref={ref} data-seen={seen}>
      <div className="mix" aria-hidden="true">
        <i className="rust" style={{ flexGrow: lines.rust }} />
        <i className="slint" style={{ flexGrow: lines.slint }} />
      </div>
      <dl>
        <div className="rust">
          <dt>
            <Icon name="crab" size={26} />
            Rust
          </dt>
          <dd>
            <b>
              <Count to={lines.rust} words={about} /> lines
            </b>{" "}
            for everything it does: the teacher console, the student service, the encrypted
            connection and the installer.
          </dd>
        </div>
        <div className="slint">
          <dt>Slint</dt>
          <dd>
            <b>
              <Count to={lines.slint} words={about} /> lines
            </b>{" "}
            for how its windows look. They are turned into Rust when it is built.
          </dd>
        </div>
        <div>
          <dt>C, C++, C# and JavaScript</dt>
          <dd>
            <b>None.</b> There is no browser inside, no .NET and no other runtime to install.
          </dd>
        </div>
      </dl>
    </div>
  );
}

export function Speed() {
  const calm = useCalm();
  const [ref, seen] = useSeen<HTMLDivElement>("0px 0px -35% 0px");
  const [run, setRun] = useState({ event: 0, count: 0 });
  const [on, setOn] = useState(false);
  const event = events[run.event]!;

  // Everything starts dark for a moment, and then lights up in the measured time.
  useEffect(() => {
    if (!seen) return;
    setOn(false);
    const timer = setTimeout(() => setOn(true), calm ? 0 : 650);
    return () => clearTimeout(timer);
  }, [run, seen, calm]);

  return (
    <section className="speed" id="rust" aria-labelledby="rust-title">
      <div className="heading">
        <Title id="rust-title" text="Built completely in Rust" />
        <p data-rise>
          Programs in Rust run about as fast as those in C and C++, and its compiler rejects the
          memory mistakes behind many of the worst security holes. Software that reaches every PC in
          a school should have both, so everything Roomwright does is written in Rust.
        </p>
      </div>
      <Ingredients />
      <div className="heading">
        <Title
          as="h3"
          id="speed-title"
          text={`Thirty PCs locked in ${measured.lock} milliseconds`}
        />
        <p data-rise>
          Press a button to replay what we measured, slowed down {SLOWER} times so that you can see
          it happen.
        </p>
      </div>
      <div className="replay" ref={ref}>
        <div
          className={`cells tone-${event.tone}`}
          data-on={on}
          aria-hidden="true"
          style={{ "--total": `${event.ms * SLOWER}ms` } as CSSProperties}
        >
          {PCS.map((pc) => (
            <i key={pc} style={{ "--at": (pc * 7) % PCS.length } as CSSProperties} />
          ))}
        </div>
        <div className="replay-side">
          <p className="stopwatch">
            <Count to={event.ms} /> <span>milliseconds for all 30</span>
          </p>
          <div className="replay-buttons" role="group" aria-label="What to replay">
            {events.map(({ name }, index) => (
              <button
                key={name}
                type="button"
                className="button"
                aria-pressed={index === run.event}
                onClick={() => setRun({ event: index, count: run.count + 1 })}
              >
                <Icon name="play" size={16} />
                {name}
              </button>
            ))}
          </div>
        </div>
      </div>
      <dl className="facts">
        {facts.map(([title, text]) => (
          <div key={title} data-rise>
            <dt>{title}</dt>
            <dd>{text}</dd>
          </div>
        ))}
      </dl>
      <p className="fine">
        Measured on {measured.date} with version {release.version}: one console and 30 student
        programs with made-up screens and keyboards, all on one {measured.machine}. A real network
        adds its own delay, and drawing the console’s windows isn’t included. Run it yourself with{" "}
        <code>cargo run --release -p xtask -- e2e --students 30 --release</code>, or{" "}
        <a href={`${REPOSITORY}/blob/main/xtask/src/e2e.rs`}>read how it measures</a>.
      </p>
    </section>
  );
}
