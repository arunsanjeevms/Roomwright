import { useState } from "react";

import eyesUp from "./shots/eyes-up.webp";
import help from "./shots/help.webp";
import question from "./shots/question.webp";
import roomDark from "./shots/room-dark.webp";
import room from "./shots/room.webp";
import { Icon } from "./Icon";
import { useMedia } from "./hooks";
import { release } from "./measured";

interface View {
  icon: string;
  name: string;
  text: string;
  light: string;
  dark?: string;
  size: [width: number, height: number];
  alt: string;
}

const views: View[] = [
  {
    icon: "plan",
    name: "See the room",
    text: "A new picture from every desk, once a second. Click one to look closer.",
    light: room,
    dark: roomDark,
    size: [1920, 1200],
    alt: "The Roomwright console. Twenty-four desks stand in pairs with aisles between them, each showing a student’s screen. A panel on the right has the actions for everyone, and lists who needs help.",
  },
  {
    icon: "pointer",
    name: "Help one student",
    text: "Your mouse and keyboard work on their PC, and a banner tells them so.",
    light: help,
    size: [1680, 1140],
    alt: "The close-up window. The teacher has typed a remark into Amira Khan’s essay about the water cycle. A banner on the student’s screen says: Ms Okonkwo is using your mouse and keyboard.",
  },
  {
    icon: "ask",
    name: "Ask everyone",
    text: "Answers come in while they think. Copy them into a spreadsheet afterwards.",
    light: question,
    size: [1920, 1200],
    alt: "The results of a question to the class: which step of the water cycle makes clouds? Twenty of twenty-three have answered. Bars show how many chose each step, and a list shows who chose what.",
  },
  {
    icon: "eyes-up",
    name: "Get their attention",
    text: "Every screen shows your words until you give everything back.",
    light: eyesUp,
    size: [1920, 1200],
    alt: "The seating plan while every screen asks for attention. Each desk has a red sign that says Eyes up, and a bar across the top offers to give everything back.",
  },
];

const notes: [icon: string, title: string, text: string][] = [
  [
    "plan",
    "The plan is your room",
    "Drag desks to where they stand, aisles included. You find a student by where they sit, not by a PC number.",
  ],
  [
    "hand",
    "What needs you comes first",
    "Raised hands have their own list, longest wait at the top. Lost connections come right after them.",
  ],
  [
    "group",
    "Work with one, a few or everyone",
    "Choose desks the way you choose files. Groups, search and a plain grid are there for full labs.",
  ],
];

export function Tour() {
  const usual = useMedia("(prefers-color-scheme: dark)");
  const [chosen, setChosen] = useState<boolean | null>(null);
  const [at, setAt] = useState(0);
  const dark = chosen ?? usual;
  const view = views[at]!;
  return (
    <section className="tour" aria-labelledby="tour-title">
      <div className="heading">
        <h2 id="tour-title">The seating plan is the whole idea</h2>
        <p>
          This is the real console with its practice class: made-up students who write, draw, play
          and answer back. You can try all of this on your own PC.
        </p>
      </div>
      <div className="views" role="group" aria-label="What to look at">
        {views.map(({ icon, name }, index) => (
          <button
            key={name}
            type="button"
            className="view"
            aria-pressed={index === at}
            onClick={() => setAt(index)}
          >
            <Icon name={icon} size={20} />
            {name}
          </button>
        ))}
      </div>
      <figure className="window">
        <img
          key={view.name}
          src={(dark && view.dark) || view.light}
          width={view.size[0]}
          height={view.size[1]}
          loading="lazy"
          alt={view.alt}
        />
        <figcaption>
          <span aria-live="polite">{view.text}</span>
          {view.dark ? (
            <button type="button" className="plain" onClick={() => setChosen(!dark)}>
              <Icon name={dark ? "sun" : "moon"} size={18} />
              {dark ? "Show it in light colours" : "Show it in dark colours"}
            </button>
          ) : (
            <span className="version">Version {release.version}</span>
          )}
        </figcaption>
      </figure>
      <ul className="notes">
        {notes.map(([icon, title, text]) => (
          <li key={title}>
            <Icon name={icon} size={24} />
            <h3>{title}</h3>
            <p>{text}</p>
          </li>
        ))}
      </ul>
    </section>
  );
}
