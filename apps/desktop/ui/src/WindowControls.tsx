import type { Window as TauriWindow } from "@tauri-apps/api/window";
import { useCallback, useEffect, useRef, useState } from "react";

export type DesktopWindow = Pick<TauriWindow, "minimize" | "isMaximized" | "toggleMaximize" | "close">;

export function WindowControls({ target }: { target: DesktopWindow }) {
  const [maximized, setMaximized] = useState(false);
  const [failed, setFailed] = useState(false);
  const request = useRef(0);

  // Double-clicks and system shortcuts can change the window outside these buttons.
  const refresh = useCallback(async () => {
    const id = ++request.current;
    try {
      const value = await target.isMaximized();
      if (id === request.current) setMaximized(value);
    } catch {
      if (id === request.current) setFailed(true);
    }
  }, [target]);

  useEffect(() => {
    void refresh();
    window.addEventListener("resize", refresh);
    window.addEventListener("focus", refresh);
    return () => {
      request.current++;
      window.removeEventListener("resize", refresh);
      window.removeEventListener("focus", refresh);
    };
  }, [refresh]);

  async function run(action: "minimize" | "toggleMaximize" | "close") {
    setFailed(false);
    try {
      await target[action]();
      if (action === "toggleMaximize") await refresh();
    } catch {
      setFailed(true);
    }
  }

  const zoom = maximized ? "还原" : "最大化";
  return (
    <div className="window-controls" role="group" aria-label="窗口控制" data-tauri-drag-region="false">
      <button aria-label="最小化" title="最小化" onClick={() => run("minimize")}>
        <svg aria-hidden="true" viewBox="0 0 12 12"><path d="M1 6.5h10" /></svg>
      </button>
      <button aria-label={zoom} title={zoom} onClick={() => run("toggleMaximize")}>
        <svg aria-hidden="true" viewBox="0 0 12 12">
          {maximized
            ? <path d="M3.5 3.5v-2h7v7h-2m-7-5h7v7h-7z" />
            : <rect x="1.5" y="1.5" width="9" height="9" rx="1" />}
        </svg>
      </button>
      <button className="window-close" aria-label="关闭窗口" title="关闭窗口" onClick={() => run("close")}>
        <svg aria-hidden="true" viewBox="0 0 12 12"><path d="m1 1 10 10M11 1 1 11" /></svg>
      </button>
      {failed && <span role="alert">窗口操作失败，请重试</span>}
    </div>
  );
}
