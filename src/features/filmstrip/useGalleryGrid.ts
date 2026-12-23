import {
  defaultRangeExtractor,
  observeElementOffset,
  observeElementRect,
  type Range,
  type Rect,
  useVirtualizer,
  type Virtualizer,
} from "@tanstack/react-virtual";
import { type RefObject, useCallback, useLayoutEffect, useRef, useState } from "react";

import {
  GALLERY_STRIDE,
  GALLERY_TILE,
  galleryAnchor,
  galleryAnchoredOffset,
  galleryGeometry,
  galleryLine,
  galleryLineCount,
} from "./galleryGridLayout";

export function useGalleryGrid(
  scrollRef: RefObject<HTMLDivElement | null>,
  count: number,
  activeIndex: number,
  scope: string
) {
  const areaRef = useRef<HTMLDivElement>(null);
  const [{ columns, columnStep }, setGeometry] = useState({
    columns: 0,
    columnStep: GALLERY_STRIDE,
  });
  const horizontal = columns === 0;
  const lineStep = horizontal ? columnStep : GALLERY_STRIDE;
  const latest = useRef({ columns, columnStep, count, activeIndex });
  latest.current = { columns, columnStep, count, activeIndex };
  const pending = useRef<{
    columns: number;
    anchor: ReturnType<typeof galleryAnchor>;
    range: Range;
  } | null>(null);
  const notifyOffset = useRef<((offset: number, isScrolling: boolean) => void) | null>(null);
  const notifyRect = useRef<((rect: Rect) => void) | null>(null);
  const observeRect = useCallback(
    (instance: Virtualizer<HTMLDivElement, HTMLDivElement>, callback: (rect: Rect) => void) => {
      notifyRect.current = callback;
      const clean = observeElementRect(instance, callback);
      return () => {
        if (notifyRect.current === callback) notifyRect.current = null;
        clean?.();
      };
    },
    []
  );
  const observeOffset = useCallback(
    (
      instance: Virtualizer<HTMLDivElement, HTMLDivElement>,
      callback: (offset: number, isScrolling: boolean) => void
    ) => {
      notifyOffset.current = callback;
      const cleanup = observeElementOffset(instance, callback);
      return () => {
        if (notifyOffset.current === callback) notifyOffset.current = null;
        cleanup?.();
      };
    },
    []
  );

  const extractRange = useCallback(
    (range: Range) =>
      defaultRangeExtractor(pending.current?.columns === columns ? pending.current.range : range),
    [columns, columnStep]
  );

  const virtualizer = useVirtualizer<HTMLDivElement, HTMLDivElement>({
    count: galleryLineCount(count, columns),
    getScrollElement: () => scrollRef.current,
    estimateSize: () => GALLERY_TILE,
    gap: lineStep - GALLERY_TILE,
    horizontal,
    overscan: horizontal ? 2 : 1,
    observeElementRect: observeRect,
    observeElementOffset: observeOffset,
    rangeExtractor: extractRange,
    useAnimationFrameWithResizeObserver: true,
    useFlushSync: false,
  });

  const hasItems = count > 0;
  useLayoutEffect(() => {
    const area = areaRef.current;
    const scroll = scrollRef.current;
    if (!hasItems || !area || !scroll) {
      pending.current = null;
      return;
    }
    const styles = getComputedStyle(area);
    const paddingY = parseFloat(styles.paddingTop) + parseFloat(styles.paddingBottom);
    const paddingX = parseFloat(styles.paddingLeft) + parseFloat(styles.paddingRight);
    let frame = 0;
    let previousSize: number | undefined;
    const measure = () => {
      frame = 0;
      const original = latest.current;
      const width = area.clientWidth - paddingX;
      const height = area.clientHeight - paddingY;
      const geometry = galleryGeometry(width, height, original.count);
      const next = geometry.columns;
      const size = next ? height : width;
      if (
        next === original.columns &&
        (next !== 0 || geometry.columnStep === original.columnStep)
      ) {
        if (geometry.columnStep !== original.columnStep) setGeometry(geometry);
        previousSize = size;
        return;
      }
      const oldHorizontal = original.columns === 0;
      const anchor = galleryAnchor(
        original.columns,
        oldHorizontal ? scroll.scrollLeft : scroll.scrollTop,
        previousSize ?? (oldHorizontal ? scroll.clientWidth : scroll.clientHeight),
        original.activeIndex,
        oldHorizontal ? original.columnStep : GALLERY_STRIDE
      );
      previousSize = size;
      const nextStep = next ? GALLERY_STRIDE : geometry.columnStep;
      const offset = galleryAnchoredOffset(anchor, next, original.count, size, nextStep);
      const lines = galleryLineCount(original.count, next);
      pending.current = {
        columns: next,
        anchor,
        // Render the upcoming axis at its anchored offset on the first commit.
        // Otherwise the old scroll offset can briefly unmount all visible cards.
        range: {
          startIndex: Math.floor(offset / nextStep),
          endIndex: Math.min(lines - 1, Math.floor((offset + size - 1) / nextStep)),
          count: lines,
          overscan: next ? 1 : 2,
        },
      };
      setGeometry(geometry);
    };
    measure();
    const observer = new ResizeObserver(() => {
      if (!frame) frame = requestAnimationFrame(measure);
    });
    observer.observe(area);
    return () => {
      observer.disconnect();
      if (frame) cancelAnimationFrame(frame);
    };
  }, [count, hasItems, scrollRef]);

  useLayoutEffect(() => {
    const scroll = scrollRef.current;
    const transition = pending.current;
    if (!scroll || !transition || transition.columns !== columns) return;
    const offset = galleryAnchoredOffset(
      transition.anchor,
      columns,
      count,
      horizontal ? scroll.clientWidth : scroll.clientHeight,
      lineStep
    );
    scroll.scrollLeft = horizontal ? offset : 0;
    scroll.scrollTop = horizontal ? 0 : offset;
    // The old axis also has an old viewport size until ResizeObserver delivers.
    // Synchronize both values before dropping the precomputed range.
    notifyRect.current?.({ width: scroll.clientWidth, height: scroll.clientHeight });
    notifyOffset.current?.(horizontal ? scroll.scrollLeft : scroll.scrollTop, false);
    pending.current = null;
  }, [columns, count, horizontal, lineStep, scrollRef]);

  useLayoutEffect(() => {
    const scroll = scrollRef.current;
    const area = areaRef.current;
    if (!scroll || !area) return;
    const onWheel = (event: WheelEvent) => {
      if (event.ctrlKey || event.metaKey || event.defaultPrevented) return;
      if (!horizontal && event.target instanceof Node && scroll.contains(event.target)) return;
      const viewport = horizontal ? scroll.clientWidth : scroll.clientHeight;
      if ((horizontal ? scroll.scrollWidth : scroll.scrollHeight) <= viewport) return;
      const delta =
        horizontal && Math.abs(event.deltaX) >= Math.abs(event.deltaY)
          ? event.deltaX
          : event.deltaY;
      if (!delta) return;
      const scale = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? viewport : 1;
      event.preventDefault();
      event.stopPropagation();
      if (horizontal) scroll.scrollLeft += delta * scale;
      else scroll.scrollTop += delta * scale;
    };
    area.addEventListener("wheel", onWheel, { passive: false });
    return () => area.removeEventListener("wheel", onWheel);
  }, [horizontal, hasItems, scrollRef]);

  const lastActive = useRef<{ index: number; scope: string } | null>(null);
  useLayoutEffect(() => {
    if (!scrollRef.current) {
      lastActive.current = null;
      return;
    }
    const last = lastActive.current;
    if (last?.index === activeIndex && last.scope === scope) return;
    if (pending.current) return;
    lastActive.current = { index: activeIndex, scope };
    if (activeIndex >= 0)
      virtualizer.scrollToIndex(galleryLine(activeIndex, columns), { align: "auto" });
  }, [activeIndex, columns, scope, scrollRef, virtualizer]);

  const range = pending.current?.columns === columns ? pending.current.range : virtualizer.range;
  return { areaRef, columns, columnStep, horizontal, range, virtualizer };
}
