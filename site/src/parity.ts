import source from "../../FEATURE_PARITY.md?raw";

export type State = "works" | "built" | "planned";

export interface Feature {
  id: string;
  name: string;
  state: State;
}

export interface Group {
  title: string;
  features: Feature[];
}

const states: Record<string, State> = {
  Planned: "planned",
  Built: "built",
  Tested: "works",
  Device: "works",
};

/** The project's own list, so this page can't promise more than is there. */
export const groups: Group[] = source
  .split(/^## /m)
  .slice(1)
  .map((section) => {
    const [title = "", ...lines] = section.split("\n");
    const features = lines.flatMap((line) => {
      const [, id, name, , status] = line.split("|").map((cell) => cell.trim());
      const state = states[status ?? ""];
      return id && name && state ? [{ id, name, state }] : [];
    });
    return { title: title.trim(), features };
  })
  .filter((group) => group.features.length > 0);

export const features = groups.flatMap((group) => group.features);

export const stateNames: Record<State, string> = {
  works: "Works now",
  built: "Half built",
  planned: "Planned",
};

/** How far a set of features is: as far as the one furthest behind. */
export function stateOf(...ids: string[]): State {
  const found = ids.map((id) => {
    const feature = features.find((feature) => feature.id === id);
    if (!feature) throw new Error(`there is no feature ${id}`);
    return feature.state;
  });
  return found.includes("planned") ? "planned" : found.includes("built") ? "built" : "works";
}
