import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { resident, residentEvents, type AppSettings } from "./api";
import { Dialog } from "./Duplicates";
import { hotkeyLabel, readHotkey } from "./hotkey";
import { answerClose } from "./resident";

// ---- the app in the tray: the question at the first close, and 앱 설정 --------------------

/**
 * Asked once, when the window is closed for the first time. Esc (and a click beside it) leaves the
 * window open and nothing decided.
 */
export function CloseQuestion({ onCancel, onDone }: { onCancel(): void; onDone(): void }) {
  const [working, setWorking] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const answer = async (stay: boolean) => {
    if (working) return;
    setWorking(true);
    setError(null);
    try {
      await answerClose(stay, {
        save: async () => {
          const now = await resident.appSettings();
          await resident.appSettingsSet(stay, now.hotkey, now.autostart);
        },
        hide: resident.hideMain,
        // Asks about work under way by itself, and the app stays when the user says no.
        quit: resident.quitApp,
      });
      onDone();
    } catch (e) {
      setError(String(e));
      setWorking(false);
    }
  };

  const cancel = () => {
    if (!working) onCancel();
  };

  return (
    <Dialog className="close-question" title="창을 닫아도 계속 켜 둘까요?" onClose={cancel} onBackdrop={cancel}>
      <h3>창을 닫아도 계속 켜 둘까요?</h3>
      <p>
        트레이에 남기면 창만 숨겨요. 진행 중인 복사와 정리는 계속되고, 알림 영역의 아이콘이나 단축키로 바로 다시 열 수 있어요.
      </p>
      <p className="muted">한 번만 물어요. 나중에 왼쪽 도구의 "앱 설정"에서 바꿀 수 있어요.</p>
      {error && (
        <div className="v04-error" role="alert">
          {error}
        </div>
      )}
      <div className="actions">
        {/* aria-disabled: a button that is disabled lets go of the focus. */}
        <button aria-disabled={working} onClick={() => void answer(false)}>
          완전히 끄기
        </button>
        <button className="primary" autoFocus aria-disabled={working} onClick={() => void answer(true)}>
          트레이에 남기기
        </button>
      </div>
    </Dialog>
  );
}

/** Takes the next key combination pressed, or tells why it cannot be one. Esc, Tab or leaving the window ends it. */
function useRecorder(onHotkey: (hotkey: string) => void, present: string | null) {
  const [recording, setRecording] = useState(false);
  const [refused, setRefused] = useState<string | null>(null);
  const on = useRef(false);
  const latest = useRef({ onHotkey, present });
  useLayoutEffect(() => {
    latest.current = { onHotkey, present };
  });

  const set = (value: boolean) => {
    if (value === on.current) return;
    on.current = value;
    setRecording(value);
    setRefused(null);
    resident.hotkeyRecording(value).catch(() => {});
  };
  const setRef = useRef(set);

  // A layout effect, so this hears a key before the dialog around it does (its listeners are on
  // window too, and come with an effect): Esc ends the recording, not the dialog.
  useLayoutEffect(() => {
    const onKey = (ev: KeyboardEvent) => {
      if (!on.current) return;
      const bare = !ev.ctrlKey && !ev.altKey && !ev.metaKey;
      if (bare && ev.code === "Tab") return setRef.current(false);
      ev.stopImmediatePropagation();
      // Closes the window, as anywhere.
      if (ev.altKey && ev.code === "F4") return setRef.current(false);
      ev.preventDefault();
      if (ev.repeat) return;
      if (bare && ev.key === "Escape") return setRef.current(false);
      const read = readHotkey(ev);
      if (read === null) return;
      if ("refuse" in read) return setRefused(read.refuse);
      setRef.current(false);
      latest.current.onHotkey(read.hotkey);
    };
    // A button pressed with a combination that ends in Space or Enter is let go of here too.
    const onKeyUp = (ev: KeyboardEvent) => {
      if (on.current) ev.preventDefault();
    };
    const stop = () => setRef.current(false);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("keyup", onKeyUp, true);
    window.addEventListener("blur", stop);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("keyup", onKeyUp, true);
      window.removeEventListener("blur", stop);
      stop();
    };
  }, []);

  // The present hotkey never reaches the page: the app says that it was pressed.
  useEffect(() => {
    const off = residentEvents
      .hotkeyPressed(() => {
        if (!on.current) return;
        setRef.current(false);
        if (latest.current.present) latest.current.onHotkey(latest.current.present);
      })
      .catch(() => null);
    return () => {
      off.then((unlisten) => unlisten?.());
    };
  }, []);

  return { recording, refused, start: () => set(true), stop: () => set(false) };
}

/** The sidebar's "앱 설정": what closing does, the quick panel's hotkey, starting with Windows. */
export function AppSettingsDialog({ onClose }: { onClose(): void }) {
  const [now, setNow] = useState<AppSettings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const busy = useRef(false);

  useEffect(() => {
    let gone = false;
    resident.appSettings().then(
      (s) => !gone && setNow(s),
      (e) => !gone && setError(String(e)),
    );
    return () => {
      gone = true;
    };
  }, []);

  /** Saves one change over what is saved now. */
  const change = async (to: Partial<AppSettings>) => {
    if (busy.current) return;
    busy.current = true;
    setSaving(true);
    setError(null);
    try {
      const s = { ...(await resident.appSettings()), ...to };
      setNow(await resident.appSettingsSet(s.closeToTray, s.hotkey, s.autostart));
    } catch (e) {
      setError(String(e));
      // A part of it may be saved all the same (all but the autostart entry).
      await resident.appSettings().then(setNow, () => {});
    } finally {
      busy.current = false;
      setSaving(false);
    }
  };

  const recorder = useRecorder((hotkey) => {
    if (hotkey !== now?.hotkey || now.hotkeyError) void change({ hotkey });
  }, now?.hotkey ?? null);

  const closing = (stay: boolean, name: string, note: string) => (
    <label className="v06-check">
      <input
        type="radio"
        name="close-to-tray"
        checked={now?.closeToTray === stay}
        disabled={!now}
        onChange={() => void change({ closeToTray: stay })}
      />
      <span className="v06-check-main">
        <span>{name}</span>
        <span className="muted">{note}</span>
      </span>
    </label>
  );

  return (
    <Dialog className="v04-dialog app-settings" title="앱 설정" onClose={onClose} onBackdrop={onClose}>
      <div className="dlg-head">
        <h3>앱 설정</h3>
        <button className="dlg-close" aria-label="닫기" onClick={onClose}>
          ✕
        </button>
      </div>
      <div className="dlg-body" aria-busy={saving}>
        {error && (
          <div className="v04-error" role="alert">
            {error}
          </div>
        )}
        <section className="v06-section first" role="radiogroup" aria-labelledby="app-settings-close">
          <h4 id="app-settings-close">창을 닫을 때</h4>
          {closing(true, "트레이에 남기기", "창만 숨기고 알림 영역에 남아요. 진행 중인 복사와 정리가 계속돼요.")}
          {closing(false, "완전히 끄기", "앱을 끝내요. 진행 중인 작업이 있으면 먼저 물어요.")}
          {now?.closeToTray === null && <p className="v06-note">아직 정하지 않았어요. 창을 처음 닫을 때 물어봐요.</p>}
        </section>
        <section className="v06-section" aria-labelledby="app-settings-hotkey">
          <h4 id="app-settings-hotkey">빠른 패널 단축키</h4>
          <div className="hotkey-row">
            <button
              className={`btn hotkey${recorder.recording ? " on" : ""}`}
              aria-label={
                recorder.recording
                  ? "새 단축키를 기다리는 중"
                  : `빠른 패널 단축키 바꾸기, 지금은 ${now?.hotkey ? hotkeyLabel(now.hotkey) : "꺼짐"}`
              }
              aria-describedby="app-settings-hotkey-note"
              disabled={!now}
              onClick={(ev) => {
                // A click with the mouse leaves no button focused (App), and this one waits for keys.
                ev.currentTarget.focus();
                if (recorder.recording) recorder.stop();
                else recorder.start();
              }}
              onBlur={recorder.stop}
            >
              {recorder.recording ? "새 단축키를 누르세요…" : now?.hotkey ? hotkeyLabel(now.hotkey) : "꺼짐"}
            </button>
            {now?.hotkey && !recorder.recording && (
              <button className="btn" onClick={() => void change({ hotkey: null })}>
                단축키 끄기
              </button>
            )}
          </div>
          <p id="app-settings-hotkey-note" className="v06-note">
            {recorder.recording
              ? "Ctrl, Alt, Win 중 하나와 다른 키를 함께 눌러 주세요. Esc를 누르면 그대로 둬요."
              : "어떤 프로그램을 쓰는 중이어도 이 키로 빠른 패널을 열고 닫아요. 단축키를 누르면 바꿀 수 있어요."}
          </p>
          <div className="hotkey-problem" role="status">
            {recorder.recording ? recorder.refused : now?.hotkeyError}
          </div>
        </section>
        <section className="v06-section" aria-labelledby="app-settings-start">
          <h4 id="app-settings-start">Windows를 시작할 때</h4>
          <label className="v06-check">
            <input
              type="checkbox"
              checked={now?.autostart ?? false}
              disabled={!now}
              onChange={(ev) => void change({ autostart: ev.target.checked })}
            />
            <span className="v06-check-main">
              <span>자동으로 실행</span>
              <span className="muted">Windows에 로그인하면 창 없이 알림 영역에서 시작해요.</span>
            </span>
          </label>
        </section>
      </div>
      <div className="dlg-foot">
        <span className="spacer" />
        <button className="btn" onClick={onClose}>
          닫기
        </button>
      </div>
    </Dialog>
  );
}
