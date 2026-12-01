// 日付の形式（yyyyMMdd など）の見本表示用

export const DATE_FORMATS = [
  "yyyyMMdd",
  "yyyy-MM-dd",
  "yyyy年MM月dd日",
  "yyyy年M月d日",
  "yyMMdd",
  "yyyy.MM.dd",
  "yyyy/MM/dd",
  "yyyyMM",
];

/** 形式の見本（2026 年 4 月 1 日の場合）。yyyy / yy / MM / M / dd / d を置き換える。 */
export function formatSample(fmt: string, y = 2026, m = 4, d = 1): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  return fmt.replace(/yyyy|yy|MM|M|dd|d/g, (t) => {
    switch (t) {
      case "yyyy":
        return String(y);
      case "yy":
        return pad(y % 100);
      case "MM":
        return pad(m);
      case "M":
        return String(m);
      case "dd":
        return pad(d);
      default:
        return String(d);
    }
  });
}
