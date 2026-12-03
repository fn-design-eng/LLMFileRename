import { useEffect, useRef, type ReactNode } from "react";
import { Icon, type IconName } from "./Icon";
import { api } from "../api";

const FOCUSABLE =
  "button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex='-1'])";

/** Tab をダイアログ内で循環させる。 */
function trapTab(e: React.KeyboardEvent, root: HTMLElement | null) {
  if (e.key !== "Tab" || !root) return;
  const items = Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE)).filter((el) => el.offsetParent !== null);
  if (items.length === 0) return;
  const first = items[0];
  const last = items[items.length - 1];
  const active = document.activeElement;
  if (e.shiftKey && (active === first || !root.contains(active))) {
    e.preventDefault();
    last.focus();
  } else if (!e.shiftKey && (active === last || !root.contains(active))) {
    e.preventDefault();
    first.focus();
  }
}

/** 開いている間だけフォーカスを預かり、閉じたら元の要素に戻す。 */
function useFocusScope(root: React.RefObject<HTMLElement | null>, target: "body" | "footer") {
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    const el = root.current;
    if (el) {
      const scope = el.querySelector<HTMLElement>(target === "footer" ? ".dlg-footer" : ".dlg-body");
      const first =
        scope?.querySelector<HTMLElement>(FOCUSABLE) ?? el.querySelector<HTMLElement>(".dlg-footer " + "button");
      first?.focus();
    }
    return () => previous?.focus?.();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
}

/** モーダルダイアログ（灰色の本体＋濃紺のタイトル帯）。Esc で onClose、Enter で onEnter。 */
export function Dialog(props: {
  title: string;
  width?: number;
  height?: number;
  /** Esc / ✕ ボタン（キャンセル相当） */
  onClose: () => void;
  /** 入力欄で Enter を押したときの既定の操作（OK 相当） */
  onEnter?: () => void;
  focus?: "body" | "footer";
  /** F1 で開くヘルプのページ名（無ければヘルプの最初のページ） */
  helpTopic?: string;
  children: ReactNode;
  footer: ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useFocusScope(ref, props.focus ?? "body");

  const onKeyDown = (e: React.KeyboardEvent) => {
    // 背後のキー操作（メニューや一覧）に伝えない
    e.stopPropagation();
    if (e.key === "F1") {
      e.preventDefault();
      void api.openHelp(props.helpTopic).catch(() => undefined);
      return;
    }
    if (e.key === "Escape") {
      e.preventDefault();
      props.onClose();
      return;
    }
    if (e.key === "Enter" && props.onEnter && !e.ctrlKey) {
      const t = e.target as HTMLElement;
      if (t.tagName === "INPUT" && (t as HTMLInputElement).type !== "checkbox" && (t as HTMLInputElement).type !== "radio") {
        e.preventDefault();
        props.onEnter();
        return;
      }
    }
    trapTab(e, ref.current);
  };

  return (
    <div className="dlg-backdrop" onKeyDown={onKeyDown}>
      <div
        className="dlg"
        role="dialog"
        aria-modal="true"
        aria-label={props.title}
        ref={ref}
        style={{ width: props.width, height: props.height }}
      >
        <div className="dlg-title">
          <span className="dlg-title-text">{props.title}</span>
          <button type="button" className="dlg-close" aria-label="閉じる" onClick={props.onClose}>
            ×
          </button>
        </div>
        <div className="dlg-body">{props.children}</div>
        <div className="dlg-footer">{props.footer}</div>
      </div>
    </div>
  );
}

export interface MessageSpec {
  kind: "error" | "warn" | "info";
  title: string;
  text: string;
}

/** メッセージボックス（アイコン＋本文＋ボタン）。onCancel があれば確認用（OK / キャンセル）。 */
export function MessageBox(props: {
  kind: "error" | "warn" | "info" | "question";
  title: string;
  text: string;
  okLabel?: string;
  cancelLabel?: string;
  onOk: () => void;
  onCancel?: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const icon: IconName = props.kind;
  useFocusScope(ref, "footer");

  const onKeyDown = (e: React.KeyboardEvent) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      (props.onCancel ?? props.onOk)();
      return;
    }
    trapTab(e, ref.current);
  };

  return (
    <div className="dlg-backdrop msgbox-backdrop" onKeyDown={onKeyDown}>
      <div
        className="dlg msgbox"
        role={props.kind === "error" ? "alertdialog" : "dialog"}
        aria-modal="true"
        aria-label={props.title}
        ref={ref}
      >
        <div className="dlg-title">
          <span className="dlg-title-text">{props.title}</span>
          <button type="button" className="dlg-close" aria-label="閉じる" onClick={props.onCancel ?? props.onOk}>
            ×
          </button>
        </div>
        <div className="dlg-body msgbox-body">
          <Icon name={icon} size={32} />
          <div className="msgbox-text">{props.text}</div>
        </div>
        <div className="dlg-footer">
          <button type="button" className="btn" onClick={props.onOk}>
            {props.okLabel ?? "OK"}
          </button>
          {props.onCancel && (
            <button type="button" className="btn" onClick={props.onCancel}>
              {props.cancelLabel ?? "キャンセル"}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
