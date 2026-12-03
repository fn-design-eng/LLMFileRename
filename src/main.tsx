import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import HelpApp from "./components/HelpApp";
import "./styles.css";

// 同じ画面を、本体のウィンドウ（main）とヘルプのウィンドウ（?window=help）で使い分ける。
const params = new URLSearchParams(window.location.search);
const help = params.get("window") === "help";

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>{help ? <HelpApp topic={params.get("topic")} /> : <App />}</React.StrictMode>,
);
