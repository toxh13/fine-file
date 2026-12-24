# 새 화면과 트레이 (0.14) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give fine-file a new Windows 11 style shell, a tray icon with a hover card and a quick panel, and three small features.

**Architecture:** The React feature code stays; the shell (App.tsx layout) and every stylesheet are replaced. The Rust side gains `resident.rs` (tray, settings, hotkey, autostart, close behaviour) and `locks.rs` (Restart Manager). The card and the panel are two extra webview windows with their own HTML entries, reusing `src/api.ts`.

**Tech Stack:** Tauri 2, React 19, plain CSS, `tauri-plugin-single-instance`, `tauri-plugin-global-shortcut`, windows-sys.

**Spec:** `docs/superpowers/specs/2026-12-24-modern-ui-tray-design.md`

## Global Constraints

- No code, icons or wording from Argus (AGPL-3.0). Do not open its source while implementing.
- No existing feature, shortcut, help topic, `data-path` / `data-tab` / `data-tab-drop` / `data-side-nav` behaviour or aria label is lost.
- UI copy is Korean in the app's 해요 style. Code comments follow the repository's English style.
- Colours, radii and motion exactly as the spec lists them; text contrast at least 4.5:1; `prefers-reduced-motion` respected.
- Window minimum stays 800x500 and nothing overflows there.
- Commit on branch `modern-ui`. No push, no tag, no install over the user's app.
- Tests: `npm test`, `npm run build`, `cargo test` and `cargo clippy` in `src-tauri`. For cargo use `CARGO_TARGET_DIR=D:/ff-qa/target-ui`.

## Review Focus

- The tray icon cannot be created, or Explorer restarts: closing must never leave an app nobody can reach.
- Windows shuts down or signs out while the app sits in the tray: it must exit and save, not hide.
- Taskbar on the left or top, second monitor, 150% scale: card and panel stay on screen.
- Hotkey already taken by another program: the app starts, and settings say so.
- A second launch while hidden (also from an autostart entry): the existing window comes forward; no second process stays.

---

### Task 1: Stylesheets

**Files:**
- Create: `src/styles/{tokens,shell,explorer,panels,dialogs,plans}.css`, `src/styles/index.css` (imports them in that order)
- Delete: `src/App.css`, `src/components.css`, `src/sidebar.css`, `src/v04.css`, `src/v06.css`, `src/v07.css`, `src/v071.css`, `src/v08.css`, `src/v09.css`, `src/v0103.css`
- Test: `tests/styles.test.ts`

**Interfaces:**
- Produces: the existing variable names (`--bg --panel --sidebar --text --muted --line --hover --sel --sel-line --accent --bar --danger --warn-bg --warn-text --err-bg --dir --file --ok --grow-text --shrink-text --new-text --shadow`) with new values, plus `--radius: 8px`, `--radius-s: 4px`, `--heat` (light orange), `--on-accent`, `--drive-1` … `--drive-5`, `--ease: 170ms cubic-bezier(.2,0,0,1)`.

- [ ] Write `tests/styles.test.ts`: parses `tokens.css`; asserts the spec's light and dark values; asserts contrast >= 4.5 for text and muted on bg, panel and sel, for grow/shrink/new text on panel and sel, and for `--on-accent` on accent; asserts every `var(--x)` used in `src/styles/*.css` is defined; asserts every class selector in the old files (list them once from git into the test as a fixture) still exists in the new ones, except names listed in the test with a reason.
- [ ] Run `npm test`; expect the new file to fail.
- [ ] Write the stylesheets. Merge overrides so each class is defined in one place. Import only `styles/index.css` (from `main.tsx`); remove other css imports.
- [ ] `npm test` and `npm run build` pass. Commit `ui: one set of stylesheets, new look`.

### Task 2: Window shell

**Files:**
- Create: `src/TitleBar.tsx`, `src/DriveCards.tsx`, `src/heat.ts`
- Modify: `src/App.tsx`, `src/Explorer.tsx` (search portal), `src/FileTable.tsx` and `src/TreeView.tsx` (size cell), `src/styles/shell.css`, `src/styles/explorer.css`, `src-tauri/tauri.conf.json` (`decorations: false`, `shadow: true`), `src-tauri/capabilities/default.json` (`core:window:allow-minimize`, `allow-toggle-maximize`, `allow-close`, `allow-start-dragging`)
- Test: `tests/heat.test.ts`

**Interfaces:**
- Produces: `heat(size: number, total: number): number` (0..1; 0 when total <= 0 or size <= 0, square-root scale, clamped); `TitleBar({ version, slotRef })`, whose centre `div.title-search` is the slot; `ExplorerProps.searchSlot: HTMLElement | null`; `DriveCards(props)` taking what the sidebar's drive section used (the status logic moves with it unchanged).

- [ ] Failing test: `heat(0,10)=0`, `heat(5,0)=0`, `heat(10,10)=1`, `heat(20,10)=1`, `heat(25,100)=0.5`.
- [ ] Implement `heat`, and use it as `--h` on the size cell's background (`color-mix` with `--heat`). Remove the bar there.
- [ ] Title bar: drag region, double click maximizes, buttons 46x32 with aria-labels 최소화 / 최대화 / 이전 크기로 / 닫기; close hover red.
- [ ] The active Explorer renders its `.search` through `createPortal` into the slot; inactive tabs render none. Ctrl+F, Esc, Enter, paste and select-all in the box behave as before: check every `contains` / `closest` / `activeElement` test in `Explorer.tsx` that assumed the box is inside `root`.
- [ ] Drive cards above the body; collapse button stored in `localStorage["fine-file.drives"]`; one-line form under 620px window height. Arrow keys: left/right move among cards, the sidebar keeps up/down.
- [ ] Update `Help.tsx` text and `aria-describedby` tips that say drives are in the left pane.
- [ ] `npm test`, `npm run build`. Commit `ui: title bar with search, drive cards, underlined tabs`.

### Task 3: Resident backend

**Files:**
- Create: `src-tauri/src/resident.rs`, `src-tauri/capabilities/tray.json` (windows `tray-card`, `quick`; `core:default`)
- Modify: `src-tauri/src/lib.rs`, `src-tauri/Cargo.toml` (tauri feature `tray-icon`; the two plugins), `src-tauri/tauri.conf.json` (main window `visible: false`), `src/api.ts`
- Test: unit tests in `resident.rs`

**Interfaces:**
- Produces (Rust): `struct AppSettings { close_to_tray: Option<bool>, hotkey: Option<String> }` in `data_dir()/app.json`, default `{ None, Some("Ctrl+Alt+F") }`, saved the way `places.rs` saves; `fn place(anchor: Rect, size: (i32,i32), work: Rect) -> (i32,i32)` pure, 8px gap, clamped to `work`; `enum CloseAction { Quit, Hide, Ask }` and `fn on_close(setting: Option<bool>, tray_ok: bool) -> CloseAction`.
- Produces (commands): `app_settings() -> { closeToTray: bool|null, hotkey: string|null, hotkeyError: string|null, autostart: boolean }`, `app_settings_set(closeToTray, hotkey, autostart)` returning the same, `show_main(path: string|null)`, `hide_main()`, `quit_app()`, `hide_quick()`, `open_settings()`.
- Produces (events to `main`): `close-asked`, `open-folder` with `{ path }`, `open-settings`. Event to `quick`: `quick-shown`.
- Produces (`api.ts`): `resident` object with the commands above in camelCase, and `residentEvents`.

- [ ] Failing tests: `on_close(_, false) == Quit`; `(None,true) == Ask`; `(Some(true),true) == Hide`; `(Some(false),true) == Quit`. `place` for a taskbar at the bottom, top, left, right, and an anchor at the work area's corner. Settings: missing file gives defaults, broken file is kept as `.bad`, unknown fields are ignored. Autostart value is `"<exe>" --hidden`, quoted.
- [ ] Implement. Autostart is `HKCU\...\CurrentVersion\Run` value `fine-file` (read back, not stored). In QA builds the value name includes the app identifier.
- [ ] Tray: Enter shows the card after 250ms, Leave hides it, left click toggles the main window, right click shows the quick panel. Tooltip text stays empty so Windows does not draw a second one.
- [ ] Windows `tray-card` (300 wide, not focusable) and `quick` (380x520, focused, hidden on blur) are built on first use, always on top, off the taskbar, no decorations, and destroyed after 5 minutes hidden.
- [ ] Close: use `on_close`. `Hide` never asks about running jobs. `Quit` and `quit_app` keep today's `confirm_close`. Session end quits.
- [ ] Single instance first in the plugin list; a second launch calls `show_main(None)`. `--hidden` starts without the window, unless the tray failed. `--mcp`, `--admin-helper`, `--scan-helper` are untouched. An update's restart must still come up.
- [ ] `cargo test`, `cargo clippy`. Commit `tray: the app stays in the tray, one instance, hotkey, autostart`.

### Task 4: Card, quick panel, settings

**Files:**
- Create: `tray-card.html`, `quick.html`, `src/tray/{card,quick}.tsx`, `src/tray/tray.css`, `src/recent.ts`, `src/AppSettings.tsx`
- Modify: `vite.config.ts` (three inputs), `src/App.tsx` (events, recent folders, 앱 설정 in the sidebar's 도구, first-close dialog), `src/Help.tsx` (topic `tray`)
- Test: `tests/recent.test.ts`

**Interfaces:**
- Consumes: Task 3's `resident`, `residentEvents`; Task 1's tokens.
- Produces: `addRecent(list: string[], path: string, max = 6): string[]` (newest first, case-insensitive, trailing slash ignored), `readRecent()`, `saveRecent(path)` on `localStorage["fine-file.recent"]`.

- [ ] Failing tests for `addRecent`: order, duplicate by case, `C:\a` equal to `C:\a\`, drive root kept as `C:\`, cap 6.
- [ ] Card: per drive a label, bar and percent (over 90% danger), running jobs as `복사 중 3개 · 64%`, then `클릭: 창 표시 또는 숨기기` and `오른쪽 클릭: 빠른 패널 열기`. Reads again every 2s only while shown. The window fits its content's height.
- [ ] Quick panel: search box focused on show and emptied; results after 120ms, an older answer never replaces a newer one; Enter opens (folder in the main window, file with its program), Ctrl+Enter shows it in the main window; arrows move; Esc closes. Empty box shows recent folders, jobs, drives with 동기화, then 창 열기 / 앱 설정 / 종료.
- [ ] First close dialog: title `창을 닫아도 계속 켜 둘까요?`, buttons `트레이에 남기기` (default) and `완전히 끄기`; Esc cancels the close.
- [ ] 앱 설정 dialog: close behaviour, hotkey (recorded from the keyboard, clearable, shows `hotkeyError`), autostart.
- [ ] `npm test`, `npm run build`. Commit `tray: hover card, quick panel, app settings`.

### Task 5: Who uses this file

**Files:**
- Create: `src-tauri/src/locks.rs`, `src/LockedBy.tsx`
- Modify: `src-tauri/src/lib.rs`, `src-tauri/Cargo.toml` (`Win32_System_RestartManager`), `src/api.ts`, `src/Explorer.tsx` (row menu item `사용 중인 프로그램 찾기…`), `src/Help.tsx`
- Test: unit tests in `locks.rs`

**Interfaces:**
- Produces: command `who_uses(paths: Vec<String>) -> { users: [{ pid, name, service: bool }], checked: u32, truncated: bool }`; `LockedBy({ paths, onClose })`.

- [ ] Failing tests: a file this test process holds open lists `std::process::id()`; the same file closed lists nobody; a folder holding that file lists it; 2,001 files give `checked == 2000` and `truncated`; a missing path is an error in Korean; links are not followed.
- [ ] Implement with `RmStartSession` / `RmRegisterResources` / `RmGetList` (retry on `ERROR_MORE_DATA`), always `RmEndSession`, off the UI thread.
- [ ] Dialog: a list of names and PIDs, `다시 확인`, and for nobody `지금 이 파일을 쓰는 프로그램이 없어요`; it says that programs run as administrator may not show, and when the 2,000 cap was met.
- [ ] All tests. Commit `locks: find the programs using a file or folder`.

### Task 6: Version and documents

**Files:**
- Modify: `package.json`, `package-lock.json`, `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`, `src-tauri/tauri.conf.json` (0.14.0 wherever 0.13.0 is), `CHANGELOG.md`, `README.md`

- [ ] CHANGELOG 0.14.0 marked `미출시`; README: tray, quick search, 사용 중인 프로그램 찾기, how to turn staying in the tray off, shortcuts, structure section.
- [ ] All tests. Commit `docs: 0.14.0`.

### Task 7: Seen in the running app

- [ ] Build the QA copy (`D:\ff-qa\sync.sh`), run it with `tools\launch.ps1` (CDP 9377).
- [ ] Screenshots at 1280x800 and 800x500, light and dark: main window, dialogs, card, quick panel. Fix what overflows or cannot be read.
- [ ] Walk the Review Focus list and the old `h*.mjs` checks; measure memory shown, hidden, and 5 minutes hidden.
