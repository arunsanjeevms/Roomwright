import { useState } from "react";

import roomDark from "./shots/room-dark.webp";
import room from "./shots/room.webp";
import { Icon } from "./Icon";
import { useMedia } from "./hooks";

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
  const dark = chosen ?? usual;
  return (
    <section className="tour" aria-labelledby="tour-title">
      <div className="heading">
        <h2 id="tour-title">The seating plan is the whole idea</h2>
        <p>
          This is the real console with a made-up class. Only desks you can see send pictures, so
          zooming out costs nothing.
        </p>
      </div>
      <figure className="window">
        <img
          src={dark ? roomDark : room}
          width="1280"
          height="800"
          loading="lazy"
          alt="The Roomwright console. Twenty-four desks stand in pairs with aisles between them, each showing a student’s screen. A panel on the right lists who needs help: Priya Nair has a hand up and Femi Adeyemi has lost the connection."
        />
        <figcaption>
          <span>Screenshot of version 0.1.0</span>
          <button type="button" className="plain" onClick={() => setChosen(!dark)}>
            <Icon name={dark ? "sun" : "moon"} size={18} />
            {dark ? "Show it in light colours" : "Show it in dark colours"}
          </button>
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
