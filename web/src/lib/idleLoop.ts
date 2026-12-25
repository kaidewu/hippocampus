const IDLE_MS = 1000;

type Engine = {
  pauseAnimation(): unknown;
  resumeAnimation(): unknown;
  d3ReheatSimulation(): unknown;
};

/** Runs the render loop only while the map is in view and something is happening. */
export function idleLoop(g: Engine, reduced: () => boolean) {
  let busy = false;
  let inside = false;
  let onScreen = true;
  let visible = true;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const sleepSoon = () => {
    clearTimeout(timer);
    timer = setTimeout(() => {
      if (!busy && !inside) g.pauseAnimation();
    }, IDLE_MS);
  };
  const wake = () => {
    if (!visible) return;
    g.resumeAnimation();
    sleepSoon();
  };
  const update = () => {
    const was = visible;
    visible = onScreen && !document.hidden;
    if (!visible) {
      clearTimeout(timer);
      g.pauseAnimation();
      return;
    }
    // The cooldown is wall clock. Reheat before resuming: resuming paints a frame at once.
    if (!was && busy && !reduced()) g.d3ReheatSimulation();
    wake();
  };
  return {
    wake,
    isBusy: () => busy,
    setBusy(value: boolean) {
      busy = value;
      if (value) wake();
      else sleepSoon();
    },
    setInside(value: boolean) {
      inside = value;
      if (value) wake();
      else sleepSoon();
    },
    setOnScreen(value: boolean) {
      onScreen = value;
      update();
    },
    documentChanged: update,
    stop: () => clearTimeout(timer),
  };
}
