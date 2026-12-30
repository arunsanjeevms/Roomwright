import { type CSSProperties, useEffect, useState } from "react";

import { Badge } from "./Badge";
import { Icon } from "./Icon";
import { Screen, type Work } from "./Screen";
import { useCalm, useSeen } from "./hooks";
import { type State, stateOf } from "./parity";

const students: [name: string, work: Work, answer: number][] = [
  ["Amira", "essay", 1],
  ["Ben", "essay", 1],
  ["Chloé", "web", 1],
  ["Dev", "sheet", 0],
  ["Ella", "essay", 1],
  ["Grace", "web", 2],
  ["Hugo", "drawing", 1],
  ["Imani", "essay", 1],
  ["Jonas", "graph", 1],
  ["Kira", "drawing", 1],
  ["Olivia", "code", 0],
  ["Priya", "essay", 1],
];
const COLUMNS = 4;
const answers = ["Evaporation", "Condensation", "Rain"];

type Mode = "live" | "eyes" | "lock" | "ask";

const modes: { mode: Mode; icon: string; name: string; says: string; state: State }[] = [
  {
    mode: "live",
    icon: "look",
    name: "Live pictures",
    says: "A new picture from every desk, once a second.",
    state: stateOf("SEE-01"),
  },
  {
    mode: "eyes",
    icon: "eyes-up",
    name: "Eyes up",
    says: "Every screen asks for attention, in your words.",
    state: stateOf("HLP-04"),
  },
  {
    mode: "lock",
    icon: "protected",
    name: "Lock keyboards",
    says: "Hands off until you let go. If the console closes, the keys come back.",
    state: stateOf("HLP-03"),
  },
  {
    mode: "ask",
    icon: "ask",
    name: "Ask a question",
    says: "“Water vapour cools and forms clouds. What is that called?”",
    state: stateOf("TLK-02"),
  },
];
const TOUR_STEP = 4200;

/** How long a wave from the teacher's desk takes to get here. */
function delay(index: number) {
  const column = index % COLUMNS;
  const row = Math.floor(index / COLUMNS);
  const distance = Math.hypot(column - (COLUMNS - 1) / 2, 2.4 - row);
  return Math.round(distance * 130);
}

export function Room() {
  const calm = useCalm();
  const [ref, seen] = useSeen<HTMLDivElement>();
  const [mode, setMode] = useState<Mode>("live");
  const [touring, setTouring] = useState(true);
  const [chosen, setChosen] = useState<number | null>(null);
  const runs = touring && !calm && seen && chosen === null;

  useEffect(() => {
    if (!runs) return;
    const timer = setInterval(() => {
      setMode((mode) => {
        const at = modes.findIndex((other) => other.mode === mode);
        return modes[(at + 1) % modes.length]!.mode;
      });
    }, TOUR_STEP);
    return () => clearInterval(timer);
  }, [runs]);

  const now = modes.find((other) => other.mode === mode)!;
  const student = chosen === null ? null : students[chosen]!;

  return (
    <div className="room" ref={ref} data-mode={mode}>
      <div className="room-board">
        <ul className="desks" aria-label="A model classroom with twelve students">
          {students.map(([name, work, answer], index) => (
            <li key={name} style={{ "--wave": `${delay(index)}ms` } as CSSProperties}>
              <button
                type="button"
                className="desk"
                onClick={() => {
                  setTouring(false);
                  setChosen(index);
                }}
                aria-label={`Look at ${name}’s screen`}
              >
                <span className="glass">
                  <Screen work={work} />
                  <span className="cover cover-eyes">
                    <Icon name="eyes-up" size={26} />
                  </span>
                  <span className="cover cover-lock">
                    <Icon name="protected" size={22} />
                  </span>
                  <span className="cover cover-ask" data-right={answer === 1}>
                    {"ABC"[answer]}
                  </span>
                </span>
                <span className="desk-name">{name}</span>
              </button>
            </li>
          ))}
        </ul>

        {student && chosen !== null && (
          <div
            className="closeup"
            style={
              {
                "--from-x": `${((chosen % COLUMNS) + 0.5) * (100 / COLUMNS)}%`,
                "--from-y": `${(Math.floor(chosen / COLUMNS) + 0.5) * (100 / 3)}%`,
              } as CSSProperties
            }
          >
            <p className="closeup-banner">
              <Icon name="look" size={18} />
              Ms Okonkwo is looking at this screen
            </p>
            <Screen work={student[1]} />
            <div className="closeup-foot">
              <span>{student[0]} sees that banner the whole time.</span>
              <button
                type="button"
                className="button small"
                autoFocus
                onClick={() => setChosen(null)}
              >
                Back to the room
              </button>
            </div>
          </div>
        )}
      </div>

      <div className="tray">
        <div className="tray-buttons" role="group" aria-label="What the teacher does">
          {modes.map(({ mode: other, icon, name }) => (
            <button
              key={other}
              type="button"
              className={`marker marker-${other}`}
              aria-pressed={mode === other}
              onClick={() => {
                setTouring(false);
                setChosen(null);
                setMode(other);
              }}
            >
              <Icon name={icon} size={18} />
              {name}
            </button>
          ))}
        </div>
        <div className="tray-says">
          <p aria-live={touring ? "off" : "polite"}>
            {now.says}{" "}
            {now.state !== "works" && now.state !== "proven" && <Badge state={now.state} />}
          </p>
          {mode === "ask" && <Tally />}
          {!calm && (
            <button
              type="button"
              className="plain"
              onClick={() => {
                setChosen(null);
                setTouring(!touring);
              }}
              aria-label={touring ? "Pause the tour" : "Play the tour"}
            >
              <Icon name={touring ? "pause" : "play"} size={18} />
            </button>
          )}
        </div>
      </div>
    </div>
  );
}

function Tally() {
  const counts = answers.map((_, at) => students.filter(([, , answer]) => answer === at).length);
  return (
    <dl className="tally">
      {answers.map((answer, index) => (
        <div key={answer}>
          <dt>
            {"ABC"[index]} {answer}
          </dt>
          <dd>
            <span
              className="tally-bar"
              style={{ "--share": counts[index]! / students.length } as CSSProperties}
            />
            {counts[index]}
          </dd>
        </div>
      ))}
    </dl>
  );
}
