import { type ReactNode, useEffect, useRef, useState } from "react";

import banner from "./shots/student-banner.webp";
import eyesUp from "./shots/student-eyes-up.webp";
import panel from "./shots/student-panel.webp";
import question from "./shots/student-question.webp";
import { Badge } from "./Badge";
import { Screen } from "./Screen";
import { Title } from "./Title";
import { type State, stateOf } from "./parity";

interface Step {
  title: string;
  text: string;
  state: State;
  picture: ReactNode;
}

const steps: Step[] = [
  {
    title: "They know who can see them",
    text: "An icon near the clock is always there. It opens a panel with every teacher who can see this PC, by name. Neither can be switched off from the console.",
    state: stateOf("SEE-12"),
    picture: (
      <img
        className="on-right"
        src={panel}
        alt="The student’s panel. It names the teachers who are connected and says that one of them is looking at the screen."
      />
    ),
  },
  {
    title: "A closer look puts up a banner",
    text: "When a teacher opens the full view, takes the mouse or locks the keyboard, a banner says so across the top for as long as it lasts.",
    state: stateOf("HLP-01"),
    picture: (
      <img
        className="on-top"
        src={banner}
        alt="A banner at the top of the student’s screen: Ms Okonkwo is looking at your screen."
      />
    ),
  },
  {
    title: "Eyes up",
    text: "The teacher wants everyone’s attention. The screen goes dark with the teacher’s own words on it, and the work underneath stays exactly as it was.",
    state: stateOf("HLP-04"),
    picture: (
      <img
        className="on-all"
        src={eyesUp}
        alt="The student’s screen is dark and reads: Look at the globe, please."
      />
    ),
  },
  {
    title: "A question, answered privately",
    text: "Choices, free text or both. Only the teacher sees who answered what.",
    state: stateOf("TLK-02"),
    picture: (
      <img
        className="on-centre"
        src={question}
        alt="A question window with three choices and a field for the student’s own words."
      />
    ),
  },
  {
    title: "The console crashes. Nothing happens",
    text: "Locks belong to the connection. When the teacher’s PC crashes or drops off the network, the keyboard, the mouse and the screen come back by themselves.",
    state: stateOf("HLP-03"),
    picture: null,
  },
];

export function Student() {
  const [active, setActive] = useState(0);
  const list = useRef<HTMLOListElement>(null);

  useEffect(() => {
    const items = [...(list.current?.children ?? [])];
    const watcher = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (entry.isIntersecting) setActive(items.indexOf(entry.target));
        }
      },
      { rootMargin: "-45% 0px -45% 0px" },
    );
    items.forEach((item) => watcher.observe(item));
    return () => watcher.disconnect();
  }, []);

  return (
    <section className="student" aria-labelledby="student-title">
      <div className="heading">
        <Title id="student-title" text="The same lesson, from a student’s chair" />
        <p data-rise>
          Software that can see other people’s screens has to be fair to them. These are the windows
          a student really gets.
        </p>
      </div>
      <div className="student-both">
        <div className="monitor" aria-hidden="true">
          <div className="monitor-glass">
            <Screen work="essay" />
            {steps.map((step, index) => (
              <div key={step.title} className="layer" data-on={index === active}>
                {step.picture}
              </div>
            ))}
          </div>
          <div className="monitor-foot" />
        </div>
        <ol className="steps" ref={list}>
          {steps.map((step, index) => (
            <li key={step.title} data-on={index === active}>
              <h3>{step.title}</h3>
              <p>{step.text}</p>
              <Badge state={step.state} />
              {step.picture && <div className="step-picture">{step.picture}</div>}
            </li>
          ))}
        </ol>
      </div>
    </section>
  );
}
