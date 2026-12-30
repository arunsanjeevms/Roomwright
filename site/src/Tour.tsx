import { type CSSProperties, useEffect, useRef, useState } from "react";

import { useAlbum } from "./Album";
import { Badge } from "./Badge";
import { Icon } from "./Icon";
import { Title } from "./Title";
import { useCalm, useMedia } from "./hooks";
import { release } from "./measured";
import { type Picture, pictureOf, pictures } from "./pictures";

interface View {
  icon: string;
  name: string;
  text: string;
  picture: Picture;
  /** Where the camera goes, in pixels, if the picture isn't of a dialog. */
  closer?: [left: number, top: number, width: number];
}

const views: View[] = [
  {
    icon: "plan",
    name: "See the room",
    text: "A new picture from every desk, once a second. Click one to look closer.",
    picture: pictureOf("room"),
    closer: [720, 450, 1200],
  },
  {
    icon: "pointer",
    name: "Help one student",
    text: "Your mouse and keyboard work on their PC, and a banner tells them so.",
    picture: pictureOf("help"),
    closer: [380, 480, 960],
  },
  {
    icon: "ask",
    name: "Ask everyone",
    text: "Answers come in while they think. Copy them into a spreadsheet afterwards.",
    picture: pictureOf("question-answers"),
  },
  {
    icon: "eyes-up",
    name: "Get their attention",
    text: "Every screen shows your words until you give everything back.",
    picture: pictureOf("eyes-up"),
    closer: [0, 170, 1150],
  },
  {
    icon: "share",
    name: "Show your screen",
    text: "Your slides are on every desk, and you see who has closed them.",
    picture: pictureOf("share-bar"),
    closer: [0, 130, 1150],
  },
  {
    icon: "files",
    name: "Hand out files",
    text: "Drop worksheets on the class. A PC that is away gets them when it’s back.",
    picture: pictureOf("hand-out-moving"),
  },
  {
    icon: "rules",
    name: "Set the rules",
    text: "Block games for this lesson, or allow only the pages it needs.",
    picture: pictureOf("rules-board"),
    closer: [720, 450, 1200],
  },
  {
    icon: "programs",
    name: "Tidy up programs",
    text: "What is open, and on how many PCs. Close one of them everywhere.",
    picture: pictureOf("programs"),
  },
  {
    icon: "record",
    name: "Record a lesson",
    text: "Watch it again at any point. A screen that stands still takes up no space.",
    picture: pictureOf("watch-recording"),
    closer: [0, 500, 960],
  },
  {
    icon: "report",
    name: "Look back",
    text: "Which programs the class used and for how long, if your school allows the notes.",
    picture: pictureOf("reports-programs"),
    closer: [0, 90, 1100],
  },
  {
    icon: "chip",
    name: "Know every PC",
    text: "What each PC is, what is on it, and which drives are nearly full.",
    picture: pictureOf("pc-report"),
  },
  {
    icon: "power",
    name: "Switch the lab off",
    text: "Everyone gets a countdown to save their work, and you can call it off.",
    picture: pictureOf("leaving"),
    closer: [0, 130, 1150],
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

/** Moves in on the part that matters, as shares of the picture. */
function camera({ picture: { focus, size }, closer }: View): CSSProperties {
  const [width, height] = size;
  const target = closer ? [closer[0] / width, closer[1] / height, closer[2] / width] : focus;
  if (!target) return {};
  const [left, top, wide] = target as [number, number, number];
  const along = (start: number, share: number) =>
    share < 1 ? Math.min(Math.max(start / (1 - share), 0), 1) : 0.5;
  return {
    "--closer": Math.min(1 / wide, 1.9),
    transformOrigin: `${along(left, wide) * 100}% ${along(top, wide) * 100}%`,
  } as CSSProperties;
}

export function Tour() {
  const calm = useCalm();
  const usual = useMedia("(prefers-color-scheme: dark)");
  const open = useAlbum();
  const [chosen, setChosen] = useState<boolean | null>(null);
  const [at, setAt] = useState(0);
  const [touring, setTouring] = useState(true);
  const [inSight, setInSight] = useState(false);
  const place = useRef<HTMLDivElement>(null);
  const buttons = useRef<HTMLDivElement>(null);
  const dark = chosen ?? usual;
  const view = views[at]!;
  const { picture, text } = view;
  const look = (dark && picture.dark) || picture.light;

  // It only goes on while somebody can see it.
  useEffect(() => {
    const watcher = new IntersectionObserver(
      (entries) => setInSight(entries.at(-1)!.isIntersecting),
      { threshold: 0.35 },
    );
    watcher.observe(place.current!);
    return () => watcher.disconnect();
  }, []);

  // In small windows the buttons are a row that is wider than the window.
  useEffect(() => {
    const row = buttons.current!;
    const button = row.children[at] as HTMLElement;
    row.scrollTo({ left: button.offsetLeft - (row.clientWidth - button.clientWidth) / 2 });
  }, [at]);

  // So that the next one is there in time.
  useEffect(() => {
    if (!inSight) return;
    const next = views[(at + 1) % views.length]!.picture;
    new Image().src = (dark && next.dark ? next.dark : next.light).large;
  }, [at, dark, inSight]);

  return (
    <section className="tour" id="tour" aria-labelledby="tour-title">
      <div className="heading">
        <Title id="tour-title" text="The seating plan is the whole idea" />
        <p data-rise>
          This is the real console with its practice class: made-up students who write, draw, play
          and answer back. You can try it on your own PC, except for what is marked for the next
          version.
        </p>
      </div>
      <div
        ref={place}
        className="tour-both"
        data-tour={calm || !touring ? "off" : inSight ? "on" : "held"}
      >
        <div className="views" ref={buttons} role="group" aria-label="What to look at">
          {views.map(({ icon, name }, index) => (
            <button
              key={name}
              type="button"
              className="view"
              data-rise
              aria-pressed={index === at}
              onClick={() => {
                setTouring(false);
                setAt(index);
              }}
            >
              <Icon name={icon} size={20} />
              {name}
              {index === at && touring && !calm && (
                <i className="view-time" onAnimationEnd={() => setAt((at + 1) % views.length)} />
              )}
            </button>
          ))}
        </div>
        <figure className="window">
          <button
            type="button"
            className="window-glass"
            data-picture={picture.file}
            aria-label={`${picture.title}. Open the screenshot`}
            onClick={(event) => {
              setTouring(false);
              open(picture.file, event.currentTarget.querySelector("img"));
            }}
          >
            <img
              key={picture.file}
              src={look.large}
              width={picture.size[0]}
              height={picture.size[1]}
              style={camera(view)}
              loading="lazy"
              alt={picture.alt}
            />
          </button>
          <figcaption>
            <span aria-live={touring ? "off" : "polite"}>{text}</span>
            {picture.state !== "works" && picture.state !== "proven" ? (
              <Badge state={picture.state} />
            ) : (
              <span className="version">Version {release.version}</span>
            )}
            {picture.dark && (
              <button
                type="button"
                className="plain"
                aria-label={dark ? "Show it in light colours" : "Show it in dark colours"}
                onClick={() => setChosen(!dark)}
              >
                <Icon name={dark ? "sun" : "moon"} size={18} />
              </button>
            )}
            {!calm && (
              <button
                type="button"
                className="plain"
                aria-label={touring ? "Pause the tour" : "Play the tour"}
                onClick={() => setTouring(!touring)}
              >
                <Icon name={touring ? "pause" : "play"} size={18} />
              </button>
            )}
            <button
              type="button"
              className="button small all-pictures"
              onClick={(event) =>
                open(picture.file, event.currentTarget.closest("figure")?.querySelector("img"))
              }
            >
              All {pictures.length} screenshots
            </button>
          </figcaption>
        </figure>
      </div>
      <ul className="notes">
        {notes.map(([icon, title, text]) => (
          <li key={title} data-rise>
            <Icon name={icon} size={24} />
            <h3>{title}</h3>
            <p>{text}</p>
          </li>
        ))}
      </ul>
    </section>
  );
}
