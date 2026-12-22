import { useEffect, useState } from "react";
import { modelLabel, type NetworkReport, type Session, type Workbench } from "./workbench";

const sources = {
  application: "本次应用指定", system: "系统手动代理", bypass: "系统例外 · 直连",
  direct: "直连", loopback: "本机回环 · 不走代理", offline: "离线模拟",
};
const problems = {
  unsupported: "系统代理格式不受支持，请指定 HTTP 代理。",
  auth: "暂不支持需要认证的代理，请更换代理。",
  automatic: "暂不支持 PAC 或自动发现，请指定 HTTP 代理。",
  unavailable: "无法读取系统代理，请检查系统设置或指定代理。",
};
const streams = {
  starting: "正在启动", waiting: "等待回复", receiving: "接收中", completed: "已完成",
  simulated: "模拟完成", handled: "本机已处理", cancelled: "已停止", timeout: "适配器超时",
  interrupted: "适配器中断", proxyAuth: "代理要求认证 · 暂不支持", proxy: "代理连接失败",
  network: "网络连接失败", auth: "模型鉴权失败", model: "模型不可用",
  provider: "提供商响应异常", history: "历史读写异常", configuration: "配置或协议异常",
};

type Local = NonNullable<Workbench["local"]>;

export function ConnectionStatus({ report, local }: { report: NetworkReport; local: Local }) {
  const { sdkVersion, last, model } = report.network;
  const sdk = model?.model === "fixture-v1" ? "模拟进程未使用" : last?.sdkReady ? "已握手" : "未握手";
  const auth = !model ? "未选择模型" : model.provider !== "openai" ? "无需密钥"
    : last?.auth === "rejected" ? "凭据被拒绝" : last?.auth === "accepted" ? "请求已通过"
    : !local.allowed ? "未授权发送" : local.providers?.configured === null ? "凭据库不可用"
    : local.providers?.configured === false ? "尚未配置密钥" : "尚未验证";
  return <dl className="network-status">
    <div><dt>桌面进程</dt><dd>运行中 · v{report.desktopVersion}</dd></div>
    <div><dt>Pi SDK</dt><dd>{report.adapterAvailable ? sdkVersion + " · " + sdk : "未找到适配器"}</dd></div>
    <div><dt>模型鉴权</dt><dd>{auth}</dd></div>
    <div><dt>请求路径</dt><dd>{last ? sources[last.source] : "尚未发送"}</dd></div>
    <div><dt>流式响应</dt><dd data-success={last?.stream === "completed"}>{last ? streams[last.stream] : "尚未测试"}</dd></div>
  </dl>;
}

export function NetworkSettings({ local, session, locked }: { local: Local; session: Session; locked: boolean }) {
  const [report, setReport] = useState<NetworkReport>();
  const [refresh, setRefresh] = useState(0);
  const [address, setAddress] = useState("");
  const [testing, setTesting] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const { diagnostics } = local;
  const { provider, model } = session.selection ?? {};
  const checking = report?.network.checking;
  const online = provider === "openai";
  useEffect(() => {
    let current = true;
    diagnostics(session.id, provider && model ? { provider, model } : undefined).then(result => {
      if (current) setReport(result);
    }).catch(() => {
      if (current) { setReport(undefined); setNotice(""); setError("无法读取诊断，请刷新重试。"); }
    });
    return () => { current = false; };
  }, [diagnostics, session.id, session.run?.state, provider, model, refresh]);
  useEffect(() => {
    if (!checking || testing) return;
    const timer = window.setInterval(() => setRefresh(i => i + 1), 1000);
    return () => window.clearInterval(timer);
  }, [checking, testing]);

  const network = report?.network;
  const manual = network?.onlineSource === "application";
  const disabled = saving || locked || testing || !!checking;
  async function test() {
    if (!session.selection || disabled) return;
    setTesting(true);
    setError("");
    setNotice("");
    const result = await local.checkConnection(session.selection);
    if (typeof result === "string") setError(result);
    else if (result) setReport(result);
    else setNotice("已取消测试。");
    setTesting(false);
  }
  async function stop() {
    try { await local.stopCheck(); }
    catch { setError("停止测试失败，请刷新状态。"); }
  }
  async function apply(value: string | null) {
    if (disabled) return;
    setSaving(true);
    setNotice("");
    setError("");
    setAddress("");
    const failure = await local.configureProxy(value);
    if (failure) setError(failure);
    else {
      setNotice(value ? "已应用，下次在线发送时生效。" : "已恢复跟随系统。");
      setRefresh(i => i + 1);
    }
    setSaving(false);
  }
  return <section className="network-settings" aria-busy={saving || testing || !!checking}>
    <header><strong>{session.selection ? modelLabel(session.selection) : "本机工作台"}</strong>
      <button disabled={saving || testing} onClick={() => { setError(""); setNotice(""); setRefresh(i => i + 1); }}>刷新状态</button>
    </header>
    {report && <ConnectionStatus report={report} local={local} />}
    <p>{network?.last?.diagnostic ? "最近一次连接测试" : "本次启动后当前会话的最近请求"}。刷新只读取本机状态。</p>
    {provider && provider !== "mock" && <div className="connection-test">
      <p>{online ? "测试会向 OpenAI 发送固定测试句，可能计费。需先授权，发送前会再次确认。" : "测试只向本机 Ollama 发送固定测试句。"}不带项目文件或会话历史。</p>
      {testing || checking
        ? <button className="stop-check" onClick={() => void stop()}>停止测试</button>
        : <button className="run-check" onClick={() => void test()}
            disabled={disabled || !report?.adapterAvailable || (online && (!local.allowed || !local.providers?.configured || !!network?.problem))}>
            {online ? "测试连接…" : "测试连接"}
          </button>}
    </div>}
    {error && <p role="alert">{error}</p>}
    {notice && <p role="status">{notice}</p>}
    <div className="proxy-settings">
      <header><strong>在线模型代理</strong>
        <span data-source={network?.onlineSource}>{network && (network.problem ? "已阻止在线请求" : sources[network.onlineSource])}</span>
      </header>
      {network?.problem && <p role="alert">{problems[network.problem]}</p>}
      <p>默认跟随系统。仅在线模型使用这里指定的 HTTP 代理，请勿输入账号或密码。退出后清空，连接失败时不会改为直连。</p>
      <form onSubmit={event => { event.preventDefault(); if (address.trim()) void apply(address.trim()); }}>
        <input aria-label="HTTP 代理地址" placeholder="主机名:端口" value={address}
          autoComplete="off" autoCorrect="off" spellCheck={false} maxLength={300} disabled={disabled}
          onChange={e => { setAddress(e.target.value); setNotice(""); setError(""); }} />
        <button className="apply-proxy" type="submit" disabled={disabled || !address.trim()}>应用</button>
      </form>
      {manual && <button className="reset-proxy" disabled={disabled} onClick={() => void apply(null)}>恢复跟随系统</button>}
      {locked && <p>任务或设置操作结束后可更换代理。</p>}
    </div>
  </section>;
}
