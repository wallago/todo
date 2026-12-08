import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import "./index.css";
import { Store } from "./store";

const root = document.getElementById("root");
if (!root) {
  throw new Error("index.html has no #root element");
}

// In the Tauri app the page is not served by todo-server: it needs its URL.
const native = "__TAURI_INTERNALS__" in window;
const store = new Store(window.localStorage, undefined, native);

createRoot(root).render(
  <StrictMode>
    <App store={store} />
  </StrictMode>,
);
