import type { ReactNode } from "react";
import { describeIssue, type NameIssue } from "../filename";
import { KIND_LABEL, STATUS_LABEL, type Row } from "../rows";
import { usageRows } from "../usage";
import { formatSize } from "./ui";

function Group(props: { title: string; wide?: boolean; children: ReactNode }) {
  return (
    <fieldset className={`group${props.wide ? " wide" : ""}`}>
      <legend>{props.title}</legend>
      {props.children}
    </fieldset>
  );
}

const NONE = <span className="dim">（なし）</span>;

/** 一覧で選んだ行の詳細（グループボックスの並び）。 */
export default function DetailPane(props: {
  row: Row | null;
  issues: NameIssue[] | undefined;
  selectedCount: number;
  usdJpy: number;
}) {
  const { row: r, issues } = props;
  if (!r) {
    return (
      <div className="detail-empty">
        一覧のファイルを選ぶと、ここに根拠・モデル・メタデータなどの詳細が表示されます。
      </div>
    );
  }
  const c = r.content;
  const notes = [...(c?.notes ?? [])];
  const error = r.status === "failed" || r.status === "error" ? r.message : undefined;
  return (
    <div className="detail" aria-label="選択中のファイルの詳細">
      <div className="detail-note">{props.selectedCount > 1 ? `${props.selectedCount} 件を選択中（先頭の 1 件を表示しています）` : " "}</div>
      <div className="detail-grid">
        <Group title="ファイル">
          <dl className="kv">
            <dt>パス</dt>
            <dd className="break">{r.file.path}</dd>
            <dt>種類 / サイズ</dt>
            <dd>
              {KIND_LABEL[r.file.kind] ?? r.file.kind} / {formatSize(r.file.size)}
            </dd>
            <dt>状態</dt>
            <dd>{STATUS_LABEL[r.status]}</dd>
          </dl>
          {r.status === "unsupported" && <p className="dim">この形式のファイルは中身を読み取れないため、対象外です。</p>}
        </Group>

        <Group title="根拠">
          {r.proposal ? (
            <>
              <p className="pre-wrap">{r.proposal.reason || "（なし）"}</p>
              <p className="dim">確度: {Math.round(r.proposal.confidence * 100)}%</p>
            </>
          ) : (
            NONE
          )}
        </Group>

        <Group title="モデル / 推論強度">
          {r.proposal || r.usage ? (
            <>
              <dl className="kv">
                {r.proposal && (
                  <>
                    <dt>モデル</dt>
                    <dd className="break">{r.proposal.model ?? "不明"}</dd>
                    <dt>推論強度</dt>
                    <dd>{r.proposal.effort ?? "不明"}</dd>
                  </>
                )}
                {r.usage && usageRows(r.usage, props.usdJpy).map(([k, v]) => <MetaRow key={k} k={k} v={v} />)}
              </dl>
            </>
          ) : (
            NONE
          )}
        </Group>

        <Group title="注意">
          {notes.length === 0 && !issues ? (
            NONE
          ) : (
            <ul className="plain">
              {issues?.map((i, k) => (
                <li key={`i${k}`} className="warn-text">
                  新しい名前: {describeIssue(i)}
                </li>
              ))}
              {notes.map((n, k) => (
                <li key={`n${k}`}>{n}</li>
              ))}
            </ul>
          )}
        </Group>

        <Group title="エラー">{error ? <p className="error-text pre-wrap">{error}</p> : NONE}</Group>

        <Group title="メタデータ">
          {c && c.metadata.length > 0 ? (
            <dl className="kv">
              {c.metadata.map((m, i) => (
                <MetaRow key={`${m.key}-${i}`} k={m.key} v={m.value} />
              ))}
            </dl>
          ) : (
            NONE
          )}
        </Group>

        <Group title={`本文の先頭${c?.truncated ? "（途中まで）" : ""}`} wide>
          {c ? (
            <>
              {c.imageCount > 0 && <p className="dim">画像 {c.imageCount} 枚も LLM に送っています。</p>}
              <pre className="body-text" tabIndex={0} aria-label="取り出した本文">
                {c.text.slice(0, 3000) || "（本文なし）"}
                {c.text.length > 3000 ? "\n…（以下省略）" : ""}
              </pre>
            </>
          ) : (
            NONE
          )}
        </Group>
      </div>
    </div>
  );
}

function MetaRow({ k, v }: { k: string; v: string }) {
  return (
    <>
      <dt>{k}</dt>
      <dd className="break">{v}</dd>
    </>
  );
}
