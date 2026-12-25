import "@fontsource-variable/plus-jakarta-sans";
import "@fontsource-variable/newsreader";
import "./styles/tokens.css";
import "./styles/base.css";
import "./styles/app.css";
import "./styles/wiki.css";
import "./styles/article.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { startAppearance } from "./lib/appearance";
import { resumePrivacy, startPrivacy } from "./lib/privacy";
import { createApp } from "./router";

startAppearance();
startPrivacy(); // before createApp: the router captures the history methods
const app = createApp();
resumePrivacy();
const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <App {...app} />
    </StrictMode>,
  );
}
