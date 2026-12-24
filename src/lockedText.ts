/** What a check for the programs using files came to: `FileUsers` (api.ts), with its users counted. */
export interface Checked {
  users: number;
  checked: number;
  folders: number;
  skipped: number;
  links: number;
  truncated: boolean;
  cut: boolean;
}

/**
 * The result in one sentence, the one that is read out. "Nobody" is said only of a complete check;
 * else it says that it is about what was looked at. `picked`: how many items were asked about.
 */
export function headline(a: Checked, picked: number): string {
  if (a.users) return `${a.users.toLocaleString()}개 프로그램이 쓰고 있어요`;
  if (!a.checked && !a.folders) {
    if (a.cut) return "시간이 모자라서 확인하지 못했어요. 다시 확인해 주세요";
    if (a.skipped) return "열 수 없는 항목이라 어떤 프로그램이 쓰는지 확인하지 못했어요";
    return "링크가 가리키는 곳은 확인하지 않아요";
  }
  if (a.cut || a.truncated || a.skipped || a.links) return "확인한 곳에서는 쓰는 프로그램을 찾지 못했어요";
  const what = picked > 1 ? "항목들을" : a.folders ? "폴더를" : "파일을";
  return `지금 이 ${what} 쓰는 프로그램이 없어요`;
}
