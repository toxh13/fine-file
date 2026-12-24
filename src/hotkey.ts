// The key combination that opens the quick panel, taken down from the keyboard and shown. Nothing
// imported, so Node's own test runner can run it (tests/).

/** Keys besides letters, digits and F1 to F24, as resident.rs reads them, and how they are shown. */
const KEYS: Record<string, string> = {
  Space: "Space",
  Tab: "Tab",
  Enter: "Enter",
  Backspace: "Backspace",
  Insert: "Insert",
  Delete: "Delete",
  Home: "Home",
  End: "End",
  PageUp: "PageUp",
  PageDown: "PageDown",
  ArrowUp: "↑",
  ArrowDown: "↓",
  ArrowLeft: "←",
  ArrowRight: "→",
  Backquote: "`",
  Minus: "-",
  Equal: "=",
  BracketLeft: "[",
  BracketRight: "]",
  Backslash: "\\",
  Semicolon: ";",
  Quote: "'",
  Comma: ",",
  Period: ".",
  Slash: "/",
  NumpadAdd: "숫자판 +",
  NumpadSubtract: "숫자판 -",
  NumpadMultiply: "숫자판 *",
  NumpadDivide: "숫자판 /",
  NumpadDecimal: "숫자판 .",
  NumpadEnter: "숫자판 Enter",
};

/** Held with another key: nothing to take down yet. */
const HELD = /^(Control|Alt|Shift|Meta)(Left|Right)$/;

/** The key's name in a hotkey, by its place on the keyboard (한/영 changes the character); null for one that cannot be used. */
function keyName(code: string): string | null {
  const plain = /^(?:Key([A-Z])|Digit([0-9])|(F(?:[1-9]|1[0-9]|2[0-4])|Numpad[0-9]))$/.exec(code);
  if (plain) return plain[1] ?? plain[2] ?? plain[3];
  return code in KEYS ? code : null;
}

type Press = Pick<KeyboardEvent, "code" | "ctrlKey" | "altKey" | "shiftKey" | "metaKey">;

/** What a key press means for a hotkey: one, why it cannot be one, or null while only Ctrl and the like are held. */
export function readHotkey(ev: Press): { hotkey: string } | { refuse: string } | null {
  if (HELD.test(ev.code)) return null;
  const key = keyName(ev.code);
  if (key === null) return { refuse: "이 키는 단축키로 쓸 수 없어요. 글자, 숫자, F1~F12 같은 키를 눌러 주세요" };
  if (!ev.ctrlKey && !ev.altKey && !ev.metaKey) {
    return { refuse: "Ctrl, Alt, Win 중 하나를 함께 눌러 주세요. 이 키만으로는 다른 프로그램에서 그 키를 못 쓰게 돼요" };
  }
  if (key === "F4" && ev.altKey) return { refuse: "Alt + F4는 창을 닫는 키라서 쓸 수 없어요" };
  if (ev.ctrlKey && !ev.altKey && !ev.shiftKey && !ev.metaKey && !/^F\d+$/.test(key)) {
    return { refuse: "Ctrl과 키 하나는 복사, 붙여넣기처럼 다른 프로그램에서 쓰는 단축키예요. Alt나 Shift도 함께 눌러 주세요" };
  }
  const held = [ev.ctrlKey && "Ctrl", ev.altKey && "Alt", ev.shiftKey && "Shift", ev.metaKey && "Super"].filter(Boolean);
  return { hotkey: [...held, key].join("+") };
}

/** A hotkey as the keys are labelled: "Ctrl+Alt+F" is "Ctrl + Alt + F". */
export function hotkeyLabel(hotkey: string): string {
  return hotkey
    .split("+")
    .map((k) => (k === "Super" ? "Win" : (KEYS[k] ?? k.replace(/^Numpad/, "숫자판 "))))
    .join(" + ");
}
