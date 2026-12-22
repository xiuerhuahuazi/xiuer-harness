import { useEffect, useReducer } from "react";
import { draftError, type Message, type Project, type Session, type Workbench } from "./workbench";

// The preview replays fixed text in memory. No engine calls, paths or capabilities.
export const projects: Project[] = [
  { id: "harness", name: "xiuer-harness" },
  { id: "notes", name: "notes-app" },
];

export const suggestions = [
  { icon: "tree", label: "梳理项目结构", prompt: "梳理项目结构，说明各个模块的职责。" },
  { icon: "code", label: "审查代码", prompt: "审查这个项目，指出最值得关注的代码风险。" },
  { icon: "flask", label: "补充测试", prompt: "列出三个最需要补充的测试用例。" },
] as const;

const answers: Record<string, string[]> = {
  harness: [
    "示例项目分成三层。\n\napps/desktop 负责窗口和会话界面。\ncrates/harness 负责工具权限。\npackages/pi-worker 负责适配引擎消息。\n\n如果想调整会话布局，可以从 apps/desktop/ui 开始。",
    "优先检查权限边界。界面应只呈现操作结果，文件访问由 Rust 核验。还要确保模型返回的文字始终按纯文本显示，不能触发操作。",
    "建议先覆盖三种情况。\n\n1. 输入法确认候选字时不发送。\n2. 切换会话后草稿互相独立。\n3. 停止模拟回复后，保留已显示的内容和下一条草稿。",
  ],
  notes: [
    "笔记示例分为编辑器、笔记列表和标签筛选三个模块。编辑器维护当前草稿，列表展示摘要，筛选模块按标签缩小可见范围。",
    "优先检查切换标签时编辑器和列表的状态。列表过滤后，如果当前笔记暂时不可见，编辑器仍应保留这条笔记的草稿。",
    "建议补充三个用例。\n\n1. 空标题的笔记仍能通过正文找到。\n2. 清除标签后所有笔记重新出现。\n3. 切换笔记后，原来的草稿仍然可见。",
  ],
};

function sample(id: string, projectId: string, title: string, question: string, answer: string): Session {
  return { id, projectId, title, draft: "", messages: [
    { role: "user", text: question }, { role: "assistant", text: answer },
  ] };
}

function blank(id: string, projectId: string): Session {
  return { id, projectId, title: "新会话", draft: "", messages: [] };
}

export type Preview = {
  sessions: Session[];
  selected: string;
  replay?: { sessionId: string; answer: string; offset: number };
};

export const initialPreview: Preview = {
  sessions: [
    blank("0", "harness"),
    sample("readme", "harness", "整理 README 启动说明", "怎样让新成员更快地启动项目？",
      "建议把环境准备、依赖安装、启动方式分成三步。Windows 和 macOS 的前置条件分别列出，再给出共用的启动命令 npm run desktop。"),
    sample("policy", "harness", "检查工作区权限", "只读模式下可以使用哪些工具？",
      "只读模式允许列出目录和读取允许的文本文件。修改需要另行确认。这个预览没有访问你的本机目录。"),
    sample("filter", "notes", "排查标签筛选问题", "切换笔记后，为什么列表变空了？",
      "可以先检查上一个标签是否仍处于选中状态。如果清除标签后笔记重新出现，建议在空列表上方显示当前筛选条件。"),
  ],
  selected: "0",
};

export type Action =
  | { type: "select"; id: string }
  | { type: "new"; projectId: string }
  | { type: "edit"; text: string }
  | { type: "submit" }
  | { type: "advance" | "stop" };

export function currentSession(state: Preview) {
  return state.sessions.find(session => session.id === state.selected)!;
}

function replace(state: Preview, session: Session): Session[] {
  return state.sessions.map(item => item.id === session.id ? session : item);
}

export function previewReducer(state: Preview, action: Action): Preview {
  const session = currentSession(state);
  switch (action.type) {
    case "select":
      return state.sessions.some(item => item.id === action.id) ? { ...state, selected: action.id } : state;
    case "new": {
      if (!projects.some(project => project.id === action.projectId)) return state;
      const empty = state.sessions.find(item => item.projectId === action.projectId
        && !item.messages.length && !item.draft);
      if (empty) return { ...state, selected: empty.id };
      const next = blank(String(state.sessions.length), action.projectId);
      return { ...state, sessions: [next, ...state.sessions], selected: next.id };
    }
    case "edit":
      return { ...state, sessions: replace(state, { ...session, draft: action.text }) };
    case "submit": {
      if (state.replay || draftError(session.draft)) return state;
      const text = session.draft;
      const preset = suggestions.findIndex(item => item.prompt === text.trim());
      const answer = answers[session.projectId]?.[preset]
        ?? "这是本机模拟回复。当前没有连接模型，也没有读取你的文件。新建会话后选择下方的示例任务，可以查看对应的演示回答。";
      const title = session.messages.length ? session.title
        : suggestions[preset]?.label ?? Array.from(text.trim().split("\n")[0]!).slice(0, 32).join("");
      const messages: Message[] = [...session.messages, { role: "user", text }];
      const updated = { ...session, title, draft: "", messages };
      return {
        ...state,
        sessions: [updated, ...state.sessions.filter(item => item.id !== session.id)],
        replay: { sessionId: session.id, answer, offset: 0 },
      };
    }
    case "advance":
    case "stop": {
      const { replay } = state;
      if (!replay) return state;
      const target = state.sessions.find(item => item.id === replay.sessionId)!;
      const offset = action.type === "stop" ? replay.offset : replay.offset + 3;
      const message: Message = {
        role: "assistant", text: replay.answer.slice(0, offset), stopped: action.type === "stop",
      };
      const messages = replay.offset ? target.messages.slice(0, -1) : target.messages;
      return {
        ...state,
        sessions: replace(state, { ...target, messages: [...messages, message] }),
        replay: message.stopped || offset >= replay.answer.length ? undefined : { ...replay, offset },
      };
    }
  }
}

export function usePreview(): Workbench {
  const [state, dispatch] = useReducer(previewReducer, initialPreview);
  const playing = state.replay?.sessionId;
  useEffect(() => {
    if (!playing) return;
    const timer = window.setInterval(() => dispatch({ type: "advance" }), 85);
    return () => window.clearInterval(timer);
  }, [playing]);

  return {
    projects, suggestions, playing,
    sessions: state.sessions,
    session: currentSession(state),
    select: id => dispatch({ type: "select", id }),
    create: projectId => dispatch({ type: "new", projectId }),
    edit: text => dispatch({ type: "edit", text }),
    submit: () => dispatch({ type: "submit" }),
    stop: () => dispatch({ type: "stop" }),
  };
}
