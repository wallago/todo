import { type ReactNode, useLayoutEffect, useRef } from "react";

/** How long scrolling has to stop before a swipe counts as settled. */
const SETTLE_MS = 100;

/**
 * Pages side by side, one screen wide each: the finger drags them and they
 * snap into place (CSS scroll snap). Shows page `active`, sliding to it when
 * it changes, and calls `onSwipe` with the page a swipe settled on.
 */
export function Pager({
  active,
  pages,
  onSwipe,
}: {
  active: number;
  pages: ReactNode[];
  onSwipe: (index: number) => void;
}) {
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
    <main className="pager" ref={track} onScroll={onScroll}>
      {pages.map((page, index) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: their order never changes
        <section className="pane" key={index} inert={index !== active}>
          <div className="content">{page}</div>
        </section>
      ))}
    </main>
  );
}
