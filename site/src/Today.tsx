import { useState } from "react";

import { Badge, stateIcons } from "./Badge";
import { Icon } from "./Icon";
import { REPOSITORY } from "./links";
import { type State, features, groups, stateNames } from "./parity";

const count = (state: State) => features.filter((feature) => feature.state === state).length;
const order = (["works", "next", "built", "planned"] as const).filter((state) => count(state) > 0);

const meanings: Record<State, string> = {
  works: "tested, with made-up students",
  next: "tested, but not in the download yet",
  built: "one part is missing or untested",
  planned: "not started",
};

export function Today() {
  const [only, setOnly] = useState<State | null>(null);
  return (
    <section className="today" id="today" aria-labelledby="today-title">
      <div className="heading">
        <h2 id="today-title">What works today, and what doesn’t yet</h2>
        <p>
          Roomwright is in development. This list comes straight from{" "}
          <a href={`${REPOSITORY}/blob/main/FEATURE_PARITY.md`}>the project’s own record</a>, where
          every working feature links to the test that proves it.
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
            <strong>{count(state)}</strong> {stateNames[state].toLowerCase()}
            <small>{meanings[state]}</small>
          </button>
        ))}
      </div>
      {only && (
        <p className="only">
          Showing only what is marked <Badge state={only} />
          <button type="button" className="plain" onClick={() => setOnly(null)}>
            <Icon name="close" size={16} />
            Show everything
          </button>
        </p>
      )}
      <div className="groups">
        {groups.map(({ title, features }) => {
          const shown = features.filter((feature) => !only || feature.state === only);
          if (shown.length === 0) return null;
          return (
            <section key={title}>
              <h3>{title}</h3>
              <ul>
                {shown.map((feature) => (
                  <li key={feature.id} className={`feature-${feature.state}`}>
                    <Icon name={stateIcons[feature.state]} size={16} />
                    <span>
                      <span className="hidden">{stateNames[feature.state]}: </span>
                      {feature.name}
                    </span>
                  </li>
                ))}
              </ul>
            </section>
          );
        })}
      </div>
    </section>
  );
}
