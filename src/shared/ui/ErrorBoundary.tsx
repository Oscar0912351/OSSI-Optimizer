import { Component, type ErrorInfo, type ReactNode } from "react";
import { en } from "../i18n/en";

/** Keeps a render error from blanking the whole window. */
export class ErrorBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };

  static getDerivedStateFromError(): { failed: boolean } {
    return { failed: true };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error("UI crashed", error, info.componentStack);
  }

  render() {
    if (!this.state.failed) return this.props.children;
    return (
      <div className="win">
        <main className="crash">
          <h1>{en.errors.title}</h1>
          <p>{en.errors.nothingChanged}</p>
          <button className="cta" onClick={() => window.location.reload()}>
            {en.common.retry}
          </button>
        </main>
      </div>
    );
  }
}
