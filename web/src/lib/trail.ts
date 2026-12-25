export type TrailStep = { handle: string; name: string };
export type TrailState = { epoch: string; steps: TrailStep[] };

export const TRAIL_MAX = 12;

const NAME_MAX = 200;
const HANDLE = /^n:[0-9a-hjkmnp-tv-z]{6,16}$/;
const EPOCH_KEY = "hippocampus-trail";

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function isStep(value: unknown): value is TrailStep {
  if (!isRecord(value)) return false;
  const { handle, name } = value;
  return (
    typeof handle === "string" &&
    HANDLE.test(handle) &&
    typeof name === "string" &&
    name.trim() !== "" &&
    [...name].length <= NAME_MAX
  );
}

export function readTrail(value: unknown, epoch: string): TrailStep[] {
  if (!isRecord(value) || value.epoch !== epoch || !Array.isArray(value.steps)) return [];
  return value.steps
    .filter(isStep)
    .slice(-TRAIL_MAX)
    .map(({ handle, name }) => ({ handle, name }));
}

export function extendTrail(steps: TrailStep[], step: TrailStep): TrailStep[] {
  const seen = steps.findIndex((s) => s.handle === step.handle);
  return [...(seen < 0 ? steps : steps.slice(0, seen)), step].slice(-TRAIL_MAX);
}

/** `fresh` answers null for a record known to be removed, undefined when nothing newer is cached. */
export function resolveTrail(
  stored: TrailStep[],
  current: TrailStep,
  fresh: (handle: string) => TrailStep | null | undefined,
): TrailStep[] {
  const kept = stored.reduce<TrailStep[]>((steps, step) => {
    const known = fresh(step.handle);
    return known === null ? steps : extendTrail(steps, known ?? step);
  }, []);
  return extendTrail(kept, current);
}

let memoryEpoch: string | null = null;
// A failed write leaves an older epoch in storage, which must not be read back.
let unwritten = false;

// Not crypto.randomUUID: it is missing on plain HTTP, how the cloud UI is served.
function saveEpoch(): string {
  const epoch = Date.now().toString(36) + Math.random().toString(36).slice(2);
  memoryEpoch = epoch;
  try {
    sessionStorage.setItem(EPOCH_KEY, epoch);
    unwritten = false;
  } catch {
    unwritten = true;
  }
  return epoch;
}

export function trailEpoch(): string {
  if (!unwritten) {
    try {
      return sessionStorage.getItem(EPOCH_KEY) || saveEpoch();
    } catch {
      // storage unavailable: fall through to the in-memory epoch
    }
  }
  return memoryEpoch ?? saveEpoch();
}

export function rotateTrailEpoch(): void {
  saveEpoch();
}
