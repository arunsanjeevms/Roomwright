import { StrictMode } from "react";
import { renderToString } from "react-dom/server";

import { App } from "./App";

/** The page as HTML, for `write-html.mjs`. */
export const html = renderToString(
  <StrictMode>
    <App />
  </StrictMode>,
);
