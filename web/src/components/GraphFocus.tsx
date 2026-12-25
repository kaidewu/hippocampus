import { useId } from "react";
import type { Reach } from "../lib/graphFocus";

const REACHES: [Reach, string][] = [[1, "1 step"], [2, "2 steps"], [3, "3 steps"], ["group", "Connected group"]];

interface Props {
  name: string;
  reach: Reach;
  onReach: (reach: Reach) => void;
  onLeave: () => void;
}

export function GraphFocus({ name, reach, onReach, onLeave }: Props) {
  const group = useId();
  return (
    <div className="graph-focus">
      <fieldset>
        <legend>Around {name}</legend>
        {REACHES.map(([value, label]) => (
          <label key={value} className="graph-filter">
            <input type="radio" name={group} checked={reach === value} onChange={() => onReach(value)} />
            {label}
          </label>
        ))}
      </fieldset>
      <button type="button" onClick={onLeave}>Leave focus</button>
    </div>
  );
}
