import { Link } from "@tanstack/react-router";
import { countLabel, occurrenceLabel } from "../lib/format";
import type { TimelineScope } from "../lib/timelineParams";
import type { TimelinePeriods as Periods } from "../types/api";

interface Props {
  periods: Periods["periods"];
  year: string | undefined;
  scope: TimelineScope;
  onZoom: (e: React.MouseEvent) => void;
}

const memories = (n: number) => `${countLabel(n)} ${n === 1 ? "memory" : "memories"}`;

export function TimelinePeriods({ periods, year, scope, onZoom }: Props) {
  const link = (search: { year?: string; period?: string }, label: string, total: number) => (
    <Link to="/timeline" search={{ ...scope, ...search }} onClick={onZoom}>
      {label}, {memories(total)}
    </Link>
  );
  const dated = periods.filter((p) => p.period !== "undated");
  const undated = periods.find((p) => p.period === "undated");
  return (
    <>
      {!year && dated.length === 0 && undated && <p>No memory here has a date yet.</p>}
      {dated.length > 0 && (
        <ul className="timeline-periods">
          {dated.map(({ period, total }) => (
            <li key={period}>
              {!year
                ? link({ year: period }, period, total)
                : link({ period }, period === year ? `${year}, month not recorded` : occurrenceLabel(period), total)}
            </li>
          ))}
        </ul>
      )}
      {undated && (
        <section className="timeline-undated" aria-labelledby="timeline-undated-h">
          <h3 id="timeline-undated-h">No date recorded</h3>
          <p className="muted">Nobody recorded when these happened. They are listed by the day they were saved.</p>
          {link({ period: "undated" }, "No date recorded", undated.total)}
        </section>
      )}
    </>
  );
}
