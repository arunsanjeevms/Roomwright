import { Icon } from "./Icon";
import { type State, stateNames } from "./parity";

const icons: Record<State, string> = { works: "check", built: "clock", planned: "plus" };

export function Badge({ state }: { state: State }) {
  return (
    <span className={`badge badge-${state}`}>
      <Icon name={icons[state]} size={14} />
      {stateNames[state]}
    </span>
  );
}
