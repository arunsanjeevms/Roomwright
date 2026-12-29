import { useEffect, useState } from "react";

import { Badge } from "./Badge";
import { Icon } from "./Icon";
import { Screen } from "./Screen";
import { Title } from "./Title";
import { useCalm, useSeen } from "./hooks";
import { stateOf } from "./parity";

type PartName = "memory" | "graphics" | "mouse";

interface Part {
  icon: string;
  button: string;
  /** What the console calls it. */
  what: string;
  badge: string;
  kind: string;
  model: string;
  serial: string;
  lastThere: string;
  noticed: string;
  /** What inside a PC can only be taken out while it's off. */
  overnight: boolean;
}

const parts: Record<PartName, Part> = {
  memory: {
    icon: "memory",
    button: "Memory",
    what: "8 GB of memory",
    badge: "Memory missing",
    kind: "Memory, 8 GB, DIMM B1",
    model: "Halden DDR4-3200",
    serial: "4C19E07B",
    lastThere: "yesterday at 15:42",
    noticed: "today at 08:31",
    overnight: true,
  },
  graphics: {
    icon: "chip",
    button: "Graphics card",
    what: "A graphics card",
    badge: "Graphics card missing",
    kind: "Graphics card",
    model: "Orbex G210",
    serial: "",
    lastThere: "yesterday at 15:42",
    noticed: "today at 08:31",
    overnight: true,
  },
  mouse: {
    icon: "mouse",
    button: "Mouse",
    what: "A mouse",
    badge: "Mouse missing",
    kind: "Mouse",
    model: "Tapwell M10",
    serial: "TW-88213",
    lastThere: "today at 10:12",
    noticed: "",
    overnight: false,
  },
};
const names = Object.keys(parts) as PartName[];

/** "leaving" is the night in which it happens, or the moment for something that is plugged in. */
type Phase = "there" | "leaving" | "gone" | "back";

const LEAVING = 2600;
const FIRST_LOOK = 1500;

export function Missing() {
  const calm = useCalm();
  const [ref, seen] = useSeen<HTMLDivElement>("0px 0px -35% 0px");
  const [taken, setTaken] = useState<PartName>("memory");
  const [phase, setPhase] = useState<Phase>("there");
  const [touched, setTouched] = useState(false);
  const part = parts[taken];

  // It happens once by itself. After that it's the visitor's turn.
  useEffect(() => {
    if (!seen || touched || phase !== "there") return;
    const timer = setTimeout(() => setPhase("leaving"), calm ? 0 : FIRST_LOOK);
    return () => clearTimeout(timer);
  }, [seen, touched, phase, calm]);

  useEffect(() => {
    if (phase !== "leaving") return;
    const timer = setTimeout(() => setPhase("gone"), calm ? 0 : LEAVING);
    return () => clearTimeout(timer);
  }, [phase, taken, calm]);

  const take = (name: PartName) => {
    setTouched(true);
    setTaken(name);
    setPhase("leaving");
  };

  const isOff = phase === "leaving" && part.overnight;
  const isAway = phase === "leaving" || phase === "gone";

  return (
    <section className="missing" id="missing" aria-labelledby="missing-title">
      <div className="heading">
        <Title id="missing-title" text="Take a part out, and the alarm goes off" />
        <p data-rise>
          Every student PC knows what it is made of: memory, drives, graphics card, screens,
          keyboard and mouse. It checks every 20 seconds and at every start. When something is gone,
          the console tells you what, from which PC, since when, and who was signed in.
        </p>
        <p className="missing-state">
          <Badge state={stateOf("MAN-12")} />
        </p>
      </div>

      <div className="missing-both" data-rise ref={ref} data-phase={phase} data-part={taken}>
        <div className="workshop">
          <Pc off={isOff} />
          <p className="clock" data-night={isOff}>
            {isOff ? "The same evening" : phase === "leaving" ? "During the lesson" : "In the lab"}
          </p>
        </div>

        <div className="console">
          <div className="console-head">
            <p className="console-calm">
              <Icon name="plan" size={22} />
              Room 4, on the teacher’s PC
            </p>
            <div className="console-alarm" data-on={phase === "gone"}>
              <span className="bell">
                <Icon name="warning" size={22} />
              </span>
              {/* The console's own words. */}
              <p>
                {part.what} is missing from LAB-21: last there {part.lastThere}
                {part.noticed && `, gone ${part.noticed}`}. uma.berg was signed in.
              </p>
            </div>
          </div>
          <div className="console-room">
            <div className="console-desk" data-gone={phase === "gone"}>
              <span className="glass">
                {isOff ? <span className="asleep">Off</span> : <Screen work="sheet" />}
              </span>
              <span className="console-name">
                LAB-21
                {phase === "gone" && (
                  <span className="gone-badge">
                    <Icon name="warning" size={14} />
                    {part.badge}
                  </span>
                )}
              </span>
            </div>
            {phase === "gone" ? (
              <dl className="record">
                {[
                  ["Part", part.model],
                  ["Kind", part.kind],
                  ["Serial number", part.serial || "none"],
                  ["Last there", part.lastThere],
                  ["Noticed", part.noticed || "within half a minute"],
                  ["Last signed in", "uma.berg"],
                ].map(([name, value]) => (
                  <div key={name}>
                    <dt>{name}</dt>
                    <dd>{value}</dd>
                  </div>
                ))}
              </dl>
            ) : (
              <p className="all-there" data-off={isAway}>
                <Icon name={isAway ? "clock" : "check"} size={22} />
                {phase === "back"
                  ? `${part.button} is back in its place. That is on record too.`
                  : isOff
                    ? "LAB-21 is switched off. It checks its parts as soon as it starts."
                    : phase === "leaving"
                      ? "LAB-21 is looking again, to be sure."
                      : "Everything is in its place."}
              </p>
            )}
          </div>
        </div>

        <div className="take" role="group" aria-label="Take something out of the PC">
          <span className="take-label">Take out</span>
          {names.map((name) => (
            <button
              key={name}
              type="button"
              className="button small"
              aria-pressed={isAway && taken === name}
              disabled={phase === "leaving"}
              onClick={() => take(name)}
            >
              <Icon name={parts[name].icon} size={18} />
              {parts[name].button}
            </button>
          ))}
          <button
            type="button"
            className="button small"
            disabled={phase !== "gone"}
            onClick={() => {
              setTouched(true);
              setPhase("back");
            }}
          >
            Put it back
          </button>
        </div>
        <p className="hidden" aria-live={touched ? "polite" : "off"}>
          {phase === "gone" && `Alarm: ${part.what} is missing from LAB-21.`}
          {phase === "back" && `${part.button} is back.`}
        </p>
      </div>

      <ul className="missing-notes">
        <li data-rise>
          <h3>Found by its serial number</h3>
          <p>
            If the part turns up in another of your PCs, the console says in which one. The whole
            list can be searched, and saved as a table for the school’s records or the police.
          </p>
        </li>
        <li data-rise>
          <h3>Whole PCs, too</h3>
          <p>
            A PC that hasn’t connected for days, while the others have, is on the same page, with
            the last time anybody saw it.
          </p>
        </li>
        <li data-rise>
          <h3>A lead, not a verdict</h3>
          <p>
            It names whoever was signed in last. That isn’t proof, so ask before you blame. Students
            can read on their PC that its parts are watched.
          </p>
        </li>
      </ul>
    </section>
  );
}

/** An open PC, seen from the side. Drawn, like everything that has students in it here. */
function Pc({ off }: { off: boolean }) {
  return (
    <svg className="pc" viewBox="0 0 520 400" data-off={off} aria-hidden="true">
      <path className="table" d="M10 372h500" />
      <rect className="case" x="60" y="34" width="300" height="338" rx="8" />
      <rect className="inside" x="74" y="48" width="236" height="296" rx="3" />
      {/* The front, with its lamp. */}
      <path className="edge" d="M322 34v338M334 62h14M334 72h14M334 82h14" />
      <circle className="lamp" cx="341" cy="108" r="5" />
      <rect className="board" x="88" y="60" width="172" height="196" rx="3" />
      <path
        className="tracks"
        d="M100 150h34l10 10h30M100 158h30l10 10h34M150 60v14M160 60v14M196 142v26l-12 12M206 142v30M100 232h20l8-8h70"
      />
      {/* The processor under its fan. */}
      <rect className="metal" x="100" y="76" width="68" height="68" rx="4" />
      <circle className="hub" cx="134" cy="110" r="29" />
      <g className="fan">
        {[0, 60, 120, 180, 240, 300].map((turn) => (
          <path
            key={turn}
            transform={`rotate(${turn} 134 110)`}
            d="M134 110c-3-10 0-20 9-25 5 9 1 19-9 25z"
          />
        ))}
        <circle cx="134" cy="110" r="6" />
      </g>
      {/* Two slots for memory. */}
      {[190, 214].map((x) => (
        <g key={x} className="slot">
          <rect x={x} y="68" width="14" height="82" rx="2" />
          <path d={`M${x} 68h14M${x} 150h14`} />
        </g>
      ))}
      <Module x={190} />
      <rect className="empty empty-memory" x="209" y="62" width="24" height="94" rx="4" />
      <g className="part part-memory">
        <Module x={214} />
      </g>
      {/* The graphics card. */}
      <rect className="slot-flat" x="96" y="186" width="150" height="8" rx="2" />
      <rect className="empty empty-graphics" x="82" y="178" width="176" height="46" rx="4" />
      <g className="part part-graphics">
        <rect className="card" x="86" y="184" width="164" height="34" rx="3" />
        <rect className="card-line" x="96" y="191" width="96" height="20" rx="2" />
        <circle className="card-fan" cx="222" cy="201" r="11" />
        <path className="contacts" d="M110 184v-4h84v4" />
      </g>
      {/* The power supply, and a drive. */}
      <rect className="metal" x="88" y="276" width="104" height="58" rx="3" />
      <path className="edge" d="M98 290h50M98 300h50M98 310h50M98 320h50" />
      <rect className="metal" x="214" y="284" width="84" height="50" rx="3" />
      <rect className="label" x="222" y="292" width="44" height="26" rx="1" />
      <path className="cord" d="M192 296c14 0 8 16 22 16M176 276c0-12 66-4 66-22" />
      {/* The mouse, at the end of its cable. */}
      <rect className="empty empty-mouse" x="425" y="330" width="62" height="44" rx="8" />
      <g className="part part-mouse">
        <path className="cord" d="M362 340c30 0 22 20 44 20s16-8 28-8" />
        <path className="mouse" d="M432 370v-4c0-16 12-28 26-28s24 12 24 28v4z" />
        <path className="edge" d="M452 339v10" />
      </g>
    </svg>
  );
}

function Module({ x }: { x: number }) {
  return (
    <g className="module">
      <rect className="module-board" x={x + 1} y="64" width="12" height="90" rx="1.5" />
      {[70, 88, 112, 130].map((y) => (
        <rect key={y} className="module-chip" x={x + 3.5} y={y} width="7" height="14" rx="1" />
      ))}
    </g>
  );
}
