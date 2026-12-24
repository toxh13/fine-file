import { strict as assert } from "node:assert";
import { readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";

const SRC = new URL("../src/", import.meta.url);
const STYLES = new URL("styles/", SRC);

/** The tray popups' own stylesheet: with tokens.css, all they load. */
const TRAY = "../tray/tray.css";

const uncomment = (css: string) => css.replace(/\/\*[\s\S]*?\*\//g, "");
/** Read when a test asks, so a missing file fails that test and says so. */
const read = (name: string) => uncomment(readFileSync(new URL(name, STYLES), "utf8"));
const sheets = () =>
  readdirSync(STYLES)
    .filter((f) => f.endsWith(".css"))
    .map((name) => ({ name, css: read(name) }));

type Vars = Record<string, string>;

/** The variables of every ":root" block in some css. */
function rootVars(css: string): Vars {
  const vars: Vars = {};
  for (const [, body] of css.matchAll(/:root\s*\{([^}]*)\}/g))
    for (const [, name, value] of body.matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) vars[name] = value.replace(/\s+/g, " ").trim();
  return vars;
}

/** What is inside "@media (…) { … }", for the media query asked. */
function mediaBlock(css: string, query: string): string {
  const at = css.indexOf(`@media (${query})`);
  assert.notEqual(at, -1, `no @media (${query})`);
  const open = css.indexOf("{", at);
  let depth = 0;
  for (let i = open; i < css.length; i++) {
    if (css[i] === "{") depth++;
    else if (css[i] === "}" && --depth === 0) return css.slice(open + 1, i);
  }
  throw new Error("unclosed @media");
}

function themes(): { light: Vars; dark: Vars } {
  const css = read("tokens.css");
  const light = rootVars(css.slice(0, css.indexOf("@media")));
  return { light, dark: { ...light, ...rootVars(mediaBlock(css, "prefers-color-scheme: dark")) } };
}

/** WCAG 2 contrast of two "#rrggbb" colours. */
function contrast(a: string, b: string): number {
  const lum = (hex: string) => {
    assert.match(hex, /^#[0-9a-f]{6}$/i, `not a plain colour: ${hex}`);
    const [r, g, bl] = [1, 3, 5].map((i) => {
      const c = parseInt(hex.slice(i, i + 2), 16) / 255;
      return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
    });
    return 0.2126 * r + 0.7152 * g + 0.0722 * bl;
  };
  const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

const LIGHT: Vars = {
  "--bg": "#f3f3f3",
  "--panel": "#fbfbfb",
  "--line": "#e5e5e5",
  "--text": "#1b1b1b",
  "--muted": "#5f5f5f",
  "--accent": "#0067c0",
  "--sel": "#d6e6f5",
  "--radius": "8px",
  "--radius-s": "4px",
};
const DARK: Vars = {
  "--bg": "#202020",
  "--panel": "#2b2b2b",
  "--line": "#3d3d3d",
  "--text": "#f5f5f5",
  "--muted": "#b0b0b0",
  "--accent": "#4cc2ff",
  "--sel": "#2d4356",
};

test("the tokens have the design's values, light and dark", () => {
  const { light, dark } = themes();
  for (const [name, value] of Object.entries(LIGHT)) assert.equal(light[name]?.toLowerCase(), value, `light ${name}`);
  for (const [name, value] of Object.entries(DARK)) assert.equal(dark[name]?.toLowerCase(), value, `dark ${name}`);
  assert.match(light["--ease"] ?? "", /^170ms cubic-bezier\(0?\.2, ?0, ?0, ?1\)$/);
});

test("the tokens the components rely on are all there", () => {
  const { light } = themes();
  const names =
    "bg panel sidebar text muted line hover sel sel-line accent bar danger warn-bg warn-text err-bg dir file ok " +
    "grow-text shrink-text new-text shadow radius radius-s heat on-accent drive-1 drive-2 drive-3 drive-4 drive-5 ease";
  for (const n of names.split(" ")) assert.ok(light[`--${n}`], `--${n}`);
});

test("text keeps 4.5:1 on what it is drawn on, light and dark", () => {
  // Text colour, and the backgrounds it is used on.
  const pairs: [string, string[]][] = [
    ["text", ["bg", "panel", "sidebar", "sel", "hover", "heat", "bar"]],
    ["muted", ["bg", "panel", "sidebar", "sel", "hover"]],
    ["grow-text", ["panel", "sel"]],
    ["shrink-text", ["panel", "sel"]],
    ["new-text", ["panel", "sel"]],
    ["accent", ["bg", "panel"]],
    ["accent-text", ["bg", "panel", "hover", "sel"]],
    ["on-accent", ["accent"]],
    ["on-danger", ["danger"]],
    ["on-caption-close", ["caption-close"]],
    // The extension written on a file glyph.
    ["on-file", ["file"]],
    ["danger", ["bg", "panel", "hover", "sel", "err-bg"]],
    ["warn-text", ["panel", "sel", "warn-bg"]],
    ["ok", ["panel", "hover", "sel"]],
    ["safe-text", ["panel", "bg", "safe-bg"]],
    ["ai-text", ["ai-bg"]],
    // The size map's labels, on every fill.
    [
      "text",
      ("cat-system cat-program cat-dev cat-game cat-cache cat-media cat-document cat-archive cat-personal cat-other " +
        "map-rest diff-same diff-grow-lo diff-grow-hi diff-shrink-lo diff-shrink-hi diff-new").split(" "),
    ],
  ];
  for (const [theme, vars] of Object.entries(themes()))
    for (const [text, grounds] of pairs)
      for (const ground of grounds) {
        const c = contrast(vars[`--${text}`] ?? "", vars[`--${ground}`] ?? "");
        assert.ok(c >= 4.5, `${theme}: --${text} on --${ground} is ${c.toFixed(2)}:1`);
      }
});

test("every variable used is defined", () => {
  const all = [...sheets(), { name: TRAY, css: read(TRAY) }];
  const defined = new Set(all.flatMap(({ css }) => [...css.matchAll(/(--[\w-]+)\s*:/g)].map((m) => m[1])));
  // Set by the components on an element; the css gives the value until then.
  const runtime = new Set(["--preview-w", "--transfers-h", "--h", "--dot"]);
  for (const { name, css } of all)
    for (const [, v, next] of css.matchAll(/var\(\s*(--[\w-]+)\s*([,)])/g))
      assert.ok(defined.has(v) || (runtime.has(v) && next === ","), `${name} uses ${v}`);
});

test("the tray popups draw in the tokens' colours, text at 4.5:1 on every ground", () => {
  const css = read(TRAY);
  assert.doesNotMatch(css, /#[0-9a-f]{3,8}\b|\brgba?\(/i);
  const used = (rules: string, property: string) => [...rules.matchAll(new RegExp(`(?<![\\w-])${property}:\\s*var\\(--([\\w-]+)\\)`, "g"))].map((m) => m[1]);
  // The bar of a drive carries no text.
  const written = css.replace(/\.use-bar[^{]*\{[^}]*\}/g, "");
  const texts = new Set(["text", ...used(written, "color")]);
  const grounds = new Set(used(written, "background"));
  assert.ok(texts.has("muted") && grounds.has("panel") && grounds.has("sel"));
  for (const [theme, vars] of Object.entries(themes()))
    for (const text of texts)
      for (const ground of grounds) {
        const c = contrast(vars[`--${text}`] ?? "", vars[`--${ground}`] ?? "");
        assert.ok(c >= 4.5, `${theme}: --${text} on --${ground} is ${c.toFixed(2)}:1`);
      }
});

test("one entry brings in the stylesheets, tokens first", () => {
  const imports = [...read("index.css").matchAll(/@import\s+"\.\/([\w-]+)\.css"/g)].map((m) => m[1]);
  assert.deepEqual(imports, ["tokens", "shell", "explorer", "panels", "dialogs", "plans"]);
  const css = readdirSync(SRC)
    .filter((f) => /\.tsx?$/.test(f))
    .flatMap((f) => [...readFileSync(new URL(f, SRC), "utf8").matchAll(/^import\s+"([^"]+\.css)"/gm)].map((m) => `${f}: ${m[1]}`));
  assert.deepEqual(css, ["main.tsx: ./styles/index.css"]);
  const popups = [...readFileSync(new URL("tray/shared.tsx", SRC), "utf8").matchAll(/^import\s+"([^"]+\.css)"/gm)].map((m) => m[1]);
  assert.deepEqual(popups, ["../styles/tokens.css", "./tray.css"]);
});

test("a selector has one rule, not one per file that wanted a change", () => {
  const seen = new Map<string, string>();
  for (const { name, css } of sheets()) {
    // Rules inside @media, @container and @keyframes change others on purpose: only the top level counts.
    let depth = 0;
    let start = 0;
    for (let i = 0; i < css.length; i++) {
      if (css[i] === "{" && depth++ === 0) {
        const selector = css.slice(start, i).replace(/\s+/g, " ").trim();
        if (selector.startsWith("@")) continue;
        for (const s of selector.split(/,\s*(?![^(]*\))/)) seen.set(s, seen.has(s) ? `${seen.get(s)}, ${name}` : name);
      } else if (css[i] === "}" && --depth === 0) start = i + 1;
      else if (css[i] === ";" && depth === 0) start = i + 1;
    }
  }
  const twice = [...seen].filter(([, files]) => files.includes(","));
  // A selector may share a declaration with others in a list and add its own after it, in the same file.
  assert.deepEqual(twice.filter(([, files]) => new Set(files.split(", ")).size > 1), []);
});

/** Every class the ten stylesheets before these had (App.css, components.css, sidebar.css and v04–v0103.css). */
const OLD_CLASSES = `
act-compress act-mkdir act-move act-relocate act-rename act-trash actions active address admin
admin-bar admin-bar-dot admin-bar-error admin-bar-stop admin-bar-text admin-bar-warn admin-read
admin-read-dot ai-answer ai-fields ai-how ai-how-steps ai-how-tag ai-how-way ai-how-ways ai-key
ai-key-msg ai-key-state ai-panel ai-presets ai-preview ai-preview-text ai-provider ai-provider-main
ai-providers ai-settings ai-test ai-test-bad ai-test-ok ai-wait alias app arrow audio banner
banner-detail bar brand broken btn busy c-act c-date c-inst c-kind c-pub c-risk c-size c-used c-why
cat-archive cat-cache cat-dev cat-document cat-game cat-media cat-other cat-personal cat-program
cat-system caution change cmd cmd-caret cmd-dot cmd-end cmd-label cmd-menu cmd-menu-check
cmd-menu-icon cmd-menu-keys cmd-menu-label cmd-menu-row cmd-sep cmdbar conflict conflict-cancel
conflict-choices conflict-cmp conflict-folder conflict-foot conflict-label conflict-name
conflict-row conflict-side conflict-tag content crumb crumb-wrap crumbs danger del details-copy
details-hint details-icon details-loc details-preview details-scroll details-share
details-share-bar details-sub details-title details-top diff-bar diff-grow diff-method diff-new
diff-off diff-same diff-shrink dim dir dismiss divider dlg-body dlg-close dlg-foot dlg-head done
dragged dragging drive drive-actions drive-main drive-menu drive-meta drive-name drop-target
dup-binned dup-caveat dup-check dup-confirm dup-confirm-app dup-confirm-left dup-confirm-list
dup-confirm-opt dup-file dup-file-base dup-file-date dup-file-dir dup-file-name dup-file-pick
dup-group dup-group-head dup-linking dup-linking-head dup-more dup-notice dup-notice-paths
dup-notice-why dup-options dup-phase dup-progress dup-summary dup-tools dup-with-app dups empty
error explorer explorers failed fav-glyph fav-icon fav-item fav-label fav-li fav-list fav-note
fav-offer fav-offer-actions fav-pad fav-pin fav-rename fav-reordering fav-sep fav-text fav-unpin
field file file-drag fill first flyout focus fold-2 fold-3 folded free full glyph glyph-ext
grid-view grow grown hardlinks has-sub help-btn helper helper-ai-head helper-busy helper-chip
helper-follow helper-list helper-made helper-mark helper-nothing helper-pin helper-row
helper-row-desc helper-row-go helper-runs helper-scope helper-scope-where helper-send helper-tag
helper-target helper-target-row helper-to hex hidden high hl-group hl-group-tags hl-list hl-note
hl-rec hl-rec-meta icon icon-btn inbox-item inbox-list inbox-meta inbox-note inbox-root inbox-title
inbox-top info inner ins-after ins-before jev-asking jev-bar jev-engine jev-low jev-progress
jev-query jev-stop job job-bar job-current job-error-name job-errors job-errors-toggle job-lost
job-meta job-state job-title job-top judge-engines judge-models k-folder k-onedrive
k-onedrive_business keep label link live low main map-canvas map-cell map-change map-diff-bar
map-diff-new map-hatch-bg map-hatch-line map-head map-hover map-key map-legend map-links
map-message map-mind-help map-mindmap map-size map-svg map-swatch map-tip map-tip-hint map-tip-name
map-tip-removed map-tip-sub map-title map-toggle map-treemap map-view mcp-draft md md-code md-h
md-h1 md-h2 md-h3 md-list md-p md-pre md-quote md-rule md-table md-table-wrap md-url meaning menu
menu-label menu-note menu-sub mid missing mk-compress mk-moved mk-new mk-out mk-relocate mk-renamed
mk-trash modal modal-bg modes more muted name nav new nolink not-ready note num off ollama on open
optin outside pane pane-head pane-panel pane-tab pane-tabs perm pin-after pin-before pin-here place
plan-act plan-all plan-ba plan-ba-col plan-ba-tree plan-card plan-card-label plan-card-num
plan-card-sub plan-cards plan-chev plan-chg-dot plan-confirm plan-counts plan-detail plan-detail-go
plan-err plan-foot-note plan-group plan-group-fail plan-group-head plan-group-meta plan-group-name
plan-group-toggle plan-groups plan-ico plan-info plan-items plan-list-head plan-mark plan-meta
plan-more plan-more-text plan-name plan-paths-sent plan-plain plan-progress plan-q plan-reason
plan-root plan-said plan-save plan-sentence plan-step plan-step-main plan-step-risk plan-step-size
plan-summary plan-summary-app plan-summary-text plan-tools plan-totals plan-tree plan-tree-name
plan-tree-note plan-tree-row plan-tree-top plan-tree-trouble plan-view plan-views plans-inbox
preview preview-admin preview-body preview-close preview-empty preview-head preview-media
preview-meta preview-note preview-path preview-pdf preview-text preview-title primary protected
reloc-arrow reloc-body reloc-drive reloc-drive-main reloc-drives reloc-explain reloc-final
reloc-item reloc-list reloc-name reloc-paths reloc-source reloc-top reloc-when relocs rename rest
restored right risk risk-badge risk-caution risk-danger risk-safe root safe same scan scope score
score-badge search search-icon search-mode section sel sep short shrunk shut side-chev side-head
side-more side-sec side-toggle sidebar size small spacer src-ai src-mcp src-rules st-done st-draft
st-failed st-partly st-pending st-running st-skipped st-undone stack stale static status sub-arrow
syncing tab tab-close tab-label tab-new table tabs tbody td th thead tile tile-name tile-rename
tile-size tile-thumb toast toasts tool tool-badge toolbar toolbar-top tr transfers transfers-btn
transfers-head transfers-list transfers-title trash tree tree-files tree-wrap troubled twisty
uninstall-ask uninstall-path unknown update-auto update-banner update-confirm update-error
update-live update-notes update-notes-body update-progress update-settings update-steps
update-version update-warns usage v04-dialog v04-error v04-intro v04-ok v04-tag v06-act v06-callout
v06-check v06-check-main v06-code v06-code-wrap v06-copy v06-foot-note v06-jev v06-lead v06-link
v06-list v06-mcp-flag v06-note v06-risk v06-section v06-section-head v06-src v06-state v06-step
v06-warn v07-bar v07-body v07-clip v07-confirm v07-count v07-explain v07-foot-warn v07-guide
v07-guide-actions v07-guide-dots v07-guide-num v07-guide-top v07-help v07-help-body v07-help-found
v07-help-item v07-help-layout v07-help-nav v07-help-nav-item v07-help-search v07-help-section
v07-help-table v07-help-tip v07-left-table v07-made v07-name v07-num v07-old v07-pick v07-pick-main
v07-prefetch v07-prog-table v07-programs v07-row-act v07-search v07-size v07-sort v07-sort-mark
v07-sub v07-tab v07-table v07-table-wrap v07-tabs v07-tools v07-why ver view-toggle waiting warn
watching working working-stop`;

/** Not carried over: no component uses them. */
const DROPPED: Record<string, string> = {
  "preview-title": "the details pane's title became its tabs (.pane-tab)",
  "ai-panel": "the AI panel is in the side pane now (.helper), not a dialog",
  section: "the sidebar's sections became .side-sec, which fold",
  bar: "a size's share is the warmth of its cell now (.td.size, heat.ts), not a bar behind it",
  "dup-confirm-opt": "the link prompt's boxes are .dup-confirm-app and .dup-with-app",
};

test("no class of the old stylesheets is lost", () => {
  const classes = new Set(sheets().flatMap(({ css }) => [...css.matchAll(/\.([a-zA-Z][\w-]*)(?=[^{}]*\{)/g)].map((m) => m[1])));
  const old = OLD_CLASSES.trim().split(/\s+/);
  assert.ok(old.length > 600);
  assert.deepEqual(old.filter((c) => !classes.has(c) && !(c in DROPPED)), []);
  // A name dropped here must not come back in a component.
  const tsx = readdirSync(SRC)
    .filter((f) => f.endsWith(".tsx"))
    .map((f) => readFileSync(new URL(f, SRC), "utf8"))
    .join("\n");
  for (const c of Object.keys(DROPPED)) assert.doesNotMatch(tsx, new RegExp(`className=\\{?["\`][^"\`]*(?<![\\w-])${c}(?![\\w-])`), c);
});

/** What the rules of one selector outside any @media say. */
function rule(css: string, selector: string): Vars {
  const flat = css.replace(/@media[^{]*\{(?:[^{}]*\{[^{}]*\})*[^{}]*\}/g, "");
  const said: Vars = {};
  for (const [, selectors, body] of flat.matchAll(/([^{}]+)\{([^{}]*)\}/g))
    if (selectors.split(",").some((s) => s.trim() === selector))
      for (const [, name, value] of body.matchAll(/([\w-]+)\s*:\s*([^;]+);/g)) said[name] = value.trim();
  assert.ok(Object.keys(said).length, `no rule for ${selector}`);
  return said;
}

test("scrollbars are drawn here, without arrows, and are the system's in forced colours", () => {
  const all = [...sheets(), { name: TRAY, css: read(TRAY) }];
  // Either property turns ::-webkit-scrollbar off, and brings the arrows back. "none" hides the bar.
  for (const { name, css } of all) assert.doesNotMatch(css, /scrollbar-color|scrollbar-width:(?!\s*none)/, name);
  const own = mediaBlock(read("tokens.css"), "forced-colors: none");
  const strip = mediaBlock(read("shell.css"), "forced-colors: none");
  assert.match(own, /::-webkit-scrollbar-button\s*\{\s*display:\s*none/);
  for (const { name, css } of all) assert.doesNotMatch(css.replace(own, "").replace(strip, ""), /::-webkit-scrollbar/, name);
});

test("small buttons are at least 24px high (WCAG 2.5.8)", () => {
  const css = sheets().map((s) => s.css).join("\n");
  const px = (r: Vars) => Math.max(...["height", "min-height"].map((p) => parseFloat(r[p] ?? "0")));
  const small = [
    ".scan", ".scope", ".side-more", ".tab-close", ".fav-unpin", ".banner button", ".admin-bar-stop", ".status .btn.working-stop",
    ".details-copy", ".job-errors-toggle", ".update-notes summary", ".plan-group-toggle", ".plan-more", ".plan-root", ".dup-check", ".plan-all",
    ".conflict-foot label", ".btn.small",
  ];
  for (const s of small) assert.ok(px(rule(css, s)) >= 24, `${s} is ${px(rule(css, s))}px`);
  // The buttons fill it, inside a border of 1px.
  assert.ok(px(rule(css, ".search-mode")) >= 26);
  for (const s of [".side-more", ".tab-close", ".details-copy"]) assert.ok(parseFloat(rule(css, s).width) >= 24, s);
  assert.ok(parseFloat(rule(css, ".drive-actions .scan.more")["min-width"]) >= 24, "a drive's ▾ is one narrow sign");
  assert.ok(px(rule(read(TRAY), ".plain")) >= 24 && px(rule(read(TRAY), ".quick-foot button")) >= 24);
});

test("the bars of the quick panel's drives start at one place", () => {
  assert.match(rule(read(TRAY), ".quick-drive-line")["grid-template-columns"], /^minmax\(0, 1fr\) \d+px \d+px \d+px$/);
});
