import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

// The commands the tray's pages call, read from their source, and those resident.rs lets them call.

const SRC = new URL("../src/", import.meta.url);
const read = (url: URL) => readFileSync(url, "utf8");
const API = new URL("api.ts", SRC);
const rust = (file: string) => read(new URL(`../src-tauri/src/${file}`, import.meta.url));

/** What each function of api.ts's objects calls: "ops.jobs" -> "jobs", or null (it listens to an event). */
function commands(): Map<string, string | null> {
  const found = new Map<string, string | null>();
  for (const [, object, body] of read(API).matchAll(/^export const (\w+) = \{\r?\n([\s\S]*?)^\};/gm))
    for (const [, name, code] of body.matchAll(/^ {2}(\w+):([\s\S]*?)(?=^ {2}(?:\w+:|\/\*\*|\/\/)|$(?![\s\S]))/gm))
      found.set(`${object}.${name}`, /\binvoke(?:<[^(]*>)?\(\s*"(\w+)"/.exec(code)?.[1] ?? null);
  return found;
}

/** The page's own files: `file` and all it imports from src/, but for api.ts. */
function files(file: URL, seen = new Map<string, string>()): Map<string, string> {
  if (seen.has(file.href) || file.href === API.href) return seen;
  const code = read(file);
  seen.set(file.href, code);
  for (const [, from] of code.matchAll(/^(?:import|export)\s(?!type\b)[^;]*?from\s+"(\.[^"]+)"/gm)) {
    if (/\.(png|css|svg)$/.test(from)) continue;
    const tried = (/\.tsx?$/.test(from) ? [from] : [`${from}.ts`, `${from}.tsx`]).map((f) => new URL(f, file));
    const there = tried.find((f) => {
      try {
        return read(f) !== "";
      } catch {
        return false;
      }
    });
    assert.ok(there, `${from} of ${file.href}`);
    files(there, seen);
  }
  return seen;
}

function calledBy(page: string): string[] {
  const known = commands();
  const called = new Set<string>();
  for (const [file, code] of files(new URL(`tray/${page}`, SRC))) {
    assert.doesNotMatch(code, /@tauri-apps\/api\/core|import\(/, `${file} calls through api.ts only`);
    const names = [...code.matchAll(/import\s*\{([^}]*)\}\s*from\s*"[^"]*\/api(?:\.ts)?"/g)]
      .flatMap((m) => m[1].split(","))
      .map((n) => n.trim())
      .filter((n) => n && !n.startsWith("type "));
    const said = code.replace(/^import\b[^;]*;/gm, "").replace(/\/\*[\s\S]*?\*\/|(?<!:)\/\/.*/g, "");
    for (const name of names) {
      // What is imported is an object used as `ops.jobs`; under another name it would go unseen.
      assert.match(name, /^\w+$/, file);
      for (const m of said.matchAll(new RegExp(`(?<![\\w."])${name}\\b(?:\\s*\\.\\s*(\\w+))?`, "g"))) {
        assert.ok(m[1] && known.has(`${name}.${m[1]}`), `${file}: ${m[0]} is not a function of api.ts known here`);
        const command = known.get(`${name}.${m[1]}`);
        if (command) called.add(command);
      }
    }
  }
  return [...called].sort();
}

function allowed(list: string): string[] {
  const body = new RegExp(`const ${list}: &\\[&str\\] = &\\[([^\\]]*)\\]`).exec(rust("resident.rs"));
  assert.ok(body, list);
  return [...body[1].matchAll(/"(\w+)"/g)].map((m) => m[1]).sort();
}

test("the tray's pages may call the commands they use, and no other", () => {
  assert.deepEqual(allowed("CARD_COMMANDS"), calledBy("card.tsx"));
  assert.deepEqual(allowed("QUICK_COMMANDS"), calledBy("quick.tsx"));
});

test("the commands on the lists are the app's", () => {
  const all = /generate_handler!\[([^\]]*)\]/.exec(rust("lib.rs"));
  assert.ok(all);
  const names = all[1].split(",").map((c) => c.trim().split("::").pop());
  for (const c of [...allowed("CARD_COMMANDS"), ...allowed("QUICK_COMMANDS")]) assert.ok(names.includes(c), c);
});
