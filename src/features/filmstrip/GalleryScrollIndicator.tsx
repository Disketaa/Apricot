import { type RefObject, useLayoutEffect, useRef } from "react";

import { galleryScrollThumb } from "./galleryGridLayout";

export function GalleryScrollIndicator({
  scrollRef,
  horizontal,
  extent,
}: {
  scrollRef: RefObject<HTMLDivElement | null>;
  horizontal: boolean;
  extent: number;
}) {
  const trackRef = useRef<HTMLDivElement>(null);
  const thumbRef = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    const scroll = scrollRef.current;
    const track = trackRef.current;
    const thumb = thumbRef.current;
    if (!scroll || !track || !thumb) return;
    let frame = 0;
    let hide = 0;
    const update = () => {
      frame = 0;
      const position = galleryScrollThumb(
        horizontal ? scroll.scrollLeft : scroll.scrollTop,
        horizontal ? scroll.clientWidth : scroll.clientHeight,
        extent
      );
      track.hidden = position === null;
      if (!position) return;
      thumb.style[horizontal ? "width" : "height"] = `${position.length}%`;
      thumb.style[horizontal ? "left" : "top"] = `${position.position}%`;
    };
    const schedule = () => {
      if (!frame) frame = requestAnimationFrame(update);
    };
    const onScroll = () => {
      track.dataset.scrolling = "true";
      window.clearTimeout(hide);
      hide = window.setTimeout(() => delete track.dataset.scrolling, 650);
      schedule();
    };
    update();
    const observer = new ResizeObserver(schedule);
    observer.observe(scroll);
    scroll.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      observer.disconnect();
      scroll.removeEventListener("scroll", onScroll);
      window.clearTimeout(hide);
      cancelAnimationFrame(frame);
      delete track.dataset.scrolling;
    };
  }, [extent, horizontal, scrollRef]);

  return (
    <div
      ref={trackRef}
      aria-hidden="true"
      className={`pointer-events-none absolute z-10 opacity-0 transition-opacity duration-200 group-hover/filmstrip:opacity-100 group-focus-within/filmstrip:opacity-100 data-[scrolling=true]:opacity-100 motion-reduce:transition-none ${horizontal ? "inset-x-2 top-20 h-1" : "inset-y-2 right-1 w-1"}`}
    >
      <div
        key={horizontal ? "x" : "y"}
        ref={thumbRef}
        className={`absolute rounded-full bg-white/25 ${horizontal ? "h-full" : "w-full"}`}
      />
    </div>
  );
}
