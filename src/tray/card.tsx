import { useEffect, useRef } from "react";
import appIcon from "../../src-tauri/icons/64x64.png";
import { resident } from "../api";
import { DriveName, DriveUse, readDrives, readJobs, readPlan, start, useLive, useOnScreen } from "./shared";
import { PLAN_LINE, activeJobs, jobLine } from "./summary";

/** Jobs named on the card; the rest are counted. */
const MOST_JOBS = 3;

/** What shows while the mouse rests on the tray icon. Nothing in it can be pressed. */
function Card() {
  const on = useOnScreen();
  const drives = useLive(readDrives, on);
  const jobs = useLive(readJobs, on);
  const plan = useLive(readPlan, on);
  const box = useRef<HTMLDivElement>(null);

  // The window is as high as what is in it. Said once the drives are known, so a new card comes up
  // in its size (resident.rs waits a moment for it); after that whenever it changes.
  const known = drives.value !== undefined || drives.failed;
  useEffect(() => {
    const el = box.current;
    if (!el || !known) return;
    const sized = new ResizeObserver(() => {
      resident.cardHeight(Math.ceil(el.getBoundingClientRect().height)).catch(() => {});
    });
    sized.observe(el, { box: "border-box" });
    return () => sized.disconnect();
  }, [known]);

  const active = activeJobs(jobs.value ?? []);
  const more = active.length - MOST_JOBS;

  return (
    <div ref={box} className="card">
      <h1 className="card-head">
        <img src={appIcon} alt="" width={16} height={16} />
        fine-file
      </h1>
      {drives.value ? (
        <ul className="card-drives">
          {drives.value.map((d) => (
            <li key={d.letter}>
              <DriveName d={d} />
              <DriveUse d={d} />
            </li>
          ))}
        </ul>
      ) : (
        <p className="muted">{drives.failed ? "드라이브를 읽지 못했어요" : "드라이브를 살펴보는 중이에요…"}</p>
      )}
      {(active.length > 0 || plan.value) && (
        <ul className="card-jobs">
          {plan.value && <li>{PLAN_LINE}</li>}
          {active.slice(0, MOST_JOBS).map((j) => (
            <li key={j.id} className={j.state === "waiting" ? "waiting" : ""}>
              {jobLine(j)}
            </li>
          ))}
          {more > 0 && <li className="muted">그 밖에 작업 {more.toLocaleString()}개</li>}
        </ul>
      )}
      <div className="card-hints">
        <div>클릭: 창 표시 또는 숨기기</div>
        <div>오른쪽 클릭: 빠른 패널 열기</div>
      </div>
    </div>
  );
}

start(<Card />);
