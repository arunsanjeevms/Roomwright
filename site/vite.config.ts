import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react()],
  // The icons and the feature list come straight from the project.
  server: { fs: { allow: [".."] } },
});
