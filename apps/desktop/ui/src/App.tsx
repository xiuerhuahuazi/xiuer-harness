const layers = [
  {
    name: "桌面窗口",
    runtime: "Tauri 2 · React",
    status: "已加载",
    description: "界面来自本地构建。当前窗口没有文件或命令执行权限。",
  },
  {
    name: "工作区权限",
    runtime: "Rust Harness",
    status: "默认只读",
    description: "尚未打开项目。后续由 Rust 核验访问范围并逐次处理写入审批。",
  },
  {
    name: "引擎适配器",
    runtime: "Pi SDK · Node.js",
    status: "未启动",
    description: "本次预览不启动引擎进程，不加载模型凭据，也不发送模型请求。",
  },
];

export function App() {
  return (
    <>
      <header>
        <img src="/mark.svg" alt="" width="30" height="30" />
        <strong>xiuer-harness</strong>
        <span className="preview">开发预览</span>
      </header>
      <main>
        <div className="intro">
          <div>
            <div className="eyebrow">LOCAL HARNESS</div>
            <h1>本地运行概览</h1>
            <p>当前处于离线预览。展开各项查看运行边界。</p>
          </div>
          <svg className="diagram" aria-hidden="true" viewBox="0 0 184 104" fill="none">
            <g stroke="currentColor" strokeWidth="1.5" strokeLinejoin="round">
              {[54, 34, 14].map((y) => (
                <path key={y} transform={`translate(0 ${y})`}
                  d="M16 20 91 -9 166 20 91 49Z"
                  fill={y === 14 ? "#d1f2e5" : "#f8faf8"} />
              ))}
              <path d="m66 34 25-10 25 10-25 10Z" fill="currentColor" />
              <path d="M91 34h81" strokeDasharray="4 4" />
              <circle cx="174" cy="34" r="4" fill="currentColor" />
            </g>
          </svg>
        </div>
        <section aria-label="组件状态">
          {layers.map((layer) => (
            <details key={layer.name}>
              <summary>
                <strong>{layer.name}</strong>
                <span className="runtime">{layer.runtime}</span>
                <span className="status">{layer.status}</span>
              </summary>
              <p>{layer.description}</p>
            </details>
          ))}
        </section>
      </main>
    </>
  );
}
