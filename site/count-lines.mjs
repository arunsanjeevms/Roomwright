// Counts the program's own source for the page, whenever it is built.

import { readdirSync, readFileSync } from "node:fs";
import { extname, join } from "node:path";

/** Where the program is, without this page and the tools. */
const program = ["../apps", "../crates", "../xtask"];
const languages = { ".rs": "rust", ".slint": "slint" };
/** The page says that there is none of these. */
const absent = /^\.(c|cc|cpp|cs|cxx|h|hpp|js|jsx|mjs|ts|tsx)$/;

function filesIn(folder) {
  return readdirSync(folder, { withFileTypes: true }).flatMap((entry) => {
    const path = join(folder, entry.name);
    return entry.isDirectory() ? filesIn(path) : [path];
  });
}

/** How many lines there are in each language, tests included. */
export function countLines() {
  const lines = { rust: 0, slint: 0 };
  for (const file of program.flatMap((folder) => filesIn(join(import.meta.dirname, folder)))) {
    const ending = extname(file);
    if (absent.test(ending)) {
      throw new Error(`the page says that the program is completely in Rust, but there is ${file}`);
    }
    const language = languages[ending];
    if (language) lines[language] += readFileSync(file, "utf8").split("\n").length - 1;
  }
  return lines;
}
