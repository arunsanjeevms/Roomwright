import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

import { countLines } from "./count-lines.mjs";

export default defineConfig({
  plugins: [react()],
  define: { __LINES__: JSON.stringify(countLines()) },
  // The icons and the feature list come straight from the project.
  server: { fs: { allow: [".."] } },
});
