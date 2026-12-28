declare const __LINES__: { rust: number; slint: number };

/** Lines of the program, tests included. `count-lines.mjs` counts them. */
export const lines = __LINES__;

/** Rounded down, so that the page never says too much. */
export function about(lines: number): string {
  return (Math.floor(lines / 100) * 100).toLocaleString("en");
}
