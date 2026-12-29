import { useEffect, useRef, useState } from "react";

import { useCalm, useSeen } from "./hooks";

const LONG = 1100;

/** A number that counts up when it's first seen, and again whenever it changes. */
export function Count({ to, words = String }: { to: number; words?: (value: number) => string }) {
  const calm = useCalm();
  const [ref, seen] = useSeen<HTMLSpanElement>("0px 0px -12% 0px");
  const [shown, setShown] = useState(to);
  const from = useRef(0);

  useEffect(() => {
    if (!seen || calm) {
      if (calm) setShown(to);
      return;
    }
    const begin = from.current;
    // As many digits after the point as the number itself has.
    const digits = String(to).split(".")[1]?.length ?? 0;
    const start = performance.now();
    let frame = requestAnimationFrame(function step(now) {
      const part = Math.min(Math.max((now - start) / LONG, 0), 1);
      const eased = 1 - (1 - part) ** 4;
      const value = part === 1 ? to : Number((begin + (to - begin) * eased).toFixed(digits));
      from.current = value;
      setShown(value);
      if (part < 1) frame = requestAnimationFrame(step);
    });
    return () => cancelAnimationFrame(frame);
  }, [to, seen, calm]);

  return (
    <span className="count" ref={ref}>
      {/* Screen readers get the number itself, not every step on the way. */}
      <span className="hidden">{words(to)}</span>
      <span aria-hidden="true">{words(shown)}</span>
    </span>
  );
}
