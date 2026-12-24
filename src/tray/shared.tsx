import React, { useEffect, useState } from "react";
import ReactDOM from "react-dom/client";
import { api, ops, plans, type DriveInfo, type JobInfo } from "../api";
import { shown } from "../format";
import { keepPage } from "../page";
import "../styles/tokens.css";
import "./tray.css";
import { driveUse } from "./summary";

/** How long after an answer the next one is asked for. */
const AGAIN = 2000;

/** Whether the popup is on the screen: resident.rs tells the page when it shows and hides its window. */
export function useOnScreen(): boolean {
  const [on, setOn] = useState(() => !document.hidden);
  useEffect(() => {
    const look = () => setOn(!document.hidden);
    look();
    document.addEventListener("visibilitychange", look);
    return () => document.removeEventListener("visibilitychange", look);
  }, []);
  return on;
}

/**
 * What `read` answers, asked again and again while the popup is on the screen and never while it is
 * hidden; undefined until the first answer. `read` stays the same function between renders.
 */
export function useLive<T>(read: () => Promise<T>, on: boolean): { value: T | undefined; failed: boolean; refresh: () => void } {
  const [value, setValue] = useState<T>();
  const [failed, setFailed] = useState(false);
  const [asked, setAsked] = useState(0);
  useEffect(() => {
    if (!on) return;
    let gone = false;
    let timer: number | undefined;
    // One at a time: a drive that is slow to answer must not pile up questions.
    const ask = async () => {
      try {
        const v = await read();
        if (gone) return;
        setValue(v);
        setFailed(false);
      } catch {
        if (gone) return;
        setFailed(true);
      }
      timer = window.setTimeout(ask, AGAIN);
    };
    void ask();
    return () => {
      gone = true;
      clearTimeout(timer);
    };
  }, [read, on, asked]);
  return { value, failed, refresh: () => setAsked((n) => n + 1) };
}

export const readDrives = (): Promise<DriveInfo[]> => api.drives();
export const readJobs = (): Promise<JobInfo[]> => ops.jobs();
export const readPlan = (): Promise<boolean> => plans.running();

/** "C: 로컬 디스크": the letter, and the drive's name as the window's cards have it. */
export function DriveName({ d }: { d: DriveInfo }) {
  const name = d.label ? shown(d.label) : d.kind === "unresponsive" ? "" : "로컬 디스크";
  return (
    <span className="drive-label">
      {d.letter} <span className="muted">{name}</span>
    </span>
  );
}

/** How full a drive is: a bar and the percent, or that it does not answer. */
export function DriveUse({ d }: { d: DriveInfo }) {
  const use = driveUse(d);
  if (!use) return <span className="use-none">응답 없음</span>;
  return (
    <>
      <span className="use-bar" aria-hidden="true">
        <span className={use.full ? "full" : ""} style={{ width: `${use.percent}%` }} />
      </span>
      <span className={`use-percent${use.full ? " full" : ""}`}>{use.percent}%</span>
    </>
  );
}

export function start(page: React.ReactNode) {
  keepPage();
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(<React.StrictMode>{page}</React.StrictMode>);
}
