import { Component, type ReactNode, StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import "./index.css";

/** A fault in one screen must not leave an empty window. */
class Guard extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  render() {
    if (!this.state.failed) return this.props.children;
    return (
      <div className="grid h-full place-items-center text-center">
        <div>
          <h1 className="text-xl font-semibold">This screen stopped working</h1>
          <p className="mt-1 text-muted">No files were changed by this. Reload to continue.</p>
          <button type="button" className="mt-4 rounded-lg bg-accent px-4 py-2 font-medium text-accent-ink" onClick={() => location.reload()}>
            Reload
          </button>
        </div>
      </div>
    );
  }
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Guard>
      <App />
    </Guard>
  </StrictMode>,
);
