import "@fontsource-variable/atkinson-hyperlegible-next/wght.css";
import "./styles.css";

import { StrictMode } from "react";
import { createRoot, hydrateRoot } from "react-dom/client";

import { App } from "./App";

const root = document.getElementById("root")!;
const page = (
  <StrictMode>
    <App />
  </StrictMode>
);
// The published page comes with its HTML ready. While developing there is none.
if (root.hasChildNodes()) hydrateRoot(root, page);
else createRoot(root).render(page);
