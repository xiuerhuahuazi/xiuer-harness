import { useEffect, useState } from "react";
import { Conversation } from "./Conversation";
import { Icon } from "./Icon";
import { Navigation, Search } from "./Navigation";
import { Details, Modal, Settings, type Appearance } from "./Panels";
import type { Workbench } from "./workbench";

function useMedia(query: string) {
  const [matches, setMatches] = useState(() => typeof window !== "undefined" && window.matchMedia(query).matches);
  useEffect(() => {
    const media = window.matchMedia(query);
    const update = () => setMatches(media.matches);
    media.addEventListener("change", update);
    return () => media.removeEventListener("change", update);
  }, [query]);
  return matches;
}

export function App({ workbench, platform, tauri }: {
  workbench: Workbench;
  platform: string;
  tauri: boolean;
}) {
  const { projects, sessions, session, playing, suggestions, edit, submit, stop } = workbench;
  const project = projects.find(item => item.id === session.projectId)!;

  const [modal, setModal] = useState<"search" | "settings" | "navigation" | null>(null);
  const [collapsed, setCollapsed] = useState(false);
  const [details, setDetails] = useState(false);
  const [appearance, setAppearance] = useState<Appearance>("system");
  const compact = useMedia("(max-width: 779px)");
  const drawer = useMedia("(max-width: 1059px)");
  const systemDark = useMedia("(prefers-color-scheme: dark)");
  const dark = appearance === "system" ? systemDark : appearance === "dark";
  const mac = platform.startsWith("Mac");
  const modifier = mac ? "⌘" : "Ctrl";
  // Tauri's deep drag regions skip interactive descendants, including icons inside buttons.
  const dragRegion = mac && tauri ? "deep" : undefined;
  const close = () => setModal(null);

  useEffect(() => {
    if (!compact && modal === "navigation") setModal(null);
  }, [compact, modal]);

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (event.isComposing || event.keyCode === 229) return;
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        if (drawer) setDetails(false);
        setModal("search");
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [drawer]);

  function select(id: string) {
    workbench.select(id);
    close();
  }

  const navigation = (
    <Navigation projects={projects} sessions={sessions} selected={session} playing={playing}
      select={select} modifier={modifier} dragRegion={dragRegion}
      create={projectId => { workbench.create(projectId); close(); }}
      search={() => setModal("search")} settings={() => setModal("settings")}
      collapse={() => modal === "navigation" ? close() : setCollapsed(true)} />
  );
  const panel = (
    <Details session={session} project={project.name} close={() => setDetails(false)} dragRegion={dragRegion}
      stop={drawer && playing === session.id ? stop : undefined} />
  );

  return (
    <div className="app" data-theme={dark ? "dark" : "light"}>
      {!compact && !collapsed && navigation}
      <main>
        <header className="top-bar" data-tauri-drag-region={dragRegion}>
          {(compact || collapsed) && (
            <button className="icon-button" aria-label="展开侧栏" title="展开侧栏"
              onClick={() => compact ? setModal("navigation") : setCollapsed(false)}>
              <Icon name="leftPanel" />
            </button>
          )}
          <div className="breadcrumb">
            <Icon name="folder" size={17} />
            <span>{project.name}</span>
            <Icon name="right" size={14} />
            <strong className="truncate">{session.title}</strong>
          </div>
          <button className="local" title="查看本机状态" onClick={() => setDetails(!details)}>
            <i />本机预览
          </button>
          <button className="icon-button" aria-label="会话详情" title="会话详情"
            aria-expanded={details} onClick={() => setDetails(!details)}>
            <Icon name="rightPanel" size={19} />
          </button>
        </header>
        <Conversation key={session.id} session={session} playing={playing} suggestions={suggestions}
          edit={edit} submit={submit} stop={stop} resume={() => playing && select(playing)}
          details={() => setDetails(true)} />
        <footer>仅使用示例数据，刷新或退出后清空会话</footer>
      </main>
      {details && (!drawer || !modal) && (drawer
        ? <Modal side="right" title="会话详情" close={() => setDetails(false)}>{panel}</Modal>
        : panel)}
      {compact && modal === "navigation" && <Modal key="nav" side="left" title="项目与会话" close={close}>{navigation}</Modal>}
      {modal === "search" && (
        <Modal key="search" title="搜索会话" close={close}>
          <Search projects={projects} sessions={sessions} select={select} />
        </Modal>
      )}
      {modal === "settings" && (
        <Modal key="settings" title="设置" close={close}>
          <Settings appearance={appearance} change={setAppearance} modifier={modifier} />
        </Modal>
      )}
    </div>
  );
}
