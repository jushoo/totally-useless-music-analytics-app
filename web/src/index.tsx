import { render } from "@solidjs/web";

import { App } from "./App";
import { initTheme } from "./lib/theme";
import "./index.css";

initTheme();

const root = document.getElementById("root");
if (root) {
  render(() => <App />, root);
}
