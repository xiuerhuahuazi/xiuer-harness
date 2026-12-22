import { ToolCards } from "./ToolCards";
import { Fragment, useEffect, useRef } from "react";
import { Icon } from "./Icon";
import { draftError, isSubmitKey, modelLabel, runLabel, type Workbench } from "./workbench";

type ConversationProps = Pick<Workbench, "session" | "suggestions" | "playing" | "edit" | "submit" | "stop" | "local"> & {
  resume: () => void;
  details: () => void;
  settings: () => void;
};

export function Conversation({
  session, suggestions, playing, edit, submit, stop, resume, details, local, settings,
}: ConversationProps) {
  const { messages, draft } = session;
  const field = useRef<HTMLTextAreaElement>(null);
  const timeline = useRef<HTMLDivElement>(null);
  const follow = useRef(true);
  const tools = session.tools ?? [];
  const liveRuns = new Set(messages.filter(m => m.role === "user").map(m => m.runId));
  const history = tools.filter(tool => !liveRuns.has(tool.runId));
  const empty = messages.length === 0 && !tools.length;
  const error = draftError(draft);
  const active = playing === session.id;
  const online = session.selection?.provider === "openai";
  const ollama = session.selection?.provider === "ollama";
  const locked = !!(session.archivedDemo || session.historyError || session.workspaceAvailable === false || playing || local?.sending || local?.loading || local?.updating || (online && !local?.allowed));
  const readable = local && (session.practice || (session.readable && (online || ollama)));
  const blocked = local?.reviews.some(r => r.workspaceId === session.projectId);
  const stopTitle = online || ollama || session.practice ? "停止任务" : "停止模拟";
  const composing = useRef(false);

  useEffect(() => {
    const el = timeline.current;
    if (el && follow.current) el.scrollTop = el.scrollHeight;
  }, [messages, session.tools]);

  function send() {
    if (error || locked || composing.current) return;
    follow.current = true;
    submit();
    field.current?.focus();
  }

  return (
    <div className={empty ? "conversation empty" : "conversation"}>
      {empty ? (
        <div className="welcome">
          <img src="/flight.svg" alt="" width="232" height="112" />
          <h1>{session.practice && session.workspaceAvailable && !session.historyError ? "试一次文件审批" : session.historyError ? "无法恢复会话" : session.run?.state === "interrupted" ? "上次任务已中断" : "今天想做点什么？"}</h1>
          {ollama && !session.practice && !session.historyError && !session.run &&
            <p className="model-hint">使用本机模型前，请在当前设备上启动 Ollama。可在「网络诊断」中测试连接。</p>}
          {session.practice && session.workspaceAvailable && <p className="practice-hint">临时目录中已准备好 README.md。{session.mode === "confirm"
            ? "发送下方示例任务，查看差异后再决定是否写入。" : "切换到「逐次确认」即可练习修改。"}</p>}
          {session.run?.reason && <p className="empty-reason">{session.run.reason}</p>}
        </div>
      ) : (
        <div ref={timeline} className="timeline" role="log" aria-label="消息记录"
          onScroll={event => {
            const el = event.currentTarget;
            follow.current = el.scrollHeight - el.clientHeight - el.scrollTop < 60;
          }}>
          <div className="column">
            {session.historyTruncated && <p className="history-limit">仅展示当前分支最近 100 条消息</p>}
            {history.length > 0 && <details className="tool-history" open={!messages.length || undefined}>
              <summary>历史工具记录 · {history.length}</summary>
              <ToolCards tools={history} />
            </details>}
            {messages.map((message, index) => (
              <Fragment key={message.messageId ? [message.runId, message.role, message.messageId].join("/") : index}>
              <article className={message.role}>
                {message.role === "assistant" && (
                  <div className="speaker">
                    <img src="/mark.svg" alt="" width="23" height="23" />Xiuer
                    <span>{online ? "OpenAI" : ollama ? modelLabel(session.selection) : message.stopped ? "模拟已停止" : "模拟回复"}</span>
                  </div>
                )}
                {message.text && <p>{message.text}</p>}
              </article>
              {message.role === "user" && <ToolCards tools={tools.filter(t => t.runId === message.runId)} />}
              </Fragment>
            ))}
            {session.fileOutcome === "verified" && <div className="file-verified" role="status"><Icon name="shield" size={16} />改动已写入，磁盘核验通过</div>}
            {session.fileOutcome === "target_present" && <p className="file-verified">重启核对后，目标内容已存在。未重新写入。</p>}
            {session.fileOutcome === "original_present" && <p className="file-verified">重启核对后，文件仍为原版本。</p>}
            {session.fileOutcome === "acknowledged" && <p className="file-verified">已保留现状并结束复核。</p>}
            {session.fileOutcome === "needs_review" && !blocked && <div className="history-warning" role="alert">文件结果待核对。请重启应用以检查磁盘状态。</div>}
            {active && <p className="progress" role="status">{local ? runLabel(session) : "正在模拟回复…"}</p>}
            {!active && session.run?.reason && <div className="outcome" role="status">
              {session.run.reason}
              {online && <button onClick={settings}>打开设置</button>}
              {["failed", "interrupted"].includes(session.run.state) && !draft
                && messages.some(m => m.role === "user" && m.runId === session.run?.runId) && (
                <button onClick={() => {
                  edit(messages.findLast(item => item.role === "user" && item.runId === session.run?.runId)?.text ?? "");
                  field.current?.focus();
                }}>放回输入框</button>
              )}
            </div>}
          </div>
        </div>
      )}
      <div className="column input-area">
        {session.workspaceAvailable === false && <p className="history-warning" role="alert">
          项目已移动或被替换，历史仍可查看。请重新选择项目。
        </p>}
        {session.historyError && <p className="history-warning" role="alert">
          无法核对本机历史，已暂停发送。请检查历史目录或新建会话。
        </p>}
        {active && session.pendingApproval && <button className="resume show-approval" onClick={details}>
          <Icon name="edit" size={16} />查看待确认的差异<Icon name="right" size={14} />
        </button>}
        {playing && !active && (
          <button className="resume" onClick={resume}>返回运行中会话<Icon name="right" size={14} /></button>
        )}
        {online && !local?.allowed && <button className="resume" onClick={settings}>
          <Icon name="shield" size={16} />设置密钥与发送授权<Icon name="right" size={14} />
        </button>}
        {session.archivedDemo ? <button className="resume" onClick={settings}>
          开发版模拟会话仅供查看，选择模型新建会话<Icon name="right" size={14} />
        </button> : <div className="composer">
          <textarea ref={field} aria-label="任务内容"
            placeholder={empty ? "描述你的任务，或试试下面的建议…" : "继续输入任务…"}
            rows={empty ? 3 : 2} value={draft} spellCheck={false}
            onCompositionStart={() => { composing.current = true; }}
            onCompositionEnd={() => { composing.current = false; }}
            onChange={event => edit(event.target.value)}
            onKeyDown={event => {
              if (!composing.current && isSubmitKey(event.nativeEvent)) {
                event.preventDefault();
                send();
              }
            }} />
          <div className="toolbar">
            <button className="mode" onClick={local ? settings : details} title={local ? "模型与授权" : "查看会话详情"}>
              <Icon name={ollama ? "laptop" : "layers"} size={17} />{local ? modelLabel(session.selection) : "离线模拟"}{local && <Icon name="down" size={13} />}
            </button>
            {local && readable && session.selection?.model !== "fixture-v1"
              ? <button type="button" className="mode access-mode" aria-pressed={session.mode === "confirm"}
                disabled={!!(playing || local.updating || local.loading || local.sending || session.workspaceAvailable === false || (blocked && session.mode !== "confirm"))}
                title={session.mode === "confirm" ? "切换到只读" : blocked ? "项目待复核，暂时只读" : "切换到逐次确认"}
                onClick={() => local.mode(session.mode === "confirm" ? "read" : "confirm")}>
                <Icon name="shield" size={16} />{session.mode === "confirm" ? "逐次确认" : "只读"}
              </button>
              : <span className="mode"><Icon name="shield" size={16} />只读</span>}
            {active ? (
              <button className="send" onClick={stop} disabled={session.stopPending || session.run?.stopRequested}
                title={stopTitle} aria-label={stopTitle}>
                <Icon name="stop" size={19} />
              </button>
            ) : (
              <button className="send" disabled={!!error || locked} onClick={send}
                title={playing ? "其他会话正在运行" : error || "发送"} aria-label="发送">
                <Icon name="up" size={21} />
              </button>
            )}
          </div>
        </div>}
        {draft && error && <p className="error" role="alert">{error}</p>}
        {empty && !session.archivedDemo && ((!online && !ollama) || !draft) && (
          <div className="suggestions" aria-label="建议任务">
            {suggestions.map(item => (
              <button key={item.label} onClick={() => {
                edit(draft ? draft + "\n" + item.prompt : item.prompt);
                field.current?.focus();
              }}>
                <Icon name={item.icon} size={17} />{item.label}
              </button>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
