import { type CSSProperties, useEffect, useRef, useState } from "react";

import { stateIcons } from "./Badge";
import { Icon } from "./Icon";
import { REPOSITORY } from "./links";
import { type Feature, type Group, type State, features, groups, stateNames } from "./parity";

const count = (state: State) => features.filter((feature) => feature.state === state).length;
const order = (["works", "next", "built", "planned"] as const).filter((state) => count(state) > 0);

const meanings: Record<State, string> = {
  works: "tested, with made-up students",
  next: "tested, but not in the download yet",
  built: "one part is missing or untested",
  planned: "not in the program yet",
};

const place = (title: string) => title.toLowerCase().replaceAll(" ", "-");

function Entry({ feature: { name, text, state } }: { feature: Feature }) {
  return (
    <li className={`feature-${state}`}>
      <Icon name={stateIcons[state]} size={18} />
      <div>
        <h4>{name}</h4>
        <p>{text}</p>
        {/* Most of them work, so only the others have to say how far they are. */}
        <small className={state === "works" ? "hidden" : ""}>{stateNames[state]}</small>
      </div>
    </li>
  );
}

function Chapter({ group, shown }: { group: Group; shown: Feature[] }) {
  // Only small windows fold the list up. The styles see to that.
  const [open, setOpen] = useState(false);
  const { title, icon, text } = group;
  const list = `list-${place(title)}`;
  return (
    <section className="chapter" id={place(title)} data-open={open}>
      <h3>
        <Icon name={icon} size={28} />
        {title}
      </h3>
      <p>{text}</p>
      <button
        type="button"
        className="button unfold"
        aria-expanded={open}
        aria-controls={list}
        onClick={() => setOpen(!open)}
      >
        {open ? "Fold up" : shown.length === 1 ? "Show the feature" : `Show ${shown.length} features`}
      </button>
      <ul id={list}>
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
        <h2 id="features-title">Everything it does, and how far it is</h2>
        <p>
          {features.length} features, and Roomwright is still growing. How far each one is comes
          straight from{" "}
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
            style={{ flexGrow: count(state) }}
            aria-pressed={only === state}
            onClick={() => setOnly(only === state ? null : state)}
          >
            <Icon name={stateIcons[state]} size={18} />
            <span>
              <strong>{count(state)}</strong> {stateNames[state].toLowerCase()}
              <small>{meanings[state]}</small>
            </span>
          </button>
        ))}
      </div>
      <div className="features-both">
        <nav className="rail" aria-label="Groups of features" style={{ "--at": at } as CSSProperties}>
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
