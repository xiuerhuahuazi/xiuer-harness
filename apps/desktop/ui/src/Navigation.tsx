import { useState } from "react";
import { Icon } from "./Icon";
import { filterSessions, isSubmitKey, sessionLabel, type Workbench } from "./workbench";

type SessionsProps = Pick<Workbench, "projects" | "sessions" | "select">;

type NavigationProps = SessionsProps & Pick<Workbench, "create" | "playing" | "local"> & {
  selected: Workbench["session"];
  search: () => void;
  settings: () => void;
  collapse: () => void;
  modifier: string;
  titlebar?: "macos" | "windows";
};

export function Navigation({
  projects, sessions, selected, playing, select, create, search, settings, collapse, modifier, titlebar, local,
}: NavigationProps) {
  return (
    <nav className="navigation" aria-label="项目与会话">
      <div className="brand" data-tauri-drag-region={titlebar ? "deep" : undefined}>
        {titlebar !== "macos" && (
          <>
            <img src="/mark.svg" alt="" width="30" height="30" draggable={false} />
            <strong>Xiuer</strong>
            <span>Harness</span>
          </>
        )}
        <button className="icon-button" aria-label="收起侧栏" title="收起侧栏" onClick={collapse}>
          <Icon name="leftPanel" />
        </button>
      </div>
      {selected.id && <button className="nav-action new" onClick={() => create(selected.projectId)}>
        <Icon name="edit" />新建会话
      </button>}
      {local && <button className={selected.id ? "nav-action" : "nav-action new"}
        disabled={local.loading || !local.available} onClick={() => local.pick()}><Icon name="folder" />打开文件夹</button>}
      {local && <button className="nav-action practice-project" disabled={local.loading || !local.available}
        title="在独立临时目录创建 README.md" onClick={local.practice}><Icon name="flask" />新建审批练习</button>}
      <button className="nav-action" onClick={search}>
        <Icon name="search" />搜索会话<kbd>{modifier} K</kbd>
      </button>
      <div className="projects">
        <h2>{local ? "最近项目" : "示例项目"}</h2>
        {!projects.length && <p className="no-projects">本次还没有打开项目</p>}
        {projects.map(project => (
          <section key={project.id} aria-label={project.name}>
            <div className="project">
              <Icon name="folder" />
              <strong className="truncate" title={project.path}>{project.name}</strong>
              {local?.reviews.some(item => item.workspaceId === project.id) && <span className="review-tag">待复核</span>}
              <button className="icon-button" aria-label={`在 ${project.name} 新建会话`}
                title="在此项目新建会话" onClick={() => create(project.id)}>
                <Icon name="add" size={17} />
              </button>
            </div>
            {sessions.filter(item => item.projectId === project.id).map(item => (
              <button className="session" key={item.id} title={item.title}
                aria-current={item.id === selected.id ? "page" : undefined} onClick={() => select(item.id)}>
                <span className="truncate">{sessionLabel(item)}</span>
                {item.id === playing ? <small>{item.pendingApproval ? "待确认" : "运行中"}</small> : item.draft ? <small>草稿</small>
                  : item.selection?.provider === "ollama" ? <small>本机 Qwen</small>
                    : item.selection?.provider === "openai" && <small>OpenAI</small>}
              </button>
            ))}
          </section>
        ))}
      </div>
      <button className="nav-action settings" onClick={settings}><Icon name="settings" />设置</button>
    </nav>
  );
}

export function Search({ projects, sessions, select }: SessionsProps) {
  const [query, setQuery] = useState("");
  const matches = filterSessions(sessions, query);
  return (
    <>
      <label className="search">
        <Icon name="search" />
        <input aria-label="搜索会话" placeholder="搜索标题、消息或草稿" value={query}
          onChange={event => setQuery(event.target.value)}
          onKeyDown={event => {
            if (isSubmitKey(event.nativeEvent) && matches[0]) {
              event.preventDefault();
              select(matches[0].id);
            }
          }} />
      </label>
      <div className="results">
        {!matches.length && <p role="status">没有找到匹配的会话</p>}
        {matches.map(item => (
          <button key={item.id} onClick={() => select(item.id)}>
            <Icon name="message" size={16} />
            <span className="truncate">{sessionLabel(item)}</span>
            <small>{projects.find(project => project.id === item.projectId)?.name}</small>
          </button>
        ))}
      </div>
    </>
  );
}
