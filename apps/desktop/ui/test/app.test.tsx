import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { renderToStaticMarkup } from "react-dom/server";
import { App } from "../src/App";
import { Details } from "../src/Panels";
import {
  currentSession, initialPreview, previewReducer, projects, suggestions, usePreview, type Action, type Preview,
} from "../src/preview";
import { draftError, filterSessions, isSubmitKey } from "../src/workbench";

const desktopWindow = {
  minimize: async () => {}, toggleMaximize: async () => {}, close: async () => {},
  isMaximized: async () => false,
};

function Screen({ state = initialPreview, platform = "Win32", tauri = true }: {
  state?: Preview;
  platform?: string;
  tauri?: boolean;
}) {
  const source = usePreview();
  return <App platform={platform} desktopWindow={tauri ? desktopWindow : undefined}
    workbench={{ ...source, session: currentSession(state), sessions: state.sessions }} />;
}

function apply(state: Preview, ...actions: Action[]) {
  return actions.reduce(previewReducer, state);
}

test("native macOS leaves room for system controls and browsers keep the brand without a title bar", () => {
  const native = renderToStaticMarkup(<Screen platform="MacIntel" />);
  assert.match(native, /class="brand" data-tauri-drag-region="deep"/);
  assert.match(native, /class="top-bar" data-tauri-drag-region="deep"/);
  assert.match(native, /aria-label="收起侧栏"/);
  assert.doesNotMatch(native, /<strong>Xiuer<\/strong>|window-controls|<button [^>]*data-tauri-drag-region/);

  const windows = renderToStaticMarkup(<Screen tauri={false} />);
  const browser = renderToStaticMarkup(<Screen platform="MacIntel" tauri={false} />);
  for (const html of [windows, browser]) {
    assert.match(html, /<strong>Xiuer<\/strong>/);
    assert.doesNotMatch(html, /data-tauri-drag-region|window-controls/);
  }
  assert.match(windows, /Ctrl K/);
  assert.match(browser, /⌘ K/);
});

test("Windows exposes one ordered set of caption buttons outside the drag targets", () => {
  const html = renderToStaticMarkup(<Screen />);
  assert.match(html, /data-titlebar="windows"/);
  assert.match(html, /class="top-bar" data-tauri-drag-region="deep"/);
  assert.match(html, /<strong>Xiuer<\/strong>/);
  assert.equal(html.match(/class="window-controls"/g)?.length, 1);
  assert.match(html, /aria-label="窗口控制" data-tauri-drag-region="false".*aria-label="最小化".*aria-label="最大化".*aria-label="关闭窗口"/);
  assert.doesNotMatch(html, /<button [^>]*data-tauri-drag-region/);
});

function config(file: string) {
  return JSON.parse(readFileSync(new URL(`../../src-tauri/${file}`, import.meta.url), "utf8")).app;
}

function checkWindowAccess(file: string, ipc: string, actions: string[]) {
  const { security } = config(file);
  assert.deepEqual(security.csp, { "connect-src": ipc });
  const [capability] = security.capabilities;
  assert.equal(security.capabilities.length, 1);
  assert.deepEqual(capability.windows, ["main"]);
  assert.equal(capability.webviews, undefined);
  assert.equal(capability.remote, undefined);
  assert.deepEqual(capability.permissions, actions.map(action => "core:window:allow-" + action));
}

test("macOS keeps native controls and grants only local main-window drag and zoom", () => {
  const base = config("tauri.conf.json");
  const [main] = base.windows;
  assert.equal(main.label, "main");
  assert.equal(main.decorations, true);
  assert.equal(main.titleBarStyle, "Overlay");
  assert.equal(main.hiddenTitle, true);
  assert.deepEqual(base.security.capabilities, []);
  assert.equal(base.security.csp["connect-src"], "'none'");
  checkWindowAccess("tauri.macos.conf.json", "ipc://localhost", ["start-dragging", "internal-toggle-maximize"]);
});

test("Windows replaces the native caption while retaining shared window limits and local-only access", () => {
  // Tauri replaces the entire windows array in a platform override.
  const [base] = config("tauri.conf.json").windows;
  const { windows } = config("tauri.windows.conf.json");
  assert.equal(windows.length, 1);
  for (const key of ["label", "title", "width", "height", "minWidth", "minHeight", "center", "dragDropEnabled"]) {
    assert.equal(windows[0][key], base[key], key);
  }
  assert.equal(windows[0].decorations, false);
  assert.equal(windows[0].resizable, true);
  checkWindowAccess("tauri.windows.conf.json", "http://ipc.localhost", [
    "start-dragging", "internal-toggle-maximize", "minimize", "is-maximized", "toggle-maximize", "close",
  ]);
});

test("the workbench discloses local simulation and exposes no remote or workspace action", () => {
  const html = renderToStaticMarkup(<Screen />);
  assert.match(html, /本机预览/);
  assert.match(html, /示例项目/);
  assert.match(html, /离线模拟.*只读/);
  assert.match(html, /刷新或退出后清空会话/);
  assert.match(html, /<textarea .*任务内容/);
  assert.match(html, /<button [^>]*disabled=""[^>]*aria-label="发送"/);
  assert.doesNotMatch(html, /<(form|input|iframe|a)\b|https?:\/\//);

  const details = renderToStaticMarkup(
    <Details session={currentSession(initialPreview)} project="example" close={() => {}} />
  );
  assert.match(details, /工作区权限.*默认只读/);
  assert.match(details, /引擎适配器.*未启动/);
});

test("only plain Enter submits, including during IME candidate confirmation in WebKit", () => {
  const enter = {
    key: "Enter", keyCode: 13, isComposing: false, shiftKey: false, ctrlKey: false,
    altKey: false, metaKey: false, repeat: false,
  };
  assert.ok(isSubmitKey(enter));
  for (const change of [
    { key: "Tab" }, { shiftKey: true }, { isComposing: true }, { keyCode: 229 },
    { ctrlKey: true }, { altKey: true }, { metaKey: true }, { repeat: true },
  ]) {
    assert.equal(isSubmitKey({ ...enter, ...change }), false);
  }
});

test("blank or oversized messages keep the draft and the limit counts UTF-8 bytes", () => {
  const limit = "你".repeat(10922) + "ab";
  assert.equal(draftError(limit), undefined);
  for (const text of ["", " \n　", limit + "a", "😃".repeat(8193)]) {
    assert.ok(draftError(text));
    const edited = apply(initialPreview, { type: "edit", text });
    assert.equal(previewReducer(edited, { type: "submit" }), edited);
    assert.equal(currentSession(edited).draft, text);
  }
});

test("new sessions reuse only an empty slot in the same project and preserve all other drafts", () => {
  const first = apply(initialPreview, { type: "edit", text: "草稿 A" });
  const another = apply(first, { type: "new", projectId: "notes" });
  assert.equal(currentSession(another).draft, "");
  assert.equal(currentSession(another).projectId, "notes");
  assert.equal(apply(another, { type: "new", projectId: "notes" }).sessions.length, another.sessions.length);
  const back = apply(another, { type: "edit", text: "草稿 B" }, { type: "select", id: first.selected });
  assert.equal(currentSession(back).draft, "草稿 A");
  assert.equal(filterSessions(back.sessions, "  草稿 b ")[0]?.id, another.selected);
  assert.equal(filterSessions(back.sessions, "readme")[0]?.id, "readme");
  assert.equal(filterSessions(back.sessions, "前置条件")[0]?.id, "readme");
  assert.equal(filterSessions(back.sessions, "无匹配").length, 0);
  assert.equal(apply(back, { type: "select", id: "missing" }), back);
  assert.equal(apply(back, { type: "new", projectId: "missing" }), back);
});

test("switching projects never redirects an in-progress reply or sends a pending draft", () => {
  const running = apply(initialPreview, { type: "edit", text: suggestions[0].prompt }, { type: "submit" });
  const away = apply(running, { type: "select", id: "filter" }, { type: "edit", text: "下一条" });
  assert.equal(apply(away, { type: "submit" }), away);
  const progressed = apply(away, { type: "advance" }, { type: "advance" });
  assert.equal(currentSession(progressed).draft, "下一条");
  const back = apply(progressed, { type: "select", id: running.selected }, { type: "stop" });
  const messages = currentSession(back).messages;
  assert.equal(messages.length, 2);
  assert.equal(messages[1]?.text.length, 6);
  assert.ok(messages[1]?.stopped);
  assert.equal(apply(back, { type: "stop" }, { type: "advance" }), back);
  assert.ok(apply(back, { type: "edit", text: "重新发送" }, { type: "submit" }).replay);
});

test("each example plays one complete answer, preserving text typed while it plays", () => {
  for (const project of projects) {
    for (const item of suggestions) {
      let state = apply(initialPreview, { type: "new", projectId: project.id },
        { type: "edit", text: item.prompt }, { type: "submit" }, { type: "edit", text: "稍后继续" });
      const answer = state.replay!.answer;
      assert.doesNotMatch(answer, /没有连接模型/);
      for (let i = 0; i < 100 && state.replay; i++) state = apply(state, { type: "advance" });
      const session = currentSession(state);
      assert.equal(state.replay, undefined);
      assert.equal(session.draft, "稍后继续");
      assert.equal(session.messages.length, 2);
      assert.equal(session.messages[1]?.text, answer);
    }
  }
});

test("untrusted markup stays text in titles, drafts and messages", () => {
  const text = "<img onerror='alert(1)'><script>1</script>";
  const state = apply(initialPreview, { type: "edit", text }, { type: "submit" }, { type: "edit", text });
  const html = renderToStaticMarkup(<Screen state={state} />);
  assert.ok(html.includes("&lt;img"));
  assert.doesNotMatch(html, /<img onerror|<script>/);
});
