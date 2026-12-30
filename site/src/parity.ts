import source from "../../FEATURE_PARITY.md?raw";
import { chapters, explained } from "./explained";

export type State = "proven" | "works" | "next" | "built" | "planned";

export interface Feature {
  id: string;
  name: string;
  text: string;
  state: State;
}

export interface Group {
  title: string;
  icon: string;
  /** The name of its chapter in the guide. */
  guide: string;
  text: string;
  features: Feature[];
}

const states: Record<string, State> = {
  Planned: "planned",
  Built: "built",
  Next: "next",
  Tested: "works",
  Device: "proven",
};

function wordsFor<T>(words: Record<string, T>, what: string): T {
  const found = words[what];
  if (!found) throw new Error(`nothing explains ${what}`);
  return found;
}

/** The project's own list, so this page can't promise more than is there, or forget anything. */
export const groups: Group[] = source
  .split(/^## /m)
  .slice(1)
  .map((section) => {
    const [title = "", ...lines] = section.split("\n");
    const features = lines.flatMap((line) => {
      const [, id, name, , status] = line.split("|").map((cell) => cell.trim());
      const state = states[status ?? ""];
      return id && name && state ? [{ id, name, text: wordsFor(explained, id), state }] : [];
    });
    return { title: title.trim(), features };
  })
  .filter((group) => group.features.length > 0)
  .map((group) => ({ ...group, ...wordsFor(chapters, group.title) }));

export const features = groups.flatMap((group) => group.features);

export const stateNames: Record<State, string> = {
  proven: "Works on installed PCs",
  works: "Works in the practice class",
  next: "In the next version",
  built: "Still being tested",
  planned: "Planned",
};

/** How far a set of features is: as far as the one furthest behind. */
export function stateOf(...ids: string[]): State {
  const found = ids.map((id) => {
    const feature = features.find((feature) => feature.id === id);
    if (!feature) throw new Error(`there is no feature ${id}`);
    return feature.state;
  });
  const furthestBehind: State[] = ["planned", "built", "next", "works"];
  return furthestBehind.find((state) => found.includes(state)) ?? "proven";
}
