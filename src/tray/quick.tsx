import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, places, resident, residentEvents, v07, v07Events, type Entry, type LiveStatus, type SearchResult } from "../api";
import { driveKey, folderTitle, parentOf, shown } from "../format";
import { isLetter } from "../page";
import { dropRecent, readRecent } from "../recent";
import { DriveName, DriveUse, readDrives, readJobs, readPlan, start, useLive, useOnScreen } from "./shared";
import { PLAN_LINE, SLOW, activeJobs, boxKey, earlyEnter, jobLine, newestOnly, nextIndex, notOpened, within } from "./summary";

/** After the last key, before the search runs. */
const TYPING = 120;
/** A folder that takes longer to answer (a share that is away) is said to be waited for. */
const PATIENCE = 400;
/** Results listed; the window finds them all. */
const MOST = 50;

const readLive = (): Promise<LiveStatus[]> => api.liveStatus();

interface Found {
  /** What was looked for: the list belongs to this text only. */
  query: string;
  result: SearchResult;
}

function Sign({ d }: { d: string }) {
  return (
    <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" focusable="false">
      <path d={d} />
    </svg>
  );
}

const SIGN = {
  search: "M11 11L14 14M12 7A5 5 0 1 1 2 7A5 5 0 0 1 12 7Z",
  folder: "M1.8 12.5V3.8H6L7.6 5.4H14.2V12.5Z",
  file: "M3.8 1.8H9.2L12.2 4.8V14.2H3.8ZM9.2 1.8V4.8H12.2",
};

/** The panel of the tray icon and the hotkey: a search, and with the box empty what is often wanted. */
function Quick() {
  const on = useOnScreen();
  const [query, setQuery] = useState("");
  const [found, setFound] = useState<Found | null>(null);
  const [at, setAt] = useState(0);
  const [problem, setProblem] = useState<string | null>(null);
  // The folder that is being opened, once that takes long.
  const [waiting, setWaiting] = useState<string | null>(null);
  const [recent, setRecent] = useState(readRecent);
  const box = useRef<HTMLInputElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const searches = useRef(newestOnly());
  // Each opening asks its own questions: one still out when the panel closes opens nothing later.
  const opening = useRef(newestOnly());
  const early = useRef(earlyEnter());
  /** Asks for the text in the box at once, if that was not done yet. */
  const searchNow = useRef(() => {});

  const drives = useLive(readDrives, on);
  const jobs = useLive(readJobs, on);
  const plan = useLive(readPlan, on);
  const live = useLive(readLive, on);

  const fresh = useCallback(() => {
    searches.current.next();
    opening.current.next();
    early.current.forget();
    setQuery("");
    setFound(null);
    setAt(0);
    setProblem(null);
    setWaiting(null);
    setRecent(readRecent());
    box.current?.focus();
  }, []);
  // Emptied as it is shown, and as it is hidden, so what was typed last does not flash up.
  useEffect(() => {
    fresh();
    const off = residentEvents.quickShown(fresh).catch(() => null);
    return () => {
      off.then((unlisten) => unlisten?.());
    };
  }, [fresh]);
  useEffect(() => {
    if (!on) fresh();
  }, [on, fresh]);

  // ---- the search ----

  const text = query.trim();
  // A drive that becomes searchable (its saved scan is read after the start) is searched too.
  const indexed = (drives.value ?? [])
    .filter((d) => d.indexed)
    .map((d) => d.letter)
    .join();
  useEffect(() => {
    // Whatever is still out answers another text.
    const n = searches.current.next();
    if (!text) {
      setFound(null);
      return;
    }
    let asked = false;
    const search = () => {
      if (asked) return;
      asked = true;
      api.search(text, null, MOST).then(
        (result) => {
          if (!searches.current.is(n)) return;
          setFound((f) => {
            if (f?.query !== text) setAt(0);
            return { query: text, result };
          });
          setProblem(null);
          const enter = early.current.take(text);
          if (enter && result.items[0]) void openEntry(result.items[0], enter.inWindow);
        },
        (e) => {
          if (!searches.current.is(n)) return;
          early.current.forget();
          // Enter asks again.
          asked = false;
          setProblem(String(e));
        },
      );
    };
    const t = setTimeout(search, TYPING);
    searchNow.current = search;
    return () => {
      clearTimeout(t);
      searchNow.current = () => {};
    };
  }, [text, indexed]);

  const items = found?.result.items ?? [];
  const noDrive = found !== null && found.result.searched_drives.length === 0;
  const sel = Math.min(at, items.length - 1);

  useEffect(() => {
    if (sel >= 0) document.getElementById(`hit-${sel}`)?.scrollIntoView({ block: "nearest" });
  }, [sel, found]);

  // ---- opening ----

  /** Runs what opens something; what goes wrong is said here, and the panel stays. */
  const attempt = async (work: (asked: () => boolean) => Promise<unknown>) => {
    const n = opening.current.next();
    early.current.forget();
    setProblem(null);
    setWaiting(null);
    try {
      await work(() => opening.current.is(n));
    } catch (e) {
      if (opening.current.is(n)) setProblem(String(e));
    } finally {
      if (opening.current.is(n)) setWaiting(null);
    }
  };

  const openEntry = (e: Entry, inWindow: boolean) =>
    attempt(async () => {
      if (e.is_dir || inWindow) return resident.showMain(e.path);
      await api.open(e.path);
      await resident.hideQuick();
    });

  const openRecent = (path: string) =>
    attempt(async (asked) => {
      const answer = places.pathKind(path);
      const slow = (await within(answer, PATIENCE)) === SLOW;
      if (!asked()) return;
      if (slow) setWaiting(`"${shown(folderTitle(path))}" 폴더를 여는 중이에요…`);
      const kind = await answer;
      if (!asked()) return;
      if (kind === "dir") return resident.showMain(path);
      const { drop, text } = notOpened(path, slow);
      setProblem(text);
      if (!drop) return;
      dropRecent(path);
      setRecent(readRecent());
      // The row that had the focus is gone.
      box.current?.focus();
    });

  // ---- syncs ----

  // By drive: running (as "sync-progress" says, or asked for here), and why the last one failed.
  const [syncing, setSyncing] = useState<Record<string, boolean>>({});
  const [failed, setFailed] = useState<Record<string, string>>({});
  const mark = (letter: string, running: boolean) => setSyncing((s) => ({ ...s, [letter]: running }));
  const refreshAll = useRef(() => {});
  useEffect(() => {
    refreshAll.current = () => {
      drives.refresh();
      live.refresh();
    };
  });
  useEffect(() => {
    const off = v07Events
      .syncProgress((p) => {
        mark(driveKey(p.drive), p.state === "running");
        if (p.state !== "running") refreshAll.current();
      })
      .catch(() => null);
    return () => {
      off.then((unlisten) => unlisten?.());
    };
  }, []);
  const isSyncing = (letter: string) =>
    syncing[letter] ?? live.value?.some((s) => driveKey(s.drive) === letter && s.state === "syncing") ?? false;

  const sync = async (letter: string) => {
    if (isSyncing(letter)) return;
    mark(letter, true);
    setFailed(({ [letter]: _, ...rest }) => rest);
    try {
      await v07.syncDrive(letter);
    } catch (e) {
      setFailed((f) => ({ ...f, [letter]: String(e) }));
    } finally {
      mark(letter, false);
    }
  };

  // ---- keys ----

  const onKeyDown = (ev: React.KeyboardEvent) => {
    // A syllable still being written: Enter and the arrows are the IME's.
    if (ev.nativeEvent.isComposing) return;
    if (ev.key === "Escape") {
      ev.preventDefault();
      resident.hideQuick().catch(() => {});
      return;
    }
    if (ev.ctrlKey && !ev.altKey && isLetter(ev.nativeEvent, "f")) {
      // The browser's own search has no place here.
      ev.preventDefault();
      box.current?.focus();
      box.current?.select();
      return;
    }
    const inBox = ev.target === box.current;
    if (inBox && ev.key === "Enter") {
      ev.preventDefault();
      if (ev.repeat || !text) return;
      // The list shown may still be of the text before: then the first result of this one, once it is there.
      if (found?.query !== text) {
        early.current.press(text, ev.ctrlKey);
        searchNow.current();
      } else if (items[sel]) void openEntry(items[sel], ev.ctrlKey);
      return;
    }
    if (inBox && text) {
      const to = boxKey(ev.key, text, found?.query ?? null, sel, items.length);
      if (to === null) return;
      ev.preventDefault();
      if (to !== "stay") setAt(to);
      return;
    }
    if (ev.key !== "ArrowDown" && ev.key !== "ArrowUp") return;
    const stops = Array.from(panel.current?.querySelectorAll<HTMLElement>("input, button:not([tabindex='-1'])") ?? []);
    const to = nextIndex(ev.key, stops.indexOf(document.activeElement as HTMLElement), stops.length);
    if (to === null) return;
    ev.preventDefault();
    stops[to].focus();
  };

  const active = useMemo(() => activeJobs(jobs.value ?? []), [jobs.value]);
  const openWindow = () => void attempt(() => resident.showMain(null));

  const status =
    waiting ??
    (!found
      ? ""
      : noDrive
        ? "아직 스캔한 드라이브가 없어요"
        : items.length === 0
          ? "찾은 항목이 없어요"
          : `${found.result.total.toLocaleString()}개를 찾았어요`);

  return (
    <div ref={panel} className="quick" onKeyDown={onKeyDown}>
      <div className="quick-search">
        <Sign d={SIGN.search} />
        <input
          ref={box}
          autoFocus
          value={query}
          onChange={(ev) => {
            setQuery(ev.target.value);
            early.current.forget();
            // Nor does a folder still being waited for open over what is typed now.
            opening.current.next();
            setWaiting(null);
            // What went wrong was about the text before.
            setProblem(null);
          }}
          placeholder="파일·폴더 이름으로 찾기"
          aria-label="파일·폴더 이름으로 찾기"
          role="combobox"
          aria-expanded={items.length > 0}
          aria-controls="hits"
          aria-autocomplete="list"
          aria-activedescendant={items.length > 0 ? `hit-${sel}` : undefined}
          spellCheck={false}
          autoComplete="off"
        />
      </div>
      <div className="sr-only" role="status">
        {status}
      </div>
      {waiting && (
        <div className="quick-waiting" aria-hidden="true">
          {waiting}
        </div>
      )}
      {problem && (
        <div className="quick-problem" role="alert">
          {problem}
        </div>
      )}

      <main className="quick-body">
        {found ? (
          noDrive ? (
            <div className="quick-empty">
              <p>아직 스캔한 드라이브가 없어서 이름으로 찾을 수 없어요.</p>
              <p className="muted">창을 열어 드라이브 카드의 "스캔"을 눌러 주세요.</p>
              <button className="plain" onClick={openWindow}>
                창 열기
              </button>
            </div>
          ) : items.length === 0 ? (
            <div className="quick-empty">
              <p>"{shown(found.query)}"에 맞는 이름이 없어요.</p>
              <p className="muted">스캔한 드라이브에서만 찾아요. 더 짧은 낱말로 찾아보세요.</p>
            </div>
          ) : (
            <>
              <div id="hits" role="listbox" aria-label="찾은 항목" className={found.query === text ? "" : "old"}>
                {items.map((e, i) => (
                  <div
                    key={e.path}
                    id={`hit-${i}`}
                    role="option"
                    aria-selected={i === sel}
                    className="row"
                    title={shown(e.path)}
                    // The box keeps the focus, so typing goes on.
                    onMouseDown={(ev) => ev.preventDefault()}
                    onClick={(ev) => void openEntry(e, ev.ctrlKey)}
                  >
                    <span className={`row-sign${e.is_dir ? " folder" : ""}`}>
                      <Sign d={e.is_dir ? SIGN.folder : SIGN.file} />
                    </span>
                    <span className="row-main">
                      <span className="row-name">{shown(e.name)}</span>
                      <span className="row-note">{shown(parentOf(e.path) ?? "")}</span>
                    </span>
                  </div>
                ))}
              </div>
              {found.result.total > items.length && (
                <p className="quick-more">
                  {found.result.total.toLocaleString()}개 중 큰 것부터 {items.length}개예요
                </p>
              )}
            </>
          )
        ) : (
          !text && (
            <>
              {(active.length > 0 || plan.value) && (
                <section aria-labelledby="q-jobs">
                  <h2 id="q-jobs">진행 중인 작업</h2>
                  {plan.value && (
                    <div className="row still">
                      <span className="row-main">
                        <span className="row-name">{PLAN_LINE}</span>
                      </span>
                    </div>
                  )}
                  {active.map((j) =>
                    j.state === "waiting" ? (
                      <button key={j.id} className="row waiting" onClick={openWindow}>
                        <span className="row-main">
                          <span className="row-name">{jobLine(j)}</span>
                          <span className="row-note">창을 열어 답해 주세요</span>
                        </span>
                      </button>
                    ) : (
                      <div key={j.id} className="row still">
                        <span className="row-main">
                          <span className="row-name">{jobLine(j)}</span>
                          {j.dest && <span className="row-note">{shown(j.dest)}</span>}
                        </span>
                      </div>
                    ),
                  )}
                </section>
              )}
              <section aria-labelledby="q-recent">
                <h2 id="q-recent">최근 폴더</h2>
                {recent.length === 0 && <p className="quick-none">창에서 연 폴더가 여기에 보여요</p>}
                {recent.map((p) => (
                  <button key={p} className="row" title={shown(p)} onClick={() => void openRecent(p)}>
                    <span className="row-sign folder">
                      <Sign d={SIGN.folder} />
                    </span>
                    <span className="row-main">
                      <span className="row-name">{shown(folderTitle(p))}</span>
                      <span className="row-note">{shown(parentOf(p) ?? "")}</span>
                    </span>
                  </button>
                ))}
              </section>
              <section aria-labelledby="q-drives">
                <h2 id="q-drives">드라이브</h2>
                {drives.failed && !drives.value && <p className="quick-none">드라이브를 읽지 못했어요</p>}
                {(drives.value ?? []).map((d) => {
                  const running = isSyncing(d.letter);
                  return (
                    <div key={d.letter} className="quick-drive">
                      <div className="quick-drive-line">
                        <DriveName d={d} />
                        <DriveUse d={d} />
                        {d.kind === "unresponsive" ? null : d.indexed ? (
                          // aria-disabled: a button that is disabled lets go of the focus.
                          <button
                            className="plain"
                            aria-label={`${d.letter} ${running ? "동기화 중" : "동기화"}`}
                            aria-disabled={running}
                            onClick={() => void sync(d.letter)}
                          >
                            {running ? "동기화 중…" : "동기화"}
                          </button>
                        ) : (
                          <span className="quick-unscanned">스캔 안 함</span>
                        )}
                      </div>
                      {failed[d.letter] && !running && (
                        <div className="quick-failed" role="status">
                          동기화하지 못했어요: {failed[d.letter]}
                        </div>
                      )}
                    </div>
                  );
                })}
              </section>
            </>
          )
        )}
      </main>

      <footer className="quick-foot">
        <button onClick={openWindow}>창 열기</button>
        <button onClick={() => void attempt(() => resident.openSettings())}>앱 설정</button>
        <button onClick={() => void attempt(() => resident.quitApp())}>종료</button>
      </footer>
    </div>
  );
}

start(<Quick />);
