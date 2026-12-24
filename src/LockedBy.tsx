import { useCallback, useEffect, useRef, useState } from "react";
import { api, type FileUsers } from "./api";
import { Dialog } from "./Duplicates";
import { shown } from "./format";
import { headline } from "./lockedText";

/** Files, and folders, looked at for one question (MOST_FILES and MOST_FOLDERS in locks.rs). */
const MOST = (2000).toLocaleString();

/**
 * "사용 중인 프로그램 찾기…": the programs that have these files or folders, or what is in them,
 * open. It only shows them; closing them is the user's to do.
 */
export function LockedBy({ paths, onClose }: { paths: string[]; onClose(): void }) {
  const [answer, setAnswer] = useState<FileUsers | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [checking, setChecking] = useState(true);
  // The latest question asked: an answer to an earlier one, or one after the dialog closed, is
  // not shown.
  const asked = useRef(0);

  const check = useCallback(() => {
    const ask = ++asked.current;
    setChecking(true);
    api.whoUses(paths).then(
      (a) => {
        if (ask !== asked.current) return;
        setAnswer(a);
        setError(null);
        setChecking(false);
      },
      (e) => {
        if (ask !== asked.current) return;
        // What an earlier check found is not true of now.
        setAnswer(null);
        setError(String(e));
        setChecking(false);
      },
    );
  }, [paths]);

  useEffect(() => {
    check();
    return () => {
      asked.current++;
    };
  }, [check]);

  const name = shown(paths[0].slice(paths[0].lastIndexOf("\\") + 1));
  const users = answer?.users ?? [];
  const looked = [
    answer?.checked && `파일 ${answer.checked.toLocaleString()}개`,
    answer?.folders && `폴더 ${answer.folders.toLocaleString()}개`,
  ]
    .filter(Boolean)
    .join(", ");
  return (
    <Dialog className="v04-dialog locked-by" title="사용 중인 프로그램 찾기" onClose={onClose} onBackdrop={onClose}>
      <div className="dlg-head">
        <h3>사용 중인 프로그램 찾기</h3>
        <button className="dlg-close" aria-label="닫기" onClick={onClose}>
          ✕
        </button>
      </div>
      <div className="dlg-body">
        <p className="locked-what" title={paths.length === 1 ? shown(paths[0]) : undefined}>
          {paths.length === 1 ? name : `${name} 외 ${(paths.length - 1).toLocaleString()}개`}
        </p>
        {error && (
          <div className="v04-error" role="alert">
            {error}
          </div>
        )}
        <div className="locked-state" role="status">
          {checking ? "확인하는 중…" : answer && headline({ ...answer, users: users.length }, paths.length)}
        </div>
        {users.length > 0 && (
          <ul className="locked-users" aria-label="사용 중인 프로그램" aria-busy={checking}>
            {users.map((u) => (
              <li key={u.pid}>
                <span className="locked-name">{u.name}</span>
                {u.service && <span className="muted">Windows 서비스</span>}
                <span className="locked-pid">PID {u.pid}</span>
              </li>
            ))}
          </ul>
        )}
        {answer?.truncated && !answer.cut && (
          <p className="v06-note">
            <b>
              안에 든 것이 많아서 파일 {MOST}개, 폴더 {MOST}개까지만 확인했어요.
            </b>{" "}
            나머지를 쓰는 프로그램은 나오지 않아요.
          </p>
        )}
        {answer?.cut && looked && (
          <p className="v06-note">
            <b>
              시간이 오래 걸려서 {looked}까지만 확인했어요.
            </b>{" "}
            나머지를 쓰는 프로그램은 나오지 않아요.
          </p>
        )}
        {answer !== null && answer.skipped > 0 && (looked || users.length > 0) && (
          <p className="v06-note">열 수 없는 항목 {answer.skipped.toLocaleString()}개는 확인하지 못했어요. 이 계정에 권한이 없는 항목 등이에요.</p>
        )}
        {answer !== null && answer.links > 0 && (looked || users.length > 0) && (
          <p className="v06-note">
            고른 항목 중 링크 {answer.links.toLocaleString()}개는 확인하지 않았어요. 링크가 가리키는 파일이나 폴더를 직접 골라 주세요.
          </p>
        )}
        <p className="v06-note">
          관리자 권한으로 실행한 프로그램은 나오지 않을 수 있어요.
        </p>
      </div>
      <div className="dlg-foot">
        <span className="spacer" />
        {/* aria-disabled: a button that is disabled lets go of the focus. */}
        <button className="btn" aria-disabled={checking} onClick={() => !checking && check()}>
          다시 확인
        </button>
        <button className="btn" autoFocus onClick={onClose}>
          닫기
        </button>
      </div>
    </Dialog>
  );
}
