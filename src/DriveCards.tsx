import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import type { DriveInfo, LiveStatus, SyncProgress } from "./api";
import { tip } from "./Explorer";
import { formatSize, shown, timeAgo } from "./format";
import { HELP_TIPS } from "./Help";
import { Chevron, listKeyStopped } from "./Sidebar";

/** Whether the cards are folded to one line: "line", or "cards" (also when nothing is saved). */
const DRIVES_KEY = "fine-file.drives";

/** In a window lower than this the cards are one line whatever was chosen: the list needs the room. */
const LOW_WINDOW = "(max-height: 619px)";

/** How many --drive-n colours there are (tokens.css); more drives begin again. */
const COLOURS = 5;

export const LIVE_LABEL: Record<LiveStatus["state"], string> = {
  watching: "실시간 반영 중",
  // Missed changes are synced again by themselves (or, after a removed hard link, need a full scan).
  stale: "놓친 변경 있음",
  syncing: "동기화 중",
  off: "실시간 반영 꺼짐",
  error: "실시간 반영 오류",
};

/** A card's "<how> · <when>", by the index's method ("sync": a quick sync of an MFT scan). */
const METHOD_SHORT: Record<string, string> = { mft: "MFT 스캔", sync: "동기화", walk: "일반 스캔" };

/** Why a sync runs, beside "동기화 중" (a sync the user asked for needs no word). */
const SYNC_REASON: Record<string, string> = { startup: "켤 때 자동으로", stale: "놓친 변경을 자동으로" };

/** A card's word for a drive only a full scan puts right (HARD_LINKS in App), instead of "놓친 변경 있음". */
const NEEDS_FULL_LABEL = "전체 스캔 필요";

function savedLine(): boolean {
  try {
    return localStorage.getItem(DRIVES_KEY) === "line";
  } catch {
    return false;
  }
}

const lowWindow = () => window.matchMedia(LOW_WINDOW).matches;
const onLowWindow = (heard: () => void) => {
  const q = window.matchMedia(LOW_WINDOW);
  q.addEventListener("change", heard);
  return () => q.removeEventListener("change", heard);
};

/**
 * ← → Home End move among the cards, from a card's own buttons too. Keys that belong to the file
 * list stop here as they do in the sidebar (listKeyStopped).
 */
function cardKeys(ev: React.KeyboardEvent<HTMLElement>) {
  if (listKeyStopped(ev)) return;
  if (ev.ctrlKey || ev.altKey || ev.metaKey || ev.shiftKey) return;
  const step = ev.key === "ArrowRight" ? 1 : ev.key === "ArrowLeft" ? -1 : 0;
  if (!step && ev.key !== "Home" && ev.key !== "End") return;
  const cards = Array.from(ev.currentTarget.querySelectorAll<HTMLElement>(".drive"));
  const at = cards.findIndex((c) => c.contains(ev.target as Node));
  if (at < 0) return;
  const last = cards.length - 1;
  const to = ev.key === "Home" ? 0 : ev.key === "End" ? last : Math.max(0, Math.min(last, at + step));
  ev.preventDefault();
  ev.stopPropagation();
  cards[to].querySelector<HTMLElement>(".drive-main")?.focus();
}

export interface DriveCardsProps {
  drives: DriveInfo[];
  /** The drive of the folder shown ("C:"). */
  current: string | undefined;
  /** The drive being scanned. */
  scanning: string | null;
  /** By drive: why live updates lost changes, while the banner is open. */
  stale: Record<string, string>;
  /** By drive: why only a full scan counts right again. */
  needsFull: Record<string, string>;
  syncs: Record<string, SyncProgress>;
  liveOf: (letter: string) => LiveStatus | undefined;
  isSyncing: (letter: string) => boolean;
  onGo: (path: string) => void;
  /** Mouse down on a card: a middle click opens the drive in a new tab. */
  middle: (path: string) => (ev: React.MouseEvent) => void;
  onScan: (letter: string) => void;
  onSync: (letter: string) => void;
  /** The drive whose "▾" menu is open. */
  menuAt: string | undefined;
  onMenu: (ev: React.MouseEvent<HTMLButtonElement>, letter: string) => void;
}

/** The drives, a card each: how much room is left, how its index stands, and what brings it up to date. */
export function DriveCards(p: DriveCardsProps) {
  const [folded, setFolded] = useState(savedLine);
  const low = useSyncExternalStore(onLowWindow, lowWindow);
  const line = folded || low;
  const strip = useRef<HTMLDivElement>(null);

  // The drive shown stays in sight when there are more cards than fit.
  useEffect(() => {
    strip.current?.querySelector(".drive.active")?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [p.current, p.drives.length, line]);

  if (!p.drives.length) return null;

  const fold = () => {
    setFolded(!folded);
    try {
      localStorage.setItem(DRIVES_KEY, folded ? "cards" : "line");
    } catch {
      /* storage blocked: the choice lasts until the app closes */
    }
  };

  return (
    <section className={`drives${line ? " line" : ""}`} aria-label="드라이브" onKeyDown={cardKeys}>
      <div
        ref={strip}
        className="drive-strip"
        // A mouse wheel moves along the cards when there are more than fit.
        onWheel={(ev) => {
          if (ev.deltaX === 0) ev.currentTarget.scrollLeft += ev.deltaY;
        }}
      >
        {p.drives.map((d, i) => {
          const used = d.total - d.free;
          const pct = d.total ? (used / d.total) * 100 : 0;
          // A drop reported by "index-stale" shows as "stale" while its banner is open, unless the
          // watcher reports something more telling: an error, or that it is off. "off" without a
          // detail only means live_status had no watcher for it yet (one that failed to start
          // reports before it is registered). A sync running shows over all of them. A removed hard
          // link (needsFull) stays until a full scan, whatever a newer watcher says, but an error
          // or an "off" with a reason is told first.
          const st = p.liveOf(d.letter);
          const banner = p.stale[d.letter];
          const full = p.needsFull[d.letter];
          const syncing = p.isSyncing(d.letter);
          const sp = p.syncs[d.letter];
          const bannerWins = !st || st.state === "watching" || (st.state === "off" && st.detail === null);
          const fullWins = full !== undefined && (bannerWins || st?.state === "stale");
          const ls: LiveStatus | undefined = !d.indexed
            ? undefined
            : syncing
              ? { drive: d.letter, state: "syncing", detail: sp?.detail ?? (st?.state === "syncing" ? st.detail : null) }
              : fullWins
                ? { drive: d.letter, state: "stale", detail: full }
                : banner !== undefined && bannerWins
                  ? { drive: d.letter, state: "stale", detail: banner }
                  : st;
          const why = sp ? SYNC_REASON[sp.reason] : undefined;
          const scanThis = p.scanning === d.letter;
          const root = `${d.letter}\\`;
          return (
            // data-path: files dropped anywhere on the card go into the drive (App's dropAt).
            <div
              key={d.letter}
              className={`drive ${p.current === d.letter ? "active" : ""}`}
              data-path={root}
              style={{ "--dot": `var(--drive-${(i % COLOURS) + 1})` } as React.CSSProperties}
            >
              <button
                className="drive-main"
                aria-current={p.current === d.letter ? "location" : undefined}
                onClick={() => p.onGo(root)}
                onMouseDown={p.middle(root)}
                {...tip("drive")}
              >
                <div className="drive-name">
                  <span className="drive-label">
                    {d.label ? shown(d.label) : d.kind === "unresponsive" ? "응답 없음" : "로컬 디스크"}
                  </span>{" "}
                  ({d.letter})
                </div>
                {d.kind === "unresponsive" ? (
                  <div className="drive-meta">드라이브가 아직 응답하지 않아요</div>
                ) : (
                  <div className="drive-room">
                    <b className="drive-free">{formatSize(d.free)}</b> 남음 <span className="drive-total">/ {formatSize(d.total)}</span>
                  </div>
                )}
                <div className="usage">
                  <span className={pct > 90 ? "full" : ""} style={{ width: `${pct}%` }} />
                </div>
                <div className="drive-meta drive-scanned">
                  {d.indexed
                    ? `${METHOD_SHORT[d.method ?? ""] ?? "일반 스캔"} · ${timeAgo(d.scanned_at ?? 0)}`
                    : "아직 스캔 안 함"}
                </div>
                {ls && (
                  <div className={`drive-meta live ${ls.state}`} title={ls.detail ?? undefined}>
                    {fullWins && !syncing ? NEEDS_FULL_LABEL : (LIVE_LABEL[ls.state] ?? ls.state)}
                    {ls.state === "syncing" && why ? ` · ${why}` : ""}
                  </div>
                )}
              </button>
              {/* Scanned: "동기화" (normal rights, no UAC prompt). Not yet: "스캔" (the MFT, one UAC
                  prompt). "▾": a full rescan with administrator rights, or a plain walk. */}
              <div className="drive-actions">
                {d.indexed ? (
                  <button
                    className="scan"
                    disabled={scanThis || syncing}
                    onClick={() => p.onSync(d.letter)}
                    {...tip(
                      "sync",
                      full !== undefined
                        ? `${HELP_TIPS.sync}. 이 드라이브는 하드 링크가 여러 개인 파일이 지워져서 크기가 어긋났을 수 있는데, 그건 동기화로 바로잡히지 않아요: ▾ → "전체 다시 스캔"을 해 주세요`
                        : undefined,
                    )}
                  >
                    {syncing ? "동기화 중…" : scanThis ? "스캔 중…" : "동기화"}
                  </button>
                ) : (
                  <button className="scan" disabled={p.scanning !== null} onClick={() => p.onScan(d.letter)} {...tip("scan")}>
                    {scanThis ? "스캔 중…" : "스캔"}
                  </button>
                )}
                <button
                  className={`scan more ${p.menuAt === d.letter ? "on" : ""}`}
                  aria-haspopup="menu"
                  aria-expanded={p.menuAt === d.letter}
                  aria-label={`${d.letter} 다른 스캔 방식`}
                  onClick={(ev) => p.onMenu(ev, d.letter)}
                  {...tip("scanMore")}
                >
                  ▾
                </button>
              </div>
            </div>
          );
        })}
      </div>
      {!low && (
        <button
          type="button"
          className="drives-fold"
          aria-expanded={!folded}
          aria-label="드라이브 카드"
          title={folded ? "드라이브 카드 펼치기" : "드라이브 카드를 한 줄로 접기"}
          onClick={fold}
        >
          <Chevron />
        </button>
      )}
    </section>
  );
}
