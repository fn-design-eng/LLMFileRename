import { Dialog } from "./Dialog";
import { costCell, formatTokens, usageNote, type RunUsage } from "../usage";

const SHORT_LABELS = {
  claudeSubscription: "Claude サブスク",
  claudeBedrock: "Amazon Bedrock",
  chatGptSubscription: "ChatGPT サブスク",
} as const;

/** 今回の実行の使用量の内訳（モデルごと）。処理中に届いた分も、開いたまま更新される。 */
export default function UsageDialog(props: { usage: RunUsage; usdJpy: number; onClose: () => void }) {
  const { usage: t, usdJpy } = props;
  const kind = t.apiEquivalent ? "API 換算" : "概算料金";
  // 括弧が重ならないよう、接続先はここで短く書く。
  const label = t.provider ? SHORT_LABELS[t.provider] : null;
  const rows = Array.from(t.byModel.values());
  return (
    <Dialog
      title="使用量の内訳"
      helpTopic="usage"
      width={600}
      height={400}
      focus="footer"
      onClose={props.onClose}
      onEnter={props.onClose}
      footer={
        <button type="button" className="btn" onClick={props.onClose}>
          閉じる
        </button>
      }
    >
      <div className="usage-dlg">
        <fieldset className="group">
          <legend>今回の実行</legend>
          <dl className="kv">
            <dt>接続先</dt>
            <dd>{label ? `${label}（${kind}）` : kind}</dd>
            <dt>ファイル数</dt>
            <dd>
              {t.files} 件（うち単価未設定 {t.unpricedFiles} 件）
            </dd>
            <dt>為替レート</dt>
            <dd>1 ドル = {usdJpy} 円</dd>
          </dl>
        </fieldset>
        <div className="sunken table-box" tabIndex={0} aria-label="モデルごとの使用量">
          <table className="plain-table usage-table">
            <thead>
              <tr>
                <th scope="col">モデル</th>
                <th scope="col" className="num">
                  件数
                </th>
                <th scope="col" className="num">
                  入力
                </th>
                <th scope="col" className="num">
                  出力
                </th>
                <th scope="col" className="num">
                  キャッシュ読込
                </th>
                <th scope="col" className="num">
                  キャッシュ作成
                </th>
                <th scope="col" className="num">
                  金額
                </th>
              </tr>
            </thead>
            <tbody>
              {rows.map((m) => (
                <tr key={m.model}>
                  <td className="break">{m.model || "（不明）"}</td>
                  <td className="num">{formatTokens(m.files)}</td>
                  <td className="num">{formatTokens(m.inputTokens)}</td>
                  <td className="num">{formatTokens(m.outputTokens)}</td>
                  <td className="num">{formatTokens(m.cacheReadTokens)}</td>
                  <td className="num">{formatTokens(m.cacheWriteTokens)}</td>
                  <td className="num">{costCell(m.usd, m.unpricedFiles, m.files, usdJpy)}</td>
                </tr>
              ))}
              <tr className="total">
                <td>合計</td>
                <td className="num">{formatTokens(t.files)}</td>
                <td className="num">{formatTokens(t.inputTokens)}</td>
                <td className="num">{formatTokens(t.outputTokens)}</td>
                <td className="num">{formatTokens(t.cacheReadTokens)}</td>
                <td className="num">{formatTokens(t.cacheWriteTokens)}</td>
                <td className="num">{costCell(t.usd, t.unpricedFiles, t.files, usdJpy)}</td>
              </tr>
            </tbody>
          </table>
        </div>
        <p className="usage-note">{usageNote(t, usdJpy)}</p>
      </div>
    </Dialog>
  );
}
