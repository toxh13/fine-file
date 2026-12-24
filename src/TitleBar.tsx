import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import appIcon from "../src-tauri/icons/64x64.png";

/** This window, or null outside Tauri (a plain browser preview has none to move or close). */
function appWindow() {
  try {
    return getCurrentWindow();
  } catch {
    return null;
  }
}

/** Whether the window is maximized, asked again whenever its size changes (Win+↑, a snap, a double click). */
function useMaximized(): boolean {
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    const win = appWindow();
    if (!win) return;
    let gone = false;
    const ask = () =>
      win.isMaximized().then(
        (on) => !gone && setMaximized(on),
        () => {},
      );
    ask();
    const off = win.onResized(ask).catch(() => null);
    return () => {
      gone = true;
      off.then((unlisten) => unlisten?.());
    };
  }, []);
  return maximized;
}

/**
 * Whether the caption buttons are not to look hovered: the window went to the tray under the
 * pointer (its X was pressed), and the page is not told that the pointer left. Until it moves.
 */
function useLeftHover(): boolean {
  const [left, setLeft] = useState(false);
  useEffect(() => {
    const look = () => document.hidden && setLeft(true);
    document.addEventListener("visibilitychange", look);
    return () => document.removeEventListener("visibilitychange", look);
  }, []);
  useEffect(() => {
    if (!left) return;
    // A page that comes back may be sent a move to where the pointer was last: that is none.
    const moved = (ev: PointerEvent) => (ev.movementX || ev.movementY) && setLeft(false);
    window.addEventListener("pointermove", moved, true);
    return () => window.removeEventListener("pointermove", moved, true);
  }, [left]);
  return left;
}

/**
 * Runs `close` when a press starts where the title bar moves the window. Tauri takes such a press
 * for itself, and no click comes of it; so a menu that closes on a click elsewhere listens here too.
 */
export function onTitlePress(close: () => void): () => void {
  const press = (ev: PointerEvent) => {
    if (ev.target instanceof Element && ev.target.closest(".titlebar") && !ev.target.closest("button, input, label")) close();
  };
  window.addEventListener("pointerdown", press, true);
  return () => window.removeEventListener("pointerdown", press, true);
}

/** A caption button's sign, drawn in lines one pixel wide. */
function Sign({ d }: { d: string }) {
  return (
    <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" aria-hidden="true" focusable="false">
      <path d={d} />
    </svg>
  );
}

const SIGN = {
  minimize: "M0 5.5H10",
  maximize: "M0.5 0.5H9.5V9.5H0.5Z",
  restore: "M0.5 2.5H7.5V9.5H0.5Z M2.5 2.5V0.5H9.5V7.5H7.5",
  close: "M0.5 0.5L9.5 9.5 M9.5 0.5L0.5 9.5",
};

/**
 * The window's own title bar (tauri.conf.json turns the system's off): the name, the search of the
 * tab shown (its Explorer draws it into the slot, see `searchSlot`), and the caption buttons.
 * Tauri moves the window from a drag region and maximizes it on a double click; buttons and boxes
 * inside one keep their own clicks. Dialogs cover the window from under the bar on, so the window
 * can still be moved, minimized and closed while one is open, as with the system's frame.
 */
export function TitleBar({ version, slotRef }: { version: string; slotRef: React.Ref<HTMLDivElement> }) {
  const maximized = useMaximized();
  const left = useLeftHover();
  const caption = (name: "minimize" | "toggleMaximize" | "close", label: string, sign: string) => (
    <button
      type="button"
      className={`caption${name === "close" ? " close" : ""}`}
      aria-label={label}
      title={label}
      // As on the system's frame: not a stop of the Tab key, and a press takes the focus from
      // nothing (a name being typed stays open, a dialog keeps its focus).
      tabIndex={-1}
      onMouseDown={(ev) => ev.preventDefault()}
      onClick={() => void appWindow()?.[name]().catch(() => {})}
    >
      <Sign d={sign} />
    </button>
  );
  return (
    <header className="titlebar" data-tauri-drag-region="deep">
      <div className="brand">
        <img src={appIcon} alt="" width={18} height={18} draggable={false} />
        fine-file {version && <span className="ver">v{version}</span>}
      </div>
      <div ref={slotRef} className="title-search" />
      <div className={`captions${left ? " left" : ""}`}>
        {caption("minimize", "최소화", SIGN.minimize)}
        {maximized
          ? caption("toggleMaximize", "이전 크기로", SIGN.restore)
          : caption("toggleMaximize", "최대화", SIGN.maximize)}
        {caption("close", "닫기", SIGN.close)}
      </div>
    </header>
  );
}
