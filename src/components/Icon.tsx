// 16px の小さなインライン SVG アイコン（外部の画像・フォントは使わない）

export type IconName =
  | "addFile"
  | "addFolder"
  | "play"
  | "stop"
  | "rename"
  | "clear"
  | "rules"
  | "settings"
  | "history"
  | "warn"
  | "error"
  | "info"
  | "question"
  | "back"
  | "forward"
  | "home"
  | "panes"
  | "help"
  | "book"
  | "bookOpen"
  | "page";

const PAGE = "M3.5 1.5h6l3 3v10h-9z";

export function Icon({ name, size = 16 }: { name: IconName; size?: number }) {
  return (
    <svg
      className="icon"
      width={size}
      height={size}
      viewBox="0 0 16 16"
      aria-hidden="true"
      focusable="false"
      fill="none"
      strokeLinejoin="round"
      strokeLinecap="round"
    >
      {name === "back" && <path d="M7.5 3L2.5 8l5 5V10h6V6h-6z" fill="#3c78d8" stroke="#1c3f7a" />}
      {name === "forward" && <path d="M8.5 3l5 5-5 5V10h-6V6h6z" fill="#3c78d8" stroke="#1c3f7a" />}
      {name === "home" && (
        <>
          <path d="M1.5 8L8 2l6.5 6" stroke="#7a1010" />
          <path d="M3.5 7.5v6h9v-6" fill="#f3e6c4" stroke="#6b5a2e" />
          <rect x="6.5" y="9.5" width="3" height="4" fill="#a0522d" stroke="#5a2e12" />
        </>
      )}
      {name === "panes" && (
        <>
          <rect x="1.5" y="2.5" width="13" height="11" fill="#fff" stroke="#404040" />
          <rect x="1.5" y="2.5" width="5" height="11" fill="#dfe8f6" stroke="#404040" />
        </>
      )}
      {name === "help" && (
        <>
          <circle cx="8" cy="8" r="6.5" fill="#fff" stroke="#1c3f7a" />
          <path d="M6 6.2a2 2 0 1 1 2.8 1.8c-.6.3-.8.7-.8 1.4" stroke="#1c3f7a" />
          <circle cx="8" cy="11.6" r=".6" fill="#1c3f7a" stroke="#1c3f7a" />
        </>
      )}
      {name === "book" && (
        <>
          <rect x="3.5" y="2.5" width="9" height="11" fill="#5a7fc2" stroke="#1c3f7a" />
          <path d="M5.5 2.5v11" stroke="#1c3f7a" />
        </>
      )}
      {name === "bookOpen" && (
        <>
          <path d="M1.5 4.5c2-1 4.5-1 6.5 0v9c-2-1-4.5-1-6.5 0z" fill="#fff" stroke="#1c3f7a" />
          <path d="M14.5 4.5c-2-1-4.5-1-6.5 0v9c2-1 4.5-1 6.5 0z" fill="#fff" stroke="#1c3f7a" />
        </>
      )}
      {name === "page" && (
        <>
          <path d={PAGE} fill="#fff" stroke="#404040" />
          <path d="M5.5 7.5h5M5.5 9.5h5M5.5 11.5h3" stroke="#3c78d8" />
        </>
      )}
      {name === "addFile" && (
        <>
          <path d={PAGE} fill="#fff" stroke="#404040" />
          <path d="M9.5 1.5v3h3" stroke="#404040" />
          <path d="M11 9v5M8.5 11.5h5" stroke="#1a7a1a" strokeWidth="1.8" />
        </>
      )}
      {name === "addFolder" && (
        <>
          <path d="M1.5 3.5h4.5l1.5 1.5h7v8h-13z" fill="#f5d96b" stroke="#8a6a00" />
          <path d="M11 8v5M8.5 10.5h5" stroke="#1a7a1a" strokeWidth="1.8" />
        </>
      )}
      {name === "play" && <path d="M4.5 2.5l9 5.5-9 5.5z" fill="#2e9b2e" stroke="#145214" />}
      {name === "stop" && <rect x="3" y="3" width="10" height="10" fill="#d33" stroke="#7a1010" />}
      {name === "rename" && (
        <>
          <path d={PAGE} fill="#fff" stroke="#404040" />
          <path d="M5.5 9.5l2.2 2.2 3.8-4.4" stroke="#1a7a1a" strokeWidth="1.8" />
        </>
      )}
      {name === "clear" && (
        <>
          <path d="M2.5 3.5h11v10h-11z" fill="#fff" stroke="#404040" />
          <path d="M4.5 6h7M4.5 8.5h7M4.5 11h7" stroke="#a0a0a0" />
          <path d="M8.5 7.5l5 5M13.5 7.5l-5 5" stroke="#c22" strokeWidth="1.8" />
        </>
      )}
      {name === "rules" && (
        <>
          <path d={PAGE} fill="#fff" stroke="#404040" />
          <path d="M5.5 6h4M5.5 8.5h5M5.5 11h5" stroke="#0a246a" />
        </>
      )}
      {name === "settings" && (
        <>
          <circle cx="8" cy="8" r="3" fill="#c8c8c8" stroke="#404040" />
          <path d="M8 1.5v2M8 12.5v2M1.5 8h2M12.5 8h2M3.4 3.4l1.4 1.4M11.2 11.2l1.4 1.4M12.6 3.4l-1.4 1.4M4.8 11.2l-1.4 1.4" stroke="#404040" strokeWidth="1.6" />
        </>
      )}
      {name === "history" && (
        <>
          <circle cx="8" cy="8" r="6" fill="#fff" stroke="#404040" />
          <path d="M8 4.5V8l2.5 1.5" stroke="#0a246a" strokeWidth="1.4" />
        </>
      )}
      {name === "warn" && (
        <>
          <path d="M8 1.5l6.5 12h-13z" fill="#f7d23a" stroke="#6b5200" />
          <path d="M8 6v4M8 11.6v.8" stroke="#000" strokeWidth="1.5" />
        </>
      )}
      {name === "error" && (
        <>
          <circle cx="8" cy="8" r="6.5" fill="#d33" stroke="#7a1010" />
          <path d="M5.3 5.3l5.4 5.4M10.7 5.3l-5.4 5.4" stroke="#fff" strokeWidth="1.8" />
        </>
      )}
      {name === "info" && (
        <>
          <circle cx="8" cy="8" r="6.5" fill="#2a5db0" stroke="#0a246a" />
          <path d="M8 7v4.5M8 4.4v.9" stroke="#fff" strokeWidth="1.8" />
        </>
      )}
      {name === "question" && (
        <>
          <circle cx="8" cy="8" r="6.5" fill="#2a5db0" stroke="#0a246a" />
          <path d="M6 6.2c0-1.2.9-1.9 2-1.9s2 .7 2 1.8c0 1.3-2 1.5-2 3M8 11.2v.6" stroke="#fff" strokeWidth="1.5" />
        </>
      )}
    </svg>
  );
}
