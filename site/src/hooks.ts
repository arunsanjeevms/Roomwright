import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";

/** Whether a media query matches. The ready-made HTML is written as if it didn't. */
export function useMedia(query: string) {
  const subscribe = useCallback(
    (changed: () => void) => {
      const media = window.matchMedia(query);
      media.addEventListener("change", changed);
      return () => media.removeEventListener("change", changed);
    },
    [query],
  );
  return useSyncExternalStore(
    subscribe,
    () => window.matchMedia(query).matches,
    () => false,
  );
}

/** Whether this visitor asked for less movement. */
export const useCalm = () => useMedia("(prefers-reduced-motion: reduce)");

/** Turns true once, when the element first comes into view. */
export function useSeen<T extends Element>(margin = "0px 0px -20% 0px") {
  const ref = useRef<T>(null);
  const [seen, setSeen] = useState(false);
  useEffect(() => {
    const element = ref.current;
    if (!element || seen) return;
    const watcher = new IntersectionObserver(
      (entries) => entries.some((entry) => entry.isIntersecting) && setSeen(true),
      { rootMargin: margin },
    );
    watcher.observe(element);
    return () => watcher.disconnect();
  }, [seen, margin]);
  return [ref, seen] as const;
}
