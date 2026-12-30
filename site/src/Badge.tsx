import { Icon } from "./Icon";
import { type State, stateNames } from "./parity";

export const stateIcons: Record<State, string> = {
  proven: "desktop",
  works: "check",
  next: "download",
  built: "clock",
  planned: "plus",
};

export function Badge({ state }: { state: State }) {
  return (
    <span className={`badge badge-${state}`}>
      <Icon name={stateIcons[state]} size={14} />
      {stateNames[state]}
    </span>
  );
}
