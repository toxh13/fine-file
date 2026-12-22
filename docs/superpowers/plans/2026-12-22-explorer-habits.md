# Explorer Habits (0.13.0) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The list, the address bar, Back/Up, name search and AI waits behave the way Windows Explorer users expect.

**Architecture:** Decisions that can be wrong live in small pure TypeScript modules (`src/listKeys.ts`, `src/spots.ts`) tested with Node's own test runner; `Explorer.tsx` only wires them. Search quoting, variable expansion and stopping an AI request are Rust, tested with `cargo test`.

**Tech Stack:** Rust 2024 (Tauri 2), React 19 + TypeScript, `node:test`.

**Spec:** `docs/superpowers/specs/2026-12-22-explorer-habits-design.md`

## Global Constraints

- Branch `feat/explorer-habits`. Do not push, tag or release.
- No new dependency (npm or cargo).
- UI text is Korean in the app's existing tone (…어요). Code comments and commit messages are English; commits are `area: what changed` and end with `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`.
- Tree view and size map keep their keyboard behaviour.
- Never read or set a keyring key, never touch `%USERPROFILE%\.tauri`, never call a real AI service in a test.
- Rust checks: from `src-tauri`, `cargo test --release <filter>`, then `cargo clippy --all-targets -- -D warnings`. UI checks: `npx tsc --noEmit`, `npm test`.

## Review Focus

- Letters typed in a `<textarea>` or `<select>`, or in a menu, dialog or the sidebar: they stay there, the list does not jump.
- Names stored decomposed (macOS, NFD) and names with ㄲ/ㅘ/ㄳ: typing finds them.
- Back to a folder where the remembered item is gone or the folder got shorter: no error, the list is simply there.
- A folder whose real name has percent signs (`100%a%`): it opens as typed.
- Stop pressed just as the answer arrives: the answer is shown, and a stopped plan is never saved.

---

### Task 1: Quoted phrases in name search

**Files:** Modify `src-tauri/src/index.rs` (`search`, tests near `search_with_terms_and_wildcards`), `src-tauri/src/mcp.rs` (the `search` tool's query description).

**Interfaces:** Produces `fn query_words(query: &str) -> Vec<String>` in `index.rs`, used by `Index::search`.

- [ ] **Step 1: Failing tests**

```rust
#[test]
fn quotes_keep_words_together() {
    let w = |q: &str| query_words(q);
    assert_eq!(w("새 폴더"), ["새", "폴더"]);
    assert_eq!(w("\"새 폴더\""), ["새 폴더"]);
    assert_eq!(w("2026 \"새 폴더\" txt"), ["2026", "새 폴더", "txt"]);
    assert_eq!(w("\"새 폴"), ["새 폴"]);          // still typing: no closing quote yet
    assert_eq!(w("a\"b c\"d"), ["ab cd"]);
    assert_eq!(w("\"\" a"), ["a"]);
    assert!(w("\"").is_empty());
    assert!(w("  ").is_empty());
}
```

Add `search_with_a_quoted_phrase`, built like `search_with_terms_and_wildcards`: files `새 폴더 1.txt`, `폴더 새.txt`, `새폴더.txt`; `새 폴더` finds the 3, `"새 폴더"` only the first, `"*폴더 1.txt"` only the first (wildcards still work inside quotes).

- [ ] **Step 2:** `cargo test --release quote` → fails to compile (`query_words`).
- [ ] **Step 3:** Implement: a `"` toggles quoting, whitespace splits only outside it, empty words are dropped. `search` maps `query_words` through `search_term`. Update the doc comment and the MCP description (one phrase on quotes).
- [ ] **Step 4:** `cargo test --release search` and the quote tests pass; clippy clean.
- [ ] **Step 5:** Commit `search: quotes keep words together`.

### Task 2: Stop an AI explanation or plan

**Files:** Modify `src-tauri/src/ai.rs`, `src-tauri/src/lib.rs` (register `ai_stop`), `src/api.ts` or wherever `ai.explain`/`ai.plan` are defined, `src/AiPanel.tsx`.

**Interfaces:** Produces commands `ai_explain(path, run: Option<String>)`, `ai_plan(kind, path, run: Option<String>)`, `ai_stop(run: String)`; TS `ai.explain(path, run)`, `ai.plan(kind, path, run)`, `ai.stop(run)`.

Design: `static RUNS: Mutex<HashMap<String, Arc<AtomicBool>>>`; a guard registers `run` for the length of the command and removes it on drop. `fn stoppable<T: Send + 'static>(stop: Arc<AtomicBool>, work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String>` runs `work` on a thread of its own, which has `stop` in a thread-local, and looks every `CLI_TICK`: once stopped it returns `Err(STOPPED)` without waiting for the thread. In that thread `stopped()` is read by `run_cli_capped`'s loop (ends the program tree, returns `STOPPED`) and by `exchange` (before every send and while it waits to try again). Only `ask` is run through it, so `make_plan` cannot save after a stop: it gets the error from `ask`. `const STOPPED: &str = "AI 요청을 멈췄어요"`.

- [ ] **Step 1: Failing tests** (existing test helpers for CLIs and local HTTP servers in `ai.rs` where there are some)

`stopping_ends_a_cli_run`: a `cmd`/`ping` run of ~30 s through `stoppable`; stop after 300 ms; it returns `Err(STOPPED)` in under 3 s and the child is gone soon after.
`stopping_does_not_wait_for_a_server`: a local TCP listener that accepts and never answers; `Err(STOPPED)` in under 2 s.
`a_stopped_request_is_not_sent_again`: `exchange` with a `send` that counts, answers 503 and sets the stop; the count stays 1 and the result is `Err(STOPPED)`.
`an_answer_that_came_first_is_kept`: `work` returns `Ok(1)`, the stop is set afterwards; the result is `Ok(1)`.
`stopping_an_unknown_run_does_nothing`, and the run is out of `RUNS` once its guard dropped.

- [ ] **Step 2:** Run them, see them fail. **Step 3:** Implement. **Step 4:** `cargo test --release ai::` passes, clippy clean.
- [ ] **Step 5: UI.** `Busy` gets `run?: string` (`crypto.randomUUID()`, made in `send`) and `stopping?: boolean`; the helper hook gets `stop()`: only at stage `"send"` of an AI request, once; it marks `stopping` and calls `ai.stop(run)`. In `send`'s catch, when stopping, the memo gets `stopped: true` instead of an error (cleared where `error` is). A "멈추기" button (`btn small`) stands in the `ai-wait` line and in the `other` banner when that is an AI request; while stopping it is disabled and says "멈추는 중…". After it, `<p className="v06-note" role="status">멈췄어요. API로 이미 보낸 요청은 요금이 나올 수 있어요.</p>`. An answer that still comes is shown as usual.
- [ ] **Step 6:** `npx tsc --noEmit`; commit `ai: stop an explanation or a plan while waiting`.

### Task 3: Address bar keys and %VARIABLES%

**Files:** Modify `src-tauri/src/programs.rs` (`expand_env` becomes `pub(crate)` if it fits), `src-tauri/src/lib.rs` (command), `src/api.ts`, `src/Explorer.tsx` (keys near Ctrl+F, address form).

**Interfaces:** Produces command `expand_path(text: String) -> ExpandedPath { path: String, unknown: Vec<String> }` (serde), TS `api.expandPath(text)`.

- [ ] **Step 1: Failing test** `typed_variables_are_expanded`: `%SystemRoot%\System32` → the variable's value + `\System32`, `unknown` empty; `%systemroot%` too (any case); `%FF_NO_SUCH%\a` → unchanged, `unknown == ["FF_NO_SUCH"]`; `C:\100%` and `C:\a` unchanged with nothing unknown; an existing folder named `100%TEMP%` in a test temp folder stays as typed (what exists as typed is not expanded).
- [ ] **Step 2–4:** fail, implement, pass, clippy.
- [ ] **Step 5: UI.** On submit, text matching `/%[^%\\/]+%/` goes through `api.expandPath` before `typedPath`; with `unknown` not empty: `toast('"%X%"라는 환경 변수가 없어요', "error")` and nothing opens. A move made meanwhile wins (`moves.current`, as in `goTyped`). `Ctrl+L` and `Alt+D` (`isLetter`, so in 한글 too; not on repeat; not while a dialog is open): `preventDefault`, open the address for typing with all of it selected, also when it is open already.
- [ ] **Step 6:** `npx tsc --noEmit`; commit `address: Ctrl+L, Alt+D and %VARIABLES%`.

### Task 4: List keys

**Files:** Create `src/listKeys.ts`, `tests/listKeys.test.ts`. Modify `package.json` (`"test": "node --experimental-strip-types --test tests/*.test.ts"`), `.github/workflows/ci.yml` (`npm test` after `npx tsc --noEmit`), `README.md`'s sentence listing what CI runs, `src/Explorer.tsx`, `src/FileTable.tsx`, `src/GridView.tsx`.

**Interfaces:** Produces, importing nothing at run time:
- `pageStep(key: string, focus: number, count: number, page: number): number | null`
- `keysOf(name: string): string`
- `typedKey(ev: { key: string; code: string }): { key: string; hangul: boolean } | null` (`hangul`: the key came as Korean, a jamo or an IME's "Process")
- `findTyped(names: string[], focus: number, typed: string, hangul?: boolean): number`
- FileTable and GridView prop `onPage?(items: number): void`: how many items one page moves.

- [ ] **Step 1: Failing tests**

```ts
test("Home, End and pages", () => {
  assert.equal(pageStep("Home", 5, 100, 10), 0);
  assert.equal(pageStep("End", 5, 100, 10), 99);
  assert.equal(pageStep("PageDown", 5, 100, 10), 15);
  assert.equal(pageStep("PageDown", 95, 100, 10), 99);
  assert.equal(pageStep("PageUp", 5, 100, 10), 0);
  assert.equal(pageStep("PageDown", -1, 100, 10), 10);
  assert.equal(pageStep("End", -1, 0, 10), null);
  assert.equal(pageStep("a", 0, 100, 10), null);
});
test("names as two-set keys", () => {
  assert.equal(keysOf("문서"), "anstj");
  assert.equal(keysOf("문서".normalize("NFD")), "anstj");
  assert.equal(keysOf("까치"), "rkcl");       // shift does not count
  assert.equal(keysOf("과일"), "rhkdlf");
  assert.equal(keysOf("넋 A1"), "sjrt a1");
  assert.equal(keysOf("ㅋㅋ"), "zz");
});
test("a key as typed", () => {
  assert.deepEqual(typedKey({ key: "a", code: "KeyA" }), { key: "a", hangul: false });
  assert.deepEqual(typedKey({ key: "A", code: "KeyA" }), { key: "a", hangul: false });
  assert.deepEqual(typedKey({ key: "ㅁ", code: "KeyA" }), { key: "a", hangul: true });
  assert.deepEqual(typedKey({ key: "Process", code: "KeyA" }), { key: "a", hangul: true });
  assert.deepEqual(typedKey({ key: "Process", code: "Digit1" }), { key: "1", hangul: true });
  assert.deepEqual(typedKey({ key: "_", code: "Minus" }), { key: "_", hangul: false });
  assert.equal(typedKey({ key: "Enter", code: "Enter" }), null);
  assert.equal(typedKey({ key: "Process", code: "Enter" }), null);
});
test("going to what was typed", () => {
  const n = ["1", "10", "11", "Alpha", "apple", "문서", "무지개"];
  assert.equal(findTyped(n, -1, "a"), 3);
  assert.equal(findTyped(n, 3, "a"), 4);      // a new search starts after the focus
  assert.equal(findTyped(n, 4, "a"), 3);      // and goes around
  assert.equal(findTyped(n, 3, "al"), 3);     // more letters: the focused one still counts
  assert.equal(findTyped(n, 3, "ap"), 4);
  assert.equal(findTyped(n, 3, "aa"), 4);     // the same letter again: the next one
  assert.equal(findTyped(n, 0, "11"), 2);     // unless a name begins so
  assert.equal(findTyped(n, -1, "an"), 5);
  assert.equal(findTyped(n, 5, "anw"), 6);
  assert.equal(findTyped(n, 0, "zz"), -1);
  assert.equal(findTyped(n, 5, "1"), 0);
  // The letters as they are first, the same keys in Korean when no name has them; the other way
  // round when the key came as Korean.
  assert.equal(findTyped(n, -1, "a", true), 5);
  assert.equal(findTyped(n, 5, "a", true), 6);
  assert.equal(findTyped(n, 6, "a", true), 5);
  assert.equal(findTyped(n, -1, "al", true), 3);
});
```

- [ ] **Step 2–4:** `npm test` fails, implement, passes. A name matches as letters (its lower-case NFC form begins with what was typed) or as keys (its `keysOf` does). Tried in this order, the first that finds a name wins: all that was typed as letters, then as keys; then, when it is one key repeated, that key alone as letters, then as keys. `hangul` swaps letters and keys. One key alone (also repeated) looks from after the focus, more keys from the focus itself; both go around.
- [ ] **Step 5: Wiring.** In the key handler after the tree/map return: `pageStep` with no Ctrl/Alt/Meta, like the arrows (Shift: range; a focused button is blurred). Letters: no Ctrl/Alt/Meta, not `isComposing`-dependent; what was typed is kept in a ref, forgotten 1 s after the last key, on another folder, search or view, and on any other handled key; a Space counts only after another letter, and never on a focused button; a hit is `select(i, "single")`, no hit changes nothing. The handler's `typing` also covers `<textarea>` and `<select>`. One page is `max(1, floor(height / ROW) - 1)` rows in the list and `max(1, floor(height / TILE_H)) * columns` tiles in the grid.
- [ ] **Step 6: After a delete** (`doDelete`): when nothing chosen is left because it was deleted, `next` is selected as well as focused, in list and grid only (not in the tree or map, and not when the user chose something else meanwhile). Mind rows the live watcher took away before the answer came.
- [ ] **Step 7:** `npx tsc --noEmit`, `npm test`, `npx vite build --outDir D:/ff-qa/vite-out --emptyOutDir`; commit `list: Home/End/PageUp/PageDown, type to go to a name, next item after a delete`.

### Task 5: Coming back to where you were

**Files:** Create `src/spots.ts`, `tests/spots.test.ts`. Modify `src/Explorer.tsx`, `src/FileTable.tsx`, `src/GridView.tsx`.

**Interfaces:**
- Consumes: `npm test` (Task 4).
- Produces in `spots.ts`: `type Spot = { path: string; view: string; top: number; focus: string | null; selected: string[] }`; `keepSpot(spots: Map<number, Spot>, pos: number, spot: Spot | null): void`; `cutSpots(spots, from: number): void` (drops `from` and later); `spotAt(spots, pos: number, path: string): Spot | null` (null when the entry there is another folder, case ignored); `childTowards(from: string, to: string): string | null` (`D:\a\b\c` → `D:\a` gives `D:\a\b`; `D:\a` → `D:\` gives `D:\a`; `\\srv\share\a` → `\\srv\share` gives `\\srv\share\a`; not an ancestor, or the same: null; case ignored, `D:\ab` is not inside `D:\a`).
- FileTable and GridView props `onScrollTop?(top: number): void` and `start?: { top: number; focus: string | null } | null`, read when `resetKey` changes: scroll to `start.top` (else 0) and count `start.focus` as already revealed, so choosing it again does not move the view.

- [ ] **Step 1:** Failing tests for the four functions with the cases above, plus: a spot of a cut entry is gone, a spot survives going on and back. **Step 2–4:** fail, implement, pass.
- [ ] **Step 5: Wiring.** Leaving an entry (`navigate` to another folder, `go`) keeps its spot (nothing while search results show); `navigate` cuts what lies after. `go` arriving with a spot of the same view restores selection, focus, range anchor and scroll once the folder's listing is there; of another view: selection and focus only. Items that are gone are left out; with none left, only the scroll. "위로", Backspace and a click on a crumb above select `childTowards(from, to)`, silently nothing when it is not listed (hidden). Nothing is restored over what the user already chose there, nor over a "위치 보기" request. Tree and map: nothing is selected. `climb` may shift positions: `spotAt`'s path check makes that harmless.
- [ ] **Step 6:** `npx tsc --noEmit`, `npm test`, vite build as in Task 4; commit `navigation: Up selects the folder left, Back returns to the same place`.

### Task 6: Help, README, version

**Files:** Modify `src/Help.tsx` (shortcut list and the search, address, AI parts), `README.md` (shortcut table, features, version table row `v0.13`), `CHANGELOG.md`, `package.json`, `package-lock.json` (2 places), `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`, `src-tauri/tauri.conf.json`.

- [ ] **Step 1:** Document every goal of the spec in the words the UI uses. **Step 2:** Version `0.13.0`; `## [0.13.0] - 2026-12-22` with `### 추가` / `### 바뀜`. **Step 3:** `npx tsc --noEmit`; commit `docs: 0.13.0`.
