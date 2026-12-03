import { readFileSync } from "node:fs";
import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";
import { filterEdition, type Edition } from "./src/help/markdown";

/** ヘルプの本文（docs/help/*.md?help）を、版に合う段落だけにして読み込む（もう一方の版の文を画面に入れない）。 */
function helpMarkdown(edition: Edition): Plugin {
  return {
    name: "llmfr-help-markdown",
    enforce: "pre",
    load(id) {
      const [path, query] = id.split("?");
      if (query !== "help" || !path.endsWith(".md")) return null;
      this.addWatchFile(path);
      const text = filterEdition(readFileSync(path, "utf-8"), edition).join("\n");
      return `export default ${JSON.stringify(text)};`;
    },
  };
}

// `--mode business` で Business 版（Amazon Bedrock 専用）の画面をビルドする。
export default defineConfig(({ mode }) => ({
  plugins: [react(), helpMarkdown(mode === "business" ? "business" : "standard")],
  define: { __BUSINESS__: JSON.stringify(mode === "business") },
  clearScreen: false,
  build: { outDir: "build", emptyOutDir: true },
  server: { host: "127.0.0.1", port: 1430, strictPort: true },
}));
