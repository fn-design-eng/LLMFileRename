import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// `--mode business` で Business 版（Amazon Bedrock 専用）の画面をビルドする。
export default defineConfig(({ mode }) => ({
  plugins: [react()],
  define: { __BUSINESS__: JSON.stringify(mode === "business") },
  clearScreen: false,
  build: { outDir: "build", emptyOutDir: true },
  server: { host: "127.0.0.1", port: 1430, strictPort: true },
}));
