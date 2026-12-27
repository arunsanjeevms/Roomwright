// Writes the page's HTML into dist/index.html after a build. Visitors see it before
// any script has run, and so do search engines.
import { readFile, rm, writeFile } from "node:fs/promises";

const file = new URL("dist/index.html", import.meta.url);
const folder = new URL("dist-html/", import.meta.url);
const { html } = await import(new URL("ready-made.js", folder));
const empty = '<div id="root"></div>';
const page = await readFile(file, "utf8");
if (!page.includes(empty)) throw new Error(`index.html has no ${empty}`);
await writeFile(file, page.replace(empty, () => `<div id="root">${html}</div>`));
await rm(folder, { recursive: true });
console.log(`index.html now has ${Math.round(html.length / 1024)} KB of ready-made HTML`);
