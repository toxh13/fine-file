// The list's keys that need some thought: Home/End and pages, and going to a name by typing it,
// whichever of 한/영 is on. Nothing imported, so Node's own test runner can run it (tests/).

/** Where Home, End, PageUp and PageDown move the focus; null for any other key, or an empty list. */
export function pageStep(key: string, focus: number, count: number, page: number): number | null {
  if (count === 0) return null;
  const at = Math.max(0, focus);
  switch (key) {
    case "Home":
      return 0;
    case "End":
      return count - 1;
    case "PageUp":
      return Math.max(0, at - page);
    case "PageDown":
      return Math.min(count - 1, at + page);
    default:
      return null;
  }
}

// The two-set (두벌식) keys, in Unicode's order. Shift does not count (ㄲ is ㄱ's key, ㅒ is ㅐ's);
// a compound vowel or final is the two keys it is typed with.
const FIRST = "r r s e e f a q q t t d w w c z x v g".split(" ");
const VOWEL = "k o i o j p u p h hk ho hl y n nj np nl b m ml l".split(" ");
const LAST = ["", ..."r r rt s sw sg e f fr fa fq ft fx fv fg a q qt t t d w c z x v g".split(" ")];
/** ㄱ to ㅎ on their own (U+3131 on); the vowels ㅏ to ㅣ follow them. */
const JAMO = [..."r r rt s sw sg e e f fr fa fq ft fx fv fg a q q qt t t d w w c z x v g".split(" "), ...VOWEL];

/** The name as the keys it is typed with, lower case: "문서 A" is "anstj a". */
export function keysOf(name: string): string {
  let keys = "";
  for (const c of name.normalize("NFC").toLowerCase()) {
    const code = c.codePointAt(0)!;
    const s = code - 0xac00;
    if (s >= 0 && s < 11172) keys += FIRST[Math.floor(s / 588)] + VOWEL[Math.floor((s % 588) / 28)] + LAST[s % 28];
    else keys += JAMO[code - 0x3131] ?? c;
  }
  return keys;
}

/** Keys an IME hides behind "Process", besides the letters and digits. */
const PLACES: Record<string, string> = { Space: " ", Minus: "-", Period: ".", Comma: "," };

/**
 * A key that types something, as its key on the Latin layout; null for any other. `hangul`: it came
 * as Korean, a jamo or an IME's "Process" (known by its place alone, then).
 */
export function typedKey(ev: { key: string; code: string }): { key: string; hangul: boolean } | null {
  if (ev.key === "Process") {
    const key = /^(?:Key|Digit|Numpad)([A-Z0-9])$/.exec(ev.code)?.[1].toLowerCase() ?? PLACES[ev.code];
    return key === undefined ? null : { key, hangul: true };
  }
  if ([...ev.key].length !== 1) return null;
  const jamo = JAMO[ev.key.codePointAt(0)! - 0x3131];
  return jamo === undefined ? { key: ev.key.toLowerCase(), hangul: false } : { key: jamo, hangul: true };
}

/** Whether a name may begin with the key `k`, by its first character: most names are told off by it. */
function mayBegin(name: string, k: string): boolean {
  if (k > "\x7f") return true;
  const code = name.charCodeAt(0);
  if (code < 0x80) return name[0].toLowerCase() === k;
  const s = code - 0xac00;
  return s < 0 || s >= 11172 || FIRST[Math.floor(s / 588)] === k;
}

/**
 * The name to go to for what was typed, or -1. A name is looked for by its letters, then by the
 * keys its Korean is typed with (the other way round with `hangul`); then, for one key typed again
 * and again, by that key alone. One key goes on from after the focus, more keys may stay on it;
 * both go around.
 */
export function findTyped(names: string[], focus: number, typed: string, hangul = false): number {
  const [one] = typed;
  if (one === undefined) return -1;
  const repeated = [...typed].every((c) => c === one);
  const start = repeated ? focus + 1 : Math.max(0, focus);
  // Only the beginning is looked at (100k names at every key); decomposed, a character is up to 4 long.
  const head = (name: string, want: string) => name.slice(0, want.length * 4);
  const letters = (name: string, want: string) => head(name, want).normalize("NFC").toLowerCase().startsWith(want);
  // Not a name that begins with the letters themselves: that is the other way to match.
  const keys = (name: string, want: string) => !letters(name, want) && keysOf(head(name, want)).startsWith(want);
  for (const want of repeated && typed !== one ? [typed, one] : [typed]) {
    for (const match of hangul ? [keys, letters] : [letters, keys]) {
      for (let n = 0; n < names.length; n++) {
        const i = (start + n) % names.length;
        if (mayBegin(names[i], one) && match(names[i], want)) return i;
      }
    }
  }
  return -1;
}

/**
 * Where the list goes on after a delete: from the last row deleted down to the first that stays,
 * else up from it; -1 when none does. `rows` are the paths as listed when it was asked for.
 * `stays` is asked only as far as needed: it also tells what went with its folder.
 */
export function nextStaying(rows: string[], deleted: Set<string>, stays: (path: string) => boolean): number {
  let last = rows.length - 1;
  while (last >= 0 && !deleted.has(rows[last])) last--;
  if (last < 0) return -1;
  for (let i = last + 1; i < rows.length; i++) if (stays(rows[i])) return i;
  for (let i = last - 1; i >= 0; i--) if (stays(rows[i])) return i;
  return -1;
}
