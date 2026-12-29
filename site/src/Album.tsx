import {
  type AnimationEvent,
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
  type ReactNode,
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
} from "react";
import { flushSync } from "react-dom";

import { Badge } from "./Badge";
import { Icon } from "./Icon";
import { useCalm, useMedia } from "./hooks";
import { features, groups } from "./parity";
import { type Picture, pictures } from "./pictures";

type Open = (file: string, from?: HTMLElement | null) => void;

const Opening = createContext<Open>(() => {});

/** Opens the album at a picture. It grows out of `from`, where the browser can do that. */
export const useAlbum = () => useContext(Opening);

/** How far a finger has to go to turn the page. */
const SWIPE = 48;

const isCalm = () => window.matchMedia("(prefers-reduced-motion: reduce)").matches;

/** Changes the page while one element turns into another. */
function morph(from: HTMLElement | null | undefined, change: () => HTMLElement | null) {
  if (!document.startViewTransition || isCalm() || !from) {
    change();
    return;
  }
  from.style.viewTransitionName = "picture";
  let to: HTMLElement | null = null;
  const passage = document.startViewTransition(() => {
    from.style.viewTransitionName = "";
    to = change();
    if (to) to.style.viewTransitionName = "picture";
  });
  void passage.finished.finally(() => {
    if (to) to.style.viewTransitionName = "";
  });
}

export function AlbumOf({ children }: { children: ReactNode }) {
  const [at, setAt] = useState<number | null>(null);
  const dialog = useRef<HTMLDialogElement>(null);

  const open = useCallback<Open>((file, from) => {
    const index = pictures.findIndex((picture) => picture.file === file);
    morph(from, () => {
      // Open first, so that the strip knows how wide it is.
      dialog.current?.showModal();
      flushSync(() => setAt(Math.max(index, 0)));
      return dialog.current?.querySelector<HTMLElement>(".album-picture") ?? null;
    });
  }, []);

  const close = useCallback(() => {
    const element = dialog.current;
    if (!element) return;
    const shown = element.querySelector<HTMLElement>(".album-picture");
    morph(shown, () => {
      const file = shown?.dataset.file;
      element.close();
      flushSync(() => setAt(null));
      const back = document.querySelector<HTMLElement>(`[data-picture="${file}"] img`);
      const box = back?.getBoundingClientRect();
      // Back to its place, if that is in sight.
      return back && box && box.bottom > 0 && box.top < window.innerHeight ? back : null;
    });
  }, []);

  return (
    <Opening value={open}>
      {children}
      <dialog
        className="album"
        ref={dialog}
        aria-label="Screenshots"
        onCancel={(event) => {
          event.preventDefault();
          close();
        }}
      >
        {at !== null && <Album at={at} go={setAt} close={close} />}
      </dialog>
    </Opening>
  );
}

function Album({ at, go, close }: { at: number; go: (at: number) => void; close: () => void }) {
  const calm = useCalm();
  const prefersDark = useMedia("(prefers-color-scheme: dark)");
  const [dark, setDark] = useState(prefersDark);
  const [way, setWay] = useState(0);
  const [playing, setPlaying] = useState(false);
  const touch = useRef<number | null>(null);
  const strip = useRef<HTMLOListElement>(null);
  const page = useRef<HTMLDivElement>(null);
  const picture = pictures[at]!;
  const chapter = groups.find((group) => group.title === picture.chapter)!;

  const turn = (by: number) => {
    setWay(by);
    go((at + by + pictures.length) % pictures.length);
  };

  // For the arrow keys.
  useEffect(() => page.current?.focus({ preventScroll: true }), []);

  // The strip follows, and the neighbours are fetched before anybody asks for them.
  useEffect(() => {
    const chosen = strip.current?.children[at] as HTMLElement | undefined;
    if (strip.current && chosen) {
      strip.current.scrollTo({
        left: chosen.offsetLeft - (strip.current.clientWidth - chosen.clientWidth) / 2,
        behavior: way === 0 || calm ? "instant" : "smooth",
      });
    }
    for (const by of [1, -1]) {
      const next = pictures[(at + by + pictures.length) % pictures.length]!;
      new Image().src = (dark && next.dark ? next.dark : next.light).large;
    }
  }, [at, way, calm, dark]);

  const keys = (event: KeyboardEvent) => {
    const by = { ArrowLeft: -1, ArrowRight: 1, PageUp: -1, PageDown: 1 }[event.key];
    if (by) {
      event.preventDefault();
      setPlaying(false);
      turn(by);
    } else if (event.key === "Home" || event.key === "End") {
      event.preventDefault();
      setWay(event.key === "Home" ? -1 : 1);
      go(event.key === "Home" ? 0 : pictures.length - 1);
    }
  };

  const release = (event: PointerEvent) => {
    const moved = touch.current === null ? 0 : event.clientX - touch.current;
    touch.current = null;
    if (Math.abs(moved) > SWIPE) {
      setPlaying(false);
      turn(moved < 0 ? 1 : -1);
    }
  };

  return (
    <div className="album-page" ref={page} tabIndex={-1} onKeyDown={keys}>
      <header>
        <p>
          <Icon name={chapter.icon} size={22} />
          <strong>{picture.chapter}</strong>
          <span>
            {at + 1} of {pictures.length}
          </span>
        </p>
        {picture.dark && (
          <button type="button" className="plain" onClick={() => setDark(!dark)}>
            <Icon name={dark ? "sun" : "moon"} size={18} />
            <span className="wide-only">{dark ? "Light colours" : "Dark colours"}</span>
          </button>
        )}
        {!calm && (
          <button
            type="button"
            className="plain"
            aria-pressed={playing}
            onClick={() => setPlaying(!playing)}
          >
            <Icon name={playing ? "pause" : "play"} size={18} />
            <span className="wide-only">{playing ? "Pause" : "Play them all"}</span>
          </button>
        )}
        <a
          className="plain"
          href={((dark && picture.dark) || picture.light).large}
          target="_blank"
          rel="noreferrer"
        >
          <Icon name="open" size={18} />
          <span className="wide-only">Full size</span>
        </a>
        <button type="button" className="plain" onClick={close} aria-label="Close the screenshots">
          <Icon name="close" size={22} />
        </button>
      </header>

      <div
        className="album-stage"
        onPointerDown={(event) => {
          touch.current = event.pointerType === "touch" ? event.clientX : null;
        }}
        onPointerUp={release}
        onPointerCancel={() => {
          touch.current = null;
        }}
      >
        <button
          type="button"
          className="album-turn"
          aria-label="Previous screenshot"
          onClick={() => {
            setPlaying(false);
            turn(-1);
          }}
        >
          <Icon name="chevron-left" size={28} />
        </button>
        <LargePicture key={picture.file} picture={picture} dark={dark} way={way} />
        <button
          type="button"
          className="album-turn"
          aria-label="Next screenshot"
          onClick={() => {
            setPlaying(false);
            turn(1);
          }}
        >
          <Icon name="chevron-right" size={28} />
        </button>
      </div>

      <div
        className="album-words"
        key={`words ${picture.file}`}
        aria-live={playing ? "off" : "polite"}
      >
        <h2>
          {picture.title} <Badge state={picture.state} />
        </h2>
        <p>{picture.alt}</p>
        <p className="album-shows">
          {features
            .filter(({ id }) => picture.shows.includes(id))
            .map(({ name }) => name)
            .join(" · ")}
        </p>
      </div>

      {/* It runs for as long as a picture stays, and turns the page when it ends. */}
      <i
        key={`time ${at}`}
        className="album-time"
        data-on={playing}
        onAnimationEnd={(event: AnimationEvent) => event.animationName === "fill" && turn(1)}
      />
      <ol className="album-strip" ref={strip}>
        {pictures.map((other, index) => (
          <li key={other.file}>
            <button
              type="button"
              aria-current={index === at ? "true" : undefined}
              aria-label={other.title}
              tabIndex={index === at ? 0 : -1}
              onClick={() => {
                setPlaying(false);
                setWay(index === at ? 0 : index > at ? 1 : -1);
                go(index);
              }}
            >
              <img src={other.light.small} width={640} height={400} loading="lazy" alt="" />
            </button>
          </li>
        ))}
      </ol>
    </div>
  );
}

/** How much closer a click brings a picture. */
const CLOSER = 2.2;

function LargePicture({ picture, dark, way }: { picture: Picture; dark: boolean; way: number }) {
  const look = (dark && picture.dark) || picture.light;
  const [width, height] = picture.size;
  // Where somebody looks closer, if they do.
  const [point, setPoint] = useState<string | null>(null);

  const pointOf = (event: PointerEvent | MouseEvent) => {
    const box = event.currentTarget.getBoundingClientRect();
    const share = (at: number, start: number, size: number) =>
      `${Math.min(Math.max((at - start) / size, 0), 1) * 100}%`;
    return `${share(event.clientX, box.left, box.width)} ${share(event.clientY, box.top, box.height)}`;
  };

  return (
    <button
      type="button"
      className="album-frame"
      data-way={Math.sign(way)}
      data-closer={point !== null}
      aria-pressed={point !== null}
      aria-label={point === null ? "Look closer" : "See all of it"}
      onClick={(event) => setPoint(point === null ? pointOf(event) : null)}
      onPointerMove={(event) => {
        if (point !== null && event.pointerType === "mouse") setPoint(pointOf(event));
      }}
    >
      <img
        className="album-picture"
        data-file={picture.file}
        src={look.large}
        width={width}
        height={height}
        style={{
          // The windows of a student are small, and shouldn't grow beyond their own size.
          maxWidth: `min(100%, ${Math.round(width / 1.25)}px)`,
          transform: point === null ? undefined : `scale(${CLOSER})`,
          transformOrigin: point ?? undefined,
        }}
        alt={picture.alt}
      />
    </button>
  );
}
