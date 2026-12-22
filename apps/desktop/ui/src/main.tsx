import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { usePreview } from "./preview";
import { useLocal } from "./local";
import "./styles.css";

const desktopWindow = isTauri() ? getCurrentWindow() : undefined;
const useWorkbench = desktopWindow ? useLocal : usePreview;

function Desktop() {
  const workbench = useWorkbench();
  return <App workbench={workbench} platform={navigator.platform} desktopWindow={desktopWindow} />;
}

const container = document.getElementById("root");
if (!container) throw new Error("Missing desktop root");
createRoot(container).render(<Desktop />);
