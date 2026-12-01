import { useEffect, useRef, type ReactNode } from "react";
import type { Provider } from "../types";

export const PROVIDER_LABELS: Record<Provider, string> = {
  claudeSubscription: "Claude（サブスクリプション）",
  claudeBedrock: "Claude（Amazon Bedrock）",
  chatGptSubscription: "ChatGPT（サブスクリプション）",
};

type BannerKind = "error" | "warn" | "success" | "info";

const BANNER_ICON: Record<BannerKind, string> = {
  error: "⛔",
  warn: "⚠️",
  success: "✅",
  info: "ℹ️",
};

/** 通知バナー（デジタル庁の通知バナーに相当）。エラーは role=alert、それ以外は status。 */
export function Banner(props: {
  kind: BannerKind;
  title?: string;
  children?: ReactNode;
  onClose?: () => void;
}) {
  return (
    <div className={`banner ${props.kind}`} role={props.kind === "error" ? "alert" : "status"}>
      <span aria-hidden="true">{BANNER_ICON[props.kind]}</span>
      <div className="banner-body">
        {props.title && <strong>{props.title}</strong>}
        {props.children}
      </div>
      {props.onClose && (
        <button type="button" className="btn text small" onClick={props.onClose}>
          閉じる
        </button>
      )}
    </div>
  );
}

/** 確認ダイアログ。Esc で取り消し、Tab はダイアログ内で循環する。 */
export function ConfirmDialog(props: {
  title: string;
  children: ReactNode;
  confirmLabel: string;
  danger?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const cancelRef = useRef<HTMLButtonElement>(null);
  const { onCancel } = props;

  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    cancelRef.current?.focus();
    return () => previous?.focus?.();
  }, []);

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      onCancel();
      return;
    }
    if (e.key !== "Tab" || !ref.current) return;
    const items = ref.current.querySelectorAll<HTMLElement>("button:not(:disabled), [href], input, select, textarea");
    if (items.length === 0) return;
    const first = items[0];
    const last = items[items.length - 1];
    if (e.shiftKey && document.activeElement === first) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault();
      first.focus();
    }
  };

  return (
    <div className="dialog-backdrop" onKeyDown={onKeyDown}>
      <div className="dialog stack" role="dialog" aria-modal="true" aria-labelledby="dialog-title" ref={ref}>
        <h2 id="dialog-title">{props.title}</h2>
        <div>{props.children}</div>
        <div className="row end">
          <button type="button" className="btn outline" ref={cancelRef} onClick={props.onCancel}>
            キャンセル
          </button>
          <button type="button" className={`btn${props.danger ? " danger" : ""}`} onClick={props.onConfirm}>
            {props.confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}

/** ファイルのフルパスからファイル名を取り出す。 */
export function baseName(path: string): string {
  const i = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  return i < 0 ? path : path.slice(i + 1);
}

export function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

export function formatDateTime(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString("ja-JP");
}
