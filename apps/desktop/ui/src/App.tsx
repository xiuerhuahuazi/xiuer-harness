import { useEffect, useState } from "react";
import { RecoveryNotice } from "./RecoveryNotice";
import { ApprovalPanel } from "./ApprovalPanel";
import { Conversation } from "./Conversation";
import { Icon } from "./Icon";
import { Navigation, Search } from "./Navigation";
import { Details, Modal, Settings, type Appearance } from "./Panels";
import { WindowControls, type DesktopWindow } from "./WindowControls";
import { modelLabel, type Workbench } from "./workbench";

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

export function App({ workbench, platform, desktopWindow }: {
  workbench: Workbench;
  platform: string;
  desktopWindow?: DesktopWindow;
}) {
  const { projects, sessions, session, playing, suggestions, edit, submit, stop, local } = workbench;
  const project = projects.find(item => item.id === session.projectId);
  const online = session.selection?.provider === "openai";
  const ollama = session.selection?.provider === "ollama";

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
  const titlebar = desktopWindow && (mac ? "macos" : platform.startsWith("Win") ? "windows" : undefined);
  const controls = desktopWindow && titlebar === "windows" && <WindowControls target={desktopWindow} />;
  const approval = session.pendingApproval;
  useEffect(() => {
    if (approval) {
      setModal(null);
      setDetails(true);
    }
  }, [approval?.approvalId]);
  const modalOpen = modal !== null || (drawer && details);
  // Tauri's deep drag regions skip interactive descendants, including icons inside buttons.
  const dragRegion = titlebar ? "deep" : undefined;
  const close = () => setModal(null);
  function settings() {
    local?.refreshProviders();
    setModal("settings");
  }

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
      local={local && { ...local, practice: () => { close(); local.practice(); }, pick: () => { close(); local.pick(); } }}
      select={select} modifier={modifier} titlebar={titlebar}
      create={projectId => { workbench.create(projectId); close(); }}
      search={() => setModal("search")} settings={settings}
      collapse={() => modal === "navigation" ? close() : setCollapsed(true)} />
  );
  const panel = approval && local ? <ApprovalPanel key={approval.approvalId} item={approval}
    project={project?.name ?? "项目"} directory={project?.practice ? undefined : project?.path} decide={local.approval} close={() => setDetails(false)}
    dragRegion={mac ? "deep" : undefined} stop={stop} /> : (
    <Details session={session} project={project?.name ?? "尚未选择"} path={project?.path} readable={project?.readable}
      local={!!local} close={() => setDetails(false)}
      clear={local && session.id ? async () => { if (await local.clear()) setDetails(false); } : undefined}
      clearDisabled={!!(playing || local?.sending || local?.loading || local?.updating)}
      dragRegion={mac ? dragRegion : undefined}
      stop={drawer && playing === session.id ? stop : undefined} />
  );

  return (
    <div className="app" data-theme={dark ? "dark" : "light"} data-titlebar={titlebar}>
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
            <span className="truncate" title={project?.path}>{project?.name ?? "Xiuer Harness"}</span>
            {project && <><Icon name="right" size={14} /><strong className="truncate">{session.title}</strong></>}
          </div>
          <button className="local" title="查看会话详情" onClick={() => setDetails(!details)}>
            {!local ? "本机预览" : session.archivedDemo ? "模拟历史 · 只读"
              : online ? "已选 OpenAI" : ollama ? "已选 Ollama" : modelLabel(session.selection)}
          </button>
          <button className="icon-button" aria-label="会话详情" title="会话详情"
            aria-expanded={details} onClick={() => setDetails(!details)}>
            <Icon name="rightPanel" size={19} />
          </button>
          {!modalOpen && controls}
        </header>
        <div className="session-view">
          {local && <RecoveryNotice local={local} session={session} playing={playing} />}
          {local?.error && <div className="notice" role="alert">
            {local.error}<button onClick={online ? settings : local.reconnect}>{online ? "打开设置" : "重新同步"}</button>
          </div>}
          {local && !project ? (
            <section className="conversation empty start">
              <div className="welcome">
                <img src="/flight.svg" alt="" width="232" height="112" />
                <h1>{local.loading ? "正在同步会话…" : "打开一个项目"}</h1>
                <p>选择文件夹并确认只读访问，或使用不开放文件的临时项目。</p>
              </div>
              <div className="start-actions">
                <button disabled={local.loading || !local.available} onClick={() => local.pick()}><Icon name="folder" />打开文件夹</button>
                <button disabled={local.loading || !local.available} onClick={() => local.pick(true)}>使用临时项目<Icon name="right" size={15} /></button>
              </div>
            </section>
          ) : (
            <Conversation key={session.id} session={session} playing={playing} suggestions={suggestions}
              local={local} edit={edit} submit={submit} stop={stop} resume={() => playing && select(playing)}
              details={() => setDetails(true)} settings={settings} />
          )}
          <footer>{local && !session.selection ? "打开项目后可在设置中选择模型"
            : session.archivedDemo ? "模拟会话仅供查看，未向模型发送内容"
            : online ? (local?.allowed ? "发送至 OpenAI · 可能计费" : "尚未允许向 OpenAI 发送对话")
            : local?.reviews.some(r => r.workspaceId === session.projectId) ? "该项目有待复核的文件，当前只读"
            : session.practice ? (session.mode === "confirm" ? "临时练习 · 每次修改需你确认，单轮最多写入一次" : "临时练习 · 点击「只读」可切换至逐次确认")
            : session.mode === "confirm" ? "本机 Ollama · 每次修改需单独批准，单轮最多写入一次"
            : ollama ? (project?.readable ? "本机 Ollama · 当前只读，读取结果可能保存在本机历史中" : "本机 Ollama · 未授权读取项目文件")
            : local ? "离线模拟 · 历史仅保存在本机，不读取项目文件" : "仅使用示例数据，刷新或退出后清空会话"}</footer>
        </div>
        {details && !drawer && panel}
      </main>
      {details && drawer && !modal && (
        <Modal side="right" title={approval ? "确认文件修改" : "会话详情"} close={() => setDetails(false)} controls={controls}>{panel}</Modal>
      )}
      {compact && modal === "navigation" && (
        <Modal key="nav" side="left" title="项目与会话" close={close} controls={controls}>{navigation}</Modal>
      )}
      {modal === "search" && (
        <Modal key="search" title="搜索会话" close={close} controls={controls}>
          <Search projects={projects} sessions={sessions} select={select} />
        </Modal>
      )}
      {modal === "settings" && (
        <Modal key="settings" title="设置" close={close} controls={controls}>
          <Settings appearance={appearance} change={setAppearance} modifier={modifier}
            workbench={workbench} project={project?.name} />
        </Modal>
      )}
    </div>
  );
}
