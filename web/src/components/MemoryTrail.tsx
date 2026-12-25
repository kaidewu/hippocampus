import { Link } from "@tanstack/react-router";
import { handleKey } from "../lib/format";
import type { TrailState } from "../lib/trail";

export function MemoryTrail({ trail }: { trail: TrailState }) {
  if (trail.steps.length < 2) return null;
  return (
    <nav className="memory-trail" aria-label="Memory trail">
      <ol>
        {trail.steps.map((step, i) => (
          <li key={step.handle}>
            {i === trail.steps.length - 1 ? (
              <span aria-current="page">{step.name}</span>
            ) : (
              <Link to="/nodes/$key" params={{ key: handleKey(step.handle) }} state={{ trail }}>
                {step.name}
              </Link>
            )}
          </li>
        ))}
      </ol>
    </nav>
  );
}
