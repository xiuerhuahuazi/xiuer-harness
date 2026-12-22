import { closeSync, fsyncSync, lstatSync, openSync, readFileSync, renameSync, unlinkSync, writeFileSync } from "node:fs";
import { basename, dirname, isAbsolute } from "node:path";
import { CURRENT_SESSION_VERSION, SessionManager, type FileEntry } from "@earendil-works/pi-coding-agent";
import type { HostFrame } from "./wire.js";

function requireValid(ok: unknown): asserts ok {
  if (!ok) throw new Error("SESSION_UNAVAILABLE");
}

function fileVersion(path: string) {
  const info = lstatSync(path, { throwIfNoEntry: false, bigint: true });
  if (!info) return undefined;
  requireValid(info.isFile() && !info.isSymbolicLink() && info.nlink === 1n);
  return [info.dev, info.ino, info.size, info.mtimeNs, info.ctimeNs].join("/");
}

function entries(file: string, cwd: string, id: string): FileEntry[] {
  const text = readFileSync(file, "utf8");
  requireValid(text.endsWith("\n"));
  const lines: FileEntry[] = text.slice(0, -1).split("\n").map(line => JSON.parse(line));
  const header = lines[0];
  requireValid(header?.type === "session" && header.version === CURRENT_SESSION_VERSION
    && header.id === id && header.cwd === cwd && !header.parentSession);
  // Reject loops, orphans and duplicates before following the selected leaf.
  const seen = new Set<string>();
  for (const entry of lines.slice(1)) {
    requireValid(entry.type !== "session" && /^[a-zA-Z0-9_-]{1,80}$/.test(entry.id) && !seen.has(entry.id)
      && (entry.parentId === null || seen.has(entry.parentId)));
    seen.add(entry.id);
  }
  return lines;
}

export function project(manager: SessionManager) {
  const messages = [];
  for (const entry of manager.getBranch()) {
    if (entry.type !== "message") continue;
    const { role } = entry.message;
    if (role !== "user" && role !== "assistant") continue;
    const { content } = entry.message;
    const text = typeof content === "string" ? content
      : content.filter(c => c.type === "text").map(c => c.text).join("");
    if (text) messages.push({ role, text, messageId: entry.id });
  }
  return { items: messages.slice(-100), historyTruncated: messages.length > 100 };
}

// Only Rust supplies storage locations, via the cleared launch environment.
// Pi owns the tree. Never use the SDK's directory discovery or silently create a missing resume file.
export function openTree(frame: HostFrame, env: NodeJS.ProcessEnv = process.env) {
  const { sessionId, body } = frame;
  const { XIUER_TREE: file, XIUER_PI_ID: id, XIUER_WORKSPACE: cwd, XIUER_WORKSPACE_ID: workspace } = env;
  const resume = body.intent === "resume";
  if (!file) {
    requireValid(!resume && !id && !workspace);
    return undefined;
  }
  requireValid(id && cwd && workspace && /^[0-9a-f]{32}$/.test(id) && /^[0-9a-f]{32}$/.test(sessionId)
    && isAbsolute(file) && basename(file) === sessionId + ".jsonl" && isAbsolute(cwd)
    && (!resume || body.piSessionId === id));
  const parent = lstatSync(dirname(file));
  requireValid(parent.isDirectory() && !parent.isSymbolicLink());
  let version = fileVersion(file);
  requireValid(!!version === resume);
  const manager = SessionManager.inMemory(cwd, { id }, resume ? entries(file, cwd, id) : undefined);
  const binding = { sessionId, workspace, provider: body.provider };
  if (!resume) manager.appendCustomEntry("xiuer.binding", binding);
  const first = manager.getBranch()[0];
  requireValid(first?.type === "custom" && first.customType === "xiuer.binding"
    && JSON.stringify(first.data) === JSON.stringify(binding) && manager.getSessionId() === id);
  const history = project(manager);
  if (resume) requireValid(history.items.at(-1)?.role === "assistant");
  return {
    manager, ...history,
    commit() {
      requireValid(env.XIUER_INSPECT !== "1");
      const path = file.slice(0, -6) + ".pending";
      const current = lstatSync(dirname(file));
      requireValid(current.isDirectory() && !current.isSymbolicLink() && current.dev === parent.dev
        && current.ino === parent.ino && fileVersion(file) === version);
      if (fileVersion(path)) unlinkSync(path);
      const fd = openSync(path, "wx", 0o600);
      try {
        for (const entry of [manager.getHeader(), ...manager.getEntries()]) {
          writeFileSync(fd, JSON.stringify(entry) + "\n");
        }
        fsyncSync(fd);
      } finally { closeSync(fd); }
      requireValid(fileVersion(file) === version);
      renameSync(path, file);
      version = fileVersion(file);
    },
  };
}

export function appendFixture(manager: SessionManager, text: string, reply: string) {
  const timestamp = Date.now();
  manager.appendMessage({ role: "user", content: text, timestamp });
  manager.appendMessage({ role: "assistant", api: "openai-responses", provider: "mock", model: "fixture-v1",
    content: [{ type: "text", text: reply }], timestamp, stopReason: "stop",
    usage: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0,
      cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } } });
}
