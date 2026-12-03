import { Dialog } from "./Dialog";
import { Icon } from "./Icon";
import type { Row } from "../rows";
import { PRODUCT_DESCRIPTION, PRODUCT_NAME } from "../edition";

export function RenameConfirmDialog(props: { rows: Row[]; onOk: () => void; onCancel: () => void }) {
  const { rows } = props;
  return (
    <Dialog
      title="リネームの確認"
      width={640}
      focus="footer"
      onClose={props.onCancel}
      footer={
        <>
          <button type="button" className="btn" onClick={props.onOk}>
            OK
          </button>
          <button type="button" className="btn" onClick={props.onCancel}>
            キャンセル
          </button>
        </>
      }
    >
      <div className="confirm">
        <div className="msgbox-body">
          <Icon name="question" size={32} />
          <div className="msgbox-text">
            {rows.length} 件のファイル名を変更します。
            {"\n"}実行後は「ツール」メニューの「履歴と元に戻す」から元に戻せます。
          </div>
        </div>
        <div className="sunken table-box confirm-list">
          <table className="plain-table">
            <thead>
              <tr>
                <th scope="col">変更前</th>
                <th scope="col">変更後</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((r) => (
                <tr key={r.file.id}>
                  <td className="break">{r.file.name}</td>
                  <td className="break">{r.newName}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>
    </Dialog>
  );
}

export function AboutDialog(props: { version: string; onClose: () => void; onLicenses: () => void }) {
  return (
    <Dialog
      title="バージョン情報"
      width={420}
      focus="footer"
      onClose={props.onClose}
      onEnter={props.onClose}
      footer={
        <>
          <button type="button" className="btn" onClick={props.onClose}>
            OK
          </button>
          <button type="button" className="btn" onClick={props.onLicenses}>
            ライセンス…
          </button>
        </>
      }
    >
      <div className="msgbox-body">
        <Icon name="rename" size={32} />
        <div className="msgbox-text">
          <strong>{PRODUCT_NAME}</strong>
          {"\n"}バージョン {props.version || "不明"}
          {"\n\n"}
          {PRODUCT_DESCRIPTION}
        </div>
      </div>
    </Dialog>
  );
}
