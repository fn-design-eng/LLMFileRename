import { useEffect, useState } from "react";
import { api, errorMessage } from "../api";
import { PRODUCT_NAME } from "../edition";
import { Dialog } from "./Dialog";
import { Tabs } from "./Tabs";

type Page = "app" | "thirdParty";

/** バージョン情報の「ライセンス」: 本アプリと、この版に入っている第三者のソフトウェアのライセンス。 */
export default function LicenseDialog(props: { onClose: () => void }) {
  const [page, setPage] = useState<Page>("app");
  const [texts, setTexts] = useState<{ app: string; thirdParty: string } | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    api
      .licenses()
      .then(setTexts)
      .catch((e) => setError(errorMessage(e)));
  }, []);

  const text = error ?? (texts ? texts[page] : "読み込み中…");
  return (
    <Dialog
      title="ライセンス"
      width={640}
      height={480}
      focus="footer"
      onClose={props.onClose}
      onEnter={props.onClose}
      footer={
        <button type="button" className="btn" onClick={props.onClose}>
          閉じる
        </button>
      }
    >
      <div className="license-dlg">
        <Tabs<Page>
          value={page}
          onChange={setPage}
          tabs={[
            { id: "app", label: PRODUCT_NAME },
            { id: "thirdParty", label: "第三者のソフトウェア" },
          ]}
        >
          <textarea
            className="textarea mono license-text"
            readOnly
            value={text}
            aria-label={page === "app" ? `${PRODUCT_NAME} のライセンス` : "第三者のソフトウェアのライセンス"}
          />
        </Tabs>
        <div className="hint">
          {page === "app"
            ? "このソフトウェアは MIT ライセンスで提供されます。"
            : "この版に組み込まれているソフトウェアのライセンスです。PDF の読み取りに使う pdfium.dll のライセンスは、同じフォルダの pdfium-licenses にあります。"}
        </div>
      </div>
    </Dialog>
  );
}
