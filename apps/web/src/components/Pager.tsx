import { type ReactNode, type TouchEvent, useLayoutEffect, useRef, useState } from "react";

/** How long scrolling has to stop before a swipe counts as settled. */
const SETTLE_MS = 100;

/** How far the refresh circle has to be pulled down to refresh on release. */
const PULL_PX = 64;

/** The shortest spin after a pull, so a quick sync still shows. */
const MIN_SPIN_MS = 500;

/** The refresh circle follows the finger at this fraction of its travel. */
const PULL_DRAG = 0.5;

/**
 * Pull to refresh: dragging down from the top of a page pulls a circle down,
 * and letting go past `PULL_PX` calls `onRefresh`, spinning until it's done.
 */
function usePull(onRefresh: () => Promise<void>) {
  const [pull, setPull] = useState(0);
  const [loading, setLoading] = useState(false);
  // Where the finger started, while it may still be pulling.
  const start = useRef<{ x: number; y: number } | null>(null);

  const onTouchStart = (event: TouchEvent) => {
    const touch = event.touches[0];
    const pane = (event.target as Element).closest(".pane");
    start.current =
      event.touches.length === 1 && touch && pane?.scrollTop === 0 && !loading
        ? { x: touch.clientX, y: touch.clientY }
        : null;
  };
  const onTouchMove = (event: TouchEvent) => {
    const touch = event.touches[0];
    if (!start.current || !touch) return;
    const dx = touch.clientX - start.current.x;
    const dy = touch.clientY - start.current.y;
    // A sideways swipe or a scroll up isn't a pull.
    if (pull === 0 && (Math.abs(dx) > Math.abs(dy) || dy < 0)) {
      if (Math.abs(dx) > 10 || dy < -10) start.current = null;
      return;
    }
    setPull(Math.min(Math.max(dy * PULL_DRAG, 0), PULL_PX * 1.5));
  };
  const onTouchEnd = () => {
    start.current = null;
    if (pull >= PULL_PX) {
      setLoading(true);
      const spin = new Promise((done) => window.setTimeout(done, MIN_SPIN_MS));
      void Promise.allSettled([onRefresh(), spin]).then(() => setLoading(false));
    }
    setPull(0);
  };

  const shown = loading ? PULL_PX : pull;
  const circle =
    shown > 0 ? (
      <div
        className="pull"
        role="status"
        aria-label={loading ? "Syncing" : "Pull to sync"}
        style={{
          transform: `translate(-50%, ${shown - 40}px) rotate(${pull * 4}deg)`,
          opacity: loading ? 1 : Math.min(pull / PULL_PX, 1),
        }}
      >
        <span className={loading ? "spin" : undefined}>⟳</span>
      </div>
    ) : null;
  return { circle, handlers: { onTouchStart, onTouchMove, onTouchEnd } };
}

/**
 * Pages side by side, one screen wide each: the finger drags them and they
 * snap into place (CSS scroll snap). Shows page `active`, sliding to it when
 * it changes, and calls `onSwipe` with the page a swipe settled on.
 * Pulling a page down from its top calls `onRefresh`.
 */
export function Pager({
  active,
  pages,
  onSwipe,
  onRefresh,
}: {
  active: number;
  pages: ReactNode[];
  onSwipe: (index: number) => void;
  onRefresh: () => Promise<void>;
}) {
  const { circle, handlers } = usePull(onRefresh);
  const track = useRef<HTMLDivElement>(null);
  const first = useRef(true);
  const timer = useRef<number | undefined>(undefined);

  // Slides to `active` when a tab is tapped; a swipe is already there.
  useLayoutEffect(() => {
    const element = track.current;
    if (!element || element.clientWidth === 0) return;
    if (Math.round(element.scrollLeft / element.clientWidth) !== active) {
      element.scrollTo?.({
        left: active * element.clientWidth,
        behavior: first.current ? "instant" : "smooth",
      });
    }
    first.current = false;
  }, [active]);

  useLayoutEffect(() => () => window.clearTimeout(timer.current), []);

  // Waits for the snap to finish, so a slide passing over a page doesn't open it.
  const onScroll = () => {
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => {
      const element = track.current;
      if (!element || element.clientWidth === 0) return;
      const index = Math.round(element.scrollLeft / element.clientWidth);
      if (index !== active) onSwipe(index);
    }, SETTLE_MS);
  };

  return (
    <div className="pager-frame">
      {circle}
      <main className="pager" ref={track} onScroll={onScroll} {...handlers}>
        {pages.map((page, index) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: their order never changes
          <section className="pane" key={index} inert={index !== active}>
            <div className="content">{page}</div>
          </section>
        ))}
      </main>
    </div>
  );
}
