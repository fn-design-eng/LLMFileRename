# クレートに含まれていないライセンス本文

`tools/third_party_licenses.py` は、クレートにライセンス本文が無いとき、ここの `<クレート名>/` にある本文を使う。

| クレート | 本文の出どころ |
|---|---|
| alloc-stdlib | 同じリポジトリ（dropbox/rust-alloc-no-stdlib）の alloc-no-stdlib に含まれる LICENSE |
| selectors | MPL-2.0 の本文（同じ Servo の cssparser に含まれる LICENSE） |
| whichever-macros | 同じリポジトリ（shergin/whichever）の whichever に含まれる LICENSE-APACHE・LICENSE-MIT |
| base64-simd・vsimd | リポジトリ Nugine/simd の LICENSE |
| webview2-com・webview2-com-macros・webview2-com-sys | リポジトリ wravery/webview2-rs の LICENSE |
