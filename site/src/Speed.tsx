import { type CSSProperties, useEffect, useState } from "react";

import { Icon } from "./Icon";
import { useCalm, useSeen } from "./hooks";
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
    "Rust from end to end",
    "The console, the student service, the agent and the installer are all Rust. So are the windows: there is no browser hidden inside, and nothing else to install.",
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
    <section className="speed" aria-labelledby="speed-title">
      <div className="heading">
        <h2 id="speed-title">Thirty PCs locked in {measured.lock} milliseconds</h2>
        <p>
          Roomwright is written completely in Rust, and it is quick. Press a button to replay what
          we measured, slowed down {SLOWER} times so that you can see it happen.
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
            {event.ms} <span>milliseconds for all 30</span>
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
          <div key={title}>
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
