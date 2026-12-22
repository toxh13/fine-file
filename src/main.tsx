import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { isLetter } from "./Explorer";

// F5, Ctrl+F5, Ctrl+R and Ctrl+Shift+R would load the whole page again: the tabs' history, the
// searches, a name being typed and what a dialog found would be gone. Only the browser's part is
// stopped, so F5 still refreshes the folder. The dev server's own reload does not come this way.
window.addEventListener(
  "keydown",
  (ev) => {
    if (ev.key === "F5" || (ev.ctrlKey && !ev.altKey && isLetter(ev, "r"))) ev.preventDefault();
  },
  true,
);

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
