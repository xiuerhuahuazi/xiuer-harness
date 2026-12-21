import { createRoot } from "react-dom/client";
import { App } from "./App";
import { usePreview } from "./preview";
import "./styles.css";

const tauri = "isTauri" in window && window.isTauri === true;

function Desktop() {
  const workbench = usePreview();
  return <App workbench={workbench} platform={navigator.platform} tauri={tauri} />;
}

const container = document.getElementById("root");
if (!container) throw new Error("Missing desktop root");
createRoot(container).render(<Desktop />);
