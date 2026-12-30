import { type CSSProperties, useEffect, useRef, useState } from "react";

import { useAlbum } from "./Album";
import { stateIcons } from "./Badge";
import { Count } from "./Count";
import { Gallery } from "./Gallery";
import { Icon } from "./Icon";
import { Title } from "./Title";
import { GUIDE, REPOSITORY } from "./links";
import { type Feature, type Group, type State, features, groups, stateNames } from "./parity";
import { pictureFor, pictures, picturesOf } from "./pictures";

const count = (state: State) => features.filter((feature) => feature.state === state).length;
const order = (["proven", "works", "next", "built", "planned"] as const).filter(
  (state) => count(state) > 0,
);

/** What so many features do, said after their number. */
const together: Record<State, string> = {
  proven: "work on installed PCs",
  works: "work in the practice class",
  next: "come with the next version",
  built: "are built",
  planned: "are planned",
};

const meanings: Record<State, string> = {
  proven: "tried with the installed program on Windows 11 and Windows Server",
  works: "tested, with made-up students",
  next: "tested, but not in the download yet",
  built: "waiting for a real student PC",
  planned: "not in the program yet",
};

const place = (title: string) => title.toLowerCase().replaceAll(" ", "-");

function Entry({ feature: { id, name, text, state } }: { feature: Feature }) {
  const open = useAlbum();
  const picture = pictureFor(id);
  return (
    <li className={`feature-${state}`} data-rise="stamp">
      <Icon name={stateIcons[state]} size={18} />
      <div>
        <h4>{name}</h4>
        <p>
          {text}
          {picture && (
            <>
              {" "}
              <button
                type="button"
                className="see"
                aria-label={`See it: ${name}`}
                onClick={() =>
                  open(
                    picture.file,
                    document.querySelector<HTMLElement>(
                      `.gallery [data-picture="${picture.file}"] img`,
                    ),
                  )
                }
              >
                See it
              </button>
            </>
          )}
        </p>
        {/* All of them are tested, so only the others have to say how far they are. */}
        <small className={state === "works" ? "hidden" : ""}>{stateNames[state]}</small>
      </div>
    </li>
  );
}

function Chapter({ group, shown }: { group: Group; shown: Feature[] }) {
  // Only small windows fold the list up. The styles see to that.
  const [open, setOpen] = useState(false);
  const { title, icon, guide, text } = group;
  const list = `list-${place(title)}`;
  const seen = picturesOf(title);
  return (
    <section className="chapter" id={place(title)} data-open={open}>
      <h3 data-rise="ink">
        <Icon name={icon} size={28} />
        {title}
      </h3>
      <p data-rise>
        {text}{" "}
        <a href={`${GUIDE}#${guide}`} aria-label={`How to use it: ${title}`}>
          How to use it
        </a>
      </p>
      {seen.length > 0 && <Gallery pictures={seen} of={title} />}
      <button
        type="button"
        className="button unfold"
        aria-expanded={open}
        aria-controls={list}
        onClick={() => setOpen(!open)}
      >
        {open
          ? "Fold up"
          : shown.length === 1
            ? "Show the feature"
            : `Show ${shown.length} features`}
      </button>
      <ul id={list} className="entries">
        {shown.map((feature) => (
          <Entry key={feature.id} feature={feature} />
        ))}
      </ul>
    </section>
  );
}

export function Features() {
  const [only, setOnly] = useState<State | null>(null);
  const [at, setAt] = useState(0);
  const book = useRef<HTMLDivElement>(null);

  const shown = groups
    .map((group) => ({
      group,
      shown: group.features.filter((feature) => !only || feature.state === only),
    }))
    .filter(({ shown }) => shown.length > 0);

  useEffect(() => {
    const chapters = [...(book.current?.children ?? [])];
    const watcher = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (entry.isIntersecting) setAt(chapters.indexOf(entry.target));
        }
        // Above the first one there is nothing on that line.
        if (chapters[0]!.getBoundingClientRect().top > window.innerHeight * 0.23) setAt(0);
      },
      // A line across the window, a little below the bar at the top.
      { rootMargin: "-22% 0px -77% 0px" },
    );
    chapters.forEach((chapter) => watcher.observe(chapter));
    setAt(0);
    return () => watcher.disconnect();
  }, [only]);

  return (
    <section className="features" id="features" aria-labelledby="features-title">
      <div className="heading">
        <Title id="features-title" text="Everything it does, with pictures" />
        <p data-rise>
          {features.length} features and {pictures.length} screenshots. Each picture opens in full
          size, and the arrow keys turn the pages. How far each one is comes straight from{" "}
          <a href={`${REPOSITORY}/blob/main/FEATURE_PARITY.md`}>the project’s own record</a>, where
          everything that works links to the test that proves it.
        </p>
      </div>
      <div className="progress" role="group" aria-label="Show features by state">
        {order.map((state) => (
          <button
            key={state}
            type="button"
            className={`part part-${state}`}
            data-rise="grow"
            style={{ flexGrow: count(state) }}
            aria-pressed={only === state}
            onClick={() => setOnly(only === state ? null : state)}
          >
            <Icon name={stateIcons[state]} size={18} />
            <span>
              <strong>
                <Count to={count(state)} />
              </strong>{" "}
              {together[state]}
              <small>{meanings[state]}</small>
            </span>
          </button>
        ))}
      </div>
      <div className="features-both">
        <nav
          className="rail"
          aria-label="Groups of features"
          style={{ "--at": at } as CSSProperties}
        >
          {shown.map(({ group, shown }, index) => (
            <a
              key={group.title}
              href={`#${place(group.title)}`}
              aria-current={index === at ? "true" : undefined}
            >
              <Icon name={group.icon} />
              {group.title}
              <span>{shown.length}</span>
            </a>
          ))}
          {only && (
            <button type="button" className="plain" onClick={() => setOnly(null)}>
              <Icon name="close" size={16} />
              Show all {features.length}
            </button>
          )}
        </nav>
        <div ref={book}>
          {shown.map(({ group, shown }) => (
            <Chapter key={group.title} group={group} shown={shown} />
          ))}
        </div>
      </div>
    </section>
  );
}
