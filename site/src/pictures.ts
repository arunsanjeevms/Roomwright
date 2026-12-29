import facts from "./shots/facts.json";
import list from "./shots/list.json";
import { type State, groups, stateOf } from "./parity";

/** `tools/site-pictures.py` makes these files and the facts from the program's own windows. */
const files = import.meta.glob<string>("./shots/**/*.webp", {
  query: "?url",
  import: "default",
  eager: true,
});

/** One window at one moment, in light colours and sometimes in dark ones as well. */
export interface Look {
  large: string;
  small: string;
}

export interface Picture {
  file: string;
  title: string;
  /** What it shows, for people who can't see it. It is also the text beside it in the album. */
  alt: string;
  chapter: string;
  /** The features it shows, by their numbers. */
  shows: string[];
  state: State;
  size: [width: number, height: number];
  /** The part worth a closer look: its left, top and width, as shares of the picture. */
  focus?: [left: number, top: number, width: number];
  light: Look;
  dark?: Look;
}

interface Listed {
  file: string;
  title: string;
  alt: string;
  shows: string[];
  dark?: boolean;
}

function find(path: string): string {
  const found = files[`./shots/${path}.webp`];
  if (!found) throw new Error(`there is no picture ${path}. Run tools/site-pictures.py`);
  return found;
}

const look = (file: string): Look => ({ large: find(file), small: find(`small/${file}`) });

const chapters: Record<string, Listed[]> = list;

export const pictures: Picture[] = groups.flatMap(({ title: chapter }) =>
  (chapters[chapter] ?? []).map(({ file, title, alt, shows, dark }) => {
    const fact = (facts as Record<string, { size: number[]; focus?: number[] }>)[file];
    if (!fact) throw new Error(`nothing is known about ${file}. Run tools/site-pictures.py`);
    const { size, focus } = fact;
    return {
      file,
      title,
      alt,
      chapter,
      shows,
      state: stateOf(...shows),
      size: [size[0]!, size[1]!],
      focus: focus && [focus[0]! / size[0]!, focus[1]! / size[1]!, focus[2]! / size[0]!],
      light: look(file),
      dark: dark ? look(`${file}-dark`) : undefined,
    } satisfies Picture;
  }),
);

for (const chapter of Object.keys(chapters)) {
  if (!groups.some((group) => group.title === chapter)) {
    throw new Error(`there is no chapter ${chapter} for its pictures`);
  }
}

export const picturesOf = (chapter: string) =>
  pictures.filter((picture) => picture.chapter === chapter);

/** The picture that shows a feature best: the first one that names it. */
export const pictureFor = (feature: string) =>
  pictures.find((picture) => picture.shows.includes(feature));

export function pictureOf(file: string): Picture {
  const found = pictures.find((picture) => picture.file === file);
  if (!found) throw new Error(`there is no picture ${file} in the list`);
  return found;
}
