use crate::DesktopRuntime;
use rfd::{AsyncFileDialog, AsyncMessageDialog, MessageButtons, MessageDialogResult};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    env,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tauri::{
    AppHandle, Manager, RunEvent, WebviewWindow, WindowEvent, Wry, async_runtime,
    ipc::JavaScriptChannelId,
};
use xiuer_harness::provider::{self, Model};
use xiuer_harness::sessions::{Change, Error, Snapshot, Workspace};

type Host = Mutex<Option<DesktopRuntime>>;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Set,
    Remove,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Project {
    workspace_id: String,
    name: String,
    display_path: String,
    readable: bool,
    practice: bool,
    mode: &'static str,
}

impl From<Workspace> for Project {
    fn from(row: Workspace) -> Self {
        Self {
            workspace_id: row.id,
            readable: row.readable,
            practice: row.practice,
            name: row.name,
            display_path: row.root.to_string_lossy().into_owned(),
            mode: "read",
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Decision {
    Approve,
    Reject,
}

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase", deny_unknown_fields)]
enum ProxyPolicy {
    System {},
    Manual { address: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum CheckScope {
    Local,
    Network,
}

#[derive(Deserialize)]
#[serde(tag = "command", rename_all_fields = "camelCase", deny_unknown_fields)]
enum Request {
    #[serde(rename = "workspace.list")]
    List {},
    #[serde(rename = "workspace.pick")]
    Pick {},
    #[serde(rename = "workspace.temporary")]
    Temporary {},
    #[serde(rename = "workspace.practice")]
    Practice {},
    #[serde(rename = "recovery.acknowledge")]
    Acknowledge { operation_id: String },
    #[serde(rename = "approval.decide")]
    Approval {
        approval_id: String,
        decision: Decision,
    },
    #[serde(rename = "session.focus")]
    Focus { session_id: String },
    #[serde(rename = "diagnostics.check")]
    Diagnostics {
        session_id: Option<String>,
        provider: Option<String>,
        model: Option<String>,
        scope: CheckScope,
    },
    #[serde(rename = "diagnostics.cancel")]
    CancelCheck { session_id: String },
    #[serde(rename = "proxy.configure")]
    Proxy { policy: ProxyPolicy },
    #[serde(rename = "provider.list")]
    Providers {},
    #[serde(rename = "provider.configure")]
    Credentials { provider: String, action: Action },
    #[serde(rename = "consent.decide")]
    Consent {
        workspace_id: String,
        provider: String,
        disclosure_version: String,
        allow: bool,
    },
    #[serde(rename = "session.clear")]
    Clear { session_id: String },
    #[serde(rename = "session.list")]
    Sessions {
        workspace_id: String,
        cursor: Option<String>,
    },
    #[serde(rename = "session.configure")]
    Configure {
        session_id: String,
        mode: String,
        model: String,
    },
    #[serde(rename = "session.open")]
    Open {
        workspace_id: String,
        session_id: Option<String>,
        provider: Option<String>,
        model: Option<String>,
    },
    #[serde(rename = "run.snapshot")]
    Snapshot {
        session_id: String,
        run_id: Option<String>,
    },
    #[serde(rename = "run.subscribe")]
    Subscribe {
        session_id: String,
        after_revision: u64,
        channel: JavaScriptChannelId,
    },
    #[serde(rename = "run.start")]
    Start {
        session_id: String,
        client_request_id: String,
        text: String,
    },
    #[serde(rename = "run.cancel")]
    Cancel { session_id: String, run_id: String },
}

fn failure(code: &str, message: &str, retryable: bool) -> Value {
    json!({"ok":false, "error":{"code":code, "message":message, "retryable":retryable}})
}

fn response(result: Result<Value, Error>) -> Value {
    match result {
        Ok(data) => json!({"ok":true,"data":data}),
        Err(Error::BadRequest) => {
            failure("BAD_REQUEST", "请求内容或会话无效，请检查后再试。", false)
        }
        Err(Error::Busy) => failure("BUSY", "请等待当前任务或凭据操作结束。", true),
        Err(Error::Proxy(problem)) => failure("PROXY_ERROR", problem.message(), false),
        Err(Error::Consent) => failure(
            "CONSENT_REQUIRED",
            "请先在设置中允许向 OpenAI 发送本项目的对话。",
            false,
        ),
        Err(Error::Credentials) => {
            failure("AUTH_REQUIRED", "请在设置中添加 OpenAI API 密钥。", false)
        }
        Err(Error::Database) => failure(
            "IO_ERROR",
            "无法访问本机会话库，请检查目录权限和磁盘空间。",
            true,
        ),
        Err(Error::Workspace) => failure(
            "WORKSPACE_UNAVAILABLE",
            "项目位置或身份已变化，请重新打开项目文件夹。",
            false,
        ),
        Err(Error::Review) => failure(
            "REVIEW_REQUIRED",
            "会话有待核对的操作，请先完成复核。",
            false,
        ),
        Err(Error::History) => failure(
            "SESSION_UNAVAILABLE",
            "无法核对会话历史，请检查本机历史目录或新建会话。",
            false,
        ),
        Err(Error::Storage) => failure(
            "CONFIG_ERROR",
            "无法使用本机凭据库，请检查系统权限和密钥格式。",
            true,
        ),
        Err(Error::Model) => failure(
            "MODEL_UNAVAILABLE",
            "此模型不可用，请在设置中重新选择。",
            false,
        ),
        Err(Error::StaleApproval) => failure(
            "STALE_APPROVAL",
            "这次审批已失效，请查看最新的工具记录。",
            false,
        ),
        Err(Error::Resync) => failure("RESYNC_REQUIRED", "正在重新同步会话。", true),
        Err(Error::Unavailable) => failure(
            "UNAVAILABLE",
            "本机适配器不可用，请检查开发运行环境。",
            true,
        ),
    }
}

// The UI cannot submit a path. Resolve the native selection before asking for consent.
async fn pick(window: &WebviewWindow) -> Result<Option<(std::path::PathBuf, String)>, Error> {
    let Some(folder) = AsyncFileDialog::new()
        .set_parent(window)
        .set_title("选择只读项目文件夹")
        .pick_folder()
        .await
    else {
        return Ok(None);
    };
    let data = {
        let state = window.state::<Host>();
        let guard = state.lock().unwrap();
        guard
            .as_ref()
            .ok_or(Error::Unavailable)?
            .index
            .root()
            .parent()
            .ok_or(Error::Database)?
            .to_owned()
    };
    let (path, id) =
        xiuer_harness::selection(folder.path(), &data).map_err(|_| Error::Workspace)?;
    let display = path.to_str().ok_or(Error::BadRequest)?;
    let allow = "允许只读";
    let explanation = format!(
        "{}\n\n发送任务后，所选模型可列出目录、读取文本，默认不能修改文件。只有另行开启逐次确认并批准具体差异后，才会尝试修改。\
         文件名过滤无法识别普通文本中的所有秘密。读取结果可能保存在本机会话历史中。\
         \n\n应用会记住这个文件夹的只读授权。使用在线模型还需单独允许发送。",
        display.trim_start_matches(r"\\?\")
    );
    let answer = AsyncMessageDialog::new()
        .set_parent(window)
        .set_title("允许模型只读访问这个项目？")
        .set_description(explanation)
        .set_buttons(MessageButtons::OkCancelCustom("取消".into(), allow.into()))
        .show()
        .await;
    Ok((answer == MessageDialogResult::Custom(allow.into())).then_some((path, id)))
}

impl DesktopRuntime {
    fn remember(&mut self, path: &Path, grant: Option<&str>) -> Result<Value, Error> {
        let display = path.to_str().ok_or(Error::BadRequest)?;
        // Windows canonical paths carry the extended-length prefix. Show the ordinary local path.
        let display = display.strip_prefix(r"\\?\").unwrap_or(display);
        let private = self
            .index
            .root()
            .canonicalize()
            .map_err(|_| Error::Database)?;
        if private.starts_with(path) || path.starts_with(&private) {
            return Err(Error::Workspace);
        }
        let name = if env::temp_dir().canonicalize().as_deref().ok() == Some(path) {
            "临时项目"
        } else {
            path.file_name()
                .and_then(|n| n.to_str())
                .ok_or(Error::BadRequest)?
        };
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|_| Error::Unavailable)?;
        let project = Project {
            workspace_id: self.index.remember(
                &format!("{:032x}", u128::from_be_bytes(bytes)),
                Path::new(display),
                name,
            )?,
            readable: grant.is_some(),
            practice: false,
            name: name.to_owned(),
            display_path: display.to_owned(),
            mode: "read",
        };
        if let Some(identity) = grant {
            self.index
                .authorize(&project.workspace_id, identity)
                .map_err(|_| Error::Workspace)?;
        }
        let result = json!(project);
        self.projects
            .retain(|p| p.workspace_id != project.workspace_id);
        self.projects.insert(0, project);
        Ok(result)
    }

    fn dispatch(&self, window: &WebviewWindow, request: Request) -> Result<Value, Error> {
        let sessions = &self.sessions;
        match request {
            Request::List {} => Ok(json!({
                "projects": self.projects,
                "reviews": self.index.reviews()?,
                "historyPath": self.index.root(),
                "sessionIds": sessions.list(),
                "activeSessionId": sessions.active(),
                "available": self.available,
                "grants": sessions.grants(),
                "defaultModel": provider::catalog()[0],
            })),
            Request::Approval {
                approval_id,
                decision,
            } => {
                if !self.harness.decide_approval(
                    window.label(),
                    &approval_id,
                    matches!(decision, Decision::Approve),
                ) {
                    return Err(Error::StaleApproval);
                }
                Ok(json!({"accepted":true}))
            }
            Request::Focus { session_id } => {
                sessions.snapshot(&session_id)?;
                self.harness
                    .focus(&session_id)
                    .map_err(|_| Error::Unavailable)?;
                Ok(Value::Null)
            }
            Request::Diagnostics { .. } => Err(Error::BadRequest),
            Request::CancelCheck { session_id } => {
                sessions.cancel_check(&self.harness, Some(&session_id))?;
                Ok(Value::Null)
            }
            Request::Proxy { policy } => {
                sessions.set_proxy(match &policy {
                    ProxyPolicy::System {} => None,
                    ProxyPolicy::Manual { address } => Some(address),
                })?;
                Ok(Value::Null)
            }
            Request::Providers {} => Ok(json!({
                "models": provider::catalog(),
                "defaultModel": provider::catalog()[0],
                "configured": self.vault.configured().ok(),
                "disclosureVersion": provider::DISCLOSURE,
                "grants": sessions.grants(),
            })),
            Request::Consent {
                workspace_id,
                provider,
                disclosure_version,
                allow,
            } => {
                sessions.decide(
                    &self.harness,
                    &workspace_id,
                    &provider,
                    &disclosure_version,
                    allow,
                )?;
                Ok(json!({"grants": sessions.grants()}))
            }
            Request::Configure {
                session_id,
                mode,
                model,
            } => Ok(snapshot(sessions.configure(
                &self.harness,
                &session_id,
                &mode,
                &model,
            )?)),
            Request::Open {
                workspace_id,
                session_id: None,
                provider: Some(provider),
                model: Some(model),
            } => {
                let project = self
                    .projects
                    .iter()
                    .find(|p| p.workspace_id == workspace_id)
                    .ok_or(Error::BadRequest)?;
                let selection = Model::resolve(&provider, &model)?;
                Ok(snapshot(sessions.open_model(
                    &workspace_id,
                    project.display_path.clone().into(),
                    selection,
                )?))
            }
            Request::Clear { .. }
            | Request::Snapshot { .. }
            | Request::Sessions { .. }
            | Request::Open { .. } => Err(Error::BadRequest),
            Request::Subscribe {
                session_id,
                after_revision,
                channel,
            } => {
                let channel = channel.channel_on::<_, Change>(window.as_ref().clone());
                // Keep WebView evaluation out of the session lock. Replacement drops the old sender.
                let (send, mut receive) = async_runtime::channel(256);
                sessions.subscribe(&session_id, after_revision, move |change| {
                    send.try_send(change).is_ok()
                })?;
                async_runtime::spawn(async move {
                    while let Some(change) = receive.recv().await {
                        if channel.send(change).is_err() {
                            break;
                        }
                    }
                });
                Ok(Value::Null)
            }
            Request::Start {
                session_id,
                client_request_id,
                text,
            } => Ok(json!(sessions.start_with(
                &self.harness,
                &session_id,
                &client_request_id,
                &text,
                || self.vault.key()
            )?)),
            Request::Cancel { session_id, run_id } => Ok(json!(sessions.cancel(
                &self.harness,
                &session_id,
                &run_id
            )?)),
            Request::Acknowledge { .. }
            | Request::Practice {}
            | Request::Pick {}
            | Request::Temporary {}
            | Request::Credentials { .. } => Err(Error::BadRequest),
        }
    }
}

async fn configure_key(window: WebviewWindow, action: Action) -> Result<Value, Error> {
    let (vault, change) = {
        let state = window.state::<Host>();
        let guard = state.lock().unwrap();
        let host = guard.as_ref().ok_or(Error::Unavailable)?;
        (
            host.vault,
            host.sessions.begin_credential_change(&host.harness)?,
        )
    };
    let (send, mut receive) = async_runtime::channel(1);
    let owner = window.clone();
    window
        .run_on_main_thread(move || {
            let result = vault.prompt(&owner, matches!(action, Action::Remove));
            if matches!(result, Ok(Some(_))) {
                change.changed();
            }
            drop(change);
            let _ = send.try_send(result);
        })
        .map_err(|_| Error::Unavailable)?;
    let configured = match receive.recv().await.ok_or(Error::Unavailable)?? {
        Some(value) => value,
        None => vault.configured()?,
    };
    Ok(json!({"configured": configured}))
}

fn snapshot(view: Snapshot) -> Value {
    let mut data = json!(view);
    data["status"] = json!(view.run.as_ref().map_or("idle", |r| r.state));
    data
}

async fn acknowledge(window: &WebviewWindow, operation: &str) -> Result<Value, Error> {
    let state = window.state::<Host>();
    let ticket = {
        let guard = state.lock().unwrap();
        let host = guard.as_ref().ok_or(Error::Unavailable)?;
        if host.sessions.active().is_some() {
            return Err(Error::Busy);
        }
        host.index
            .reviews()?
            .into_iter()
            .find(|v| v.operation_id == operation)
            .ok_or(Error::BadRequest)?
    };
    let reason = match ticket.reason.as_str() {
        "EDITED" => "文件内容与修改前后版本均不符。",
        "IDENTITY" => "目录或文件身份发生变化。",
        "UNAVAILABLE" => "无法读取原文件，可能已移动、删除或被锁定。",
        "STAGE" => "无法确认暂存文件的归属，已保留该文件。",
        "INCOMPLETE" => "旧记录缺少完整的文件证据。",
        _ => "无法核验写入结果或文件权限。",
    };
    let keep = "保留现状并结束复核";
    let result=AsyncMessageDialog::new().set_parent(window)
        .set_title("确认已检查当前文件？")
        .set_description(format!("项目　{}\n文件　{}\n操作　{}\n\n{}\n\n确认后仅记录决定，保留当前文件和历史，不会重写、恢复或删除文件。",
            ticket.root.trim_start_matches(r"\\?\"),ticket.path.as_deref().unwrap_or("路径未知"),ticket.operation_id,reason))
        .set_buttons(MessageButtons::OkCancelCustom("取消".into(),keep.into()))
        .show().await;
    let guard = state.lock().unwrap();
    let host = guard.as_ref().ok_or(Error::Unavailable)?;
    let confirmed = result == MessageDialogResult::Custom(keep.into());
    let acknowledged = host
        .sessions
        .acknowledge(&host.harness, &ticket, confirmed)?;
    Ok(json!({"acknowledged":acknowledged}))
}

async fn clear_session(window: &WebviewWindow, id: &str) -> Result<Value, Error> {
    let state = window.state::<Host>();
    let (ticket, title) = {
        let guard = state.lock().unwrap();
        let host = guard.as_ref().ok_or(Error::Unavailable)?;
        let ticket = host.sessions.prepare_clear(id)?;
        let title = host.sessions.snapshot(id)?.title;
        (ticket, title)
    };
    let clear = "清除会话";
    let answer = AsyncMessageDialog::new()
        .set_parent(window)
        .set_title("清除本机会话？")
        .set_description(format!(
            "将永久清除「{title}」的本机消息和运行记录。其他会话、项目文件和系统密钥会保留。"
        ))
        .set_buttons(MessageButtons::OkCancelCustom("取消".into(), clear.into()))
        .show()
        .await;
    let confirmed = answer == MessageDialogResult::Custom(clear.into());
    let guard = state.lock().unwrap();
    let host = guard.as_ref().ok_or(Error::Unavailable)?;
    let cleared = host.sessions.clear(&host.harness, ticket, confirmed)?;
    Ok(json!({"cleared":cleared}))
}

// Opening a cold tree can involve a worker handshake. Never hold the host lock
// during a read, so a different session's stop button remains responsive.
async fn browse(window: &WebviewWindow, request: Request) -> Result<Value, Error> {
    let (sessions, runtime, index, lock) = {
        let state = window.state::<Host>();
        let guard = state.lock().unwrap();
        let host = guard.as_ref().ok_or(Error::Unavailable)?;
        (
            host.sessions.clone(),
            host.harness.clone(),
            host.index.clone(),
            host.lock.clone(),
        )
    };
    async_runtime::spawn_blocking(move || {
        let _lock = lock;
        match request {
            Request::Snapshot { session_id, run_id } => {
                let view = sessions.read(&runtime, &session_id)?;
                if let Some(run) = run_id
                    && view.run.as_ref().is_none_or(|r| r.run_id != run)
                {
                    return Err(Error::BadRequest);
                }
                Ok(snapshot(view))
            }
            Request::Open {
                workspace_id,
                session_id: Some(id),
                provider: None,
                model: None,
            } => {
                if sessions.snapshot(&id)?.workspace_id != workspace_id {
                    return Err(Error::BadRequest);
                }
                Ok(snapshot(sessions.read(&runtime, &id)?))
            }
            Request::Sessions {
                workspace_id,
                cursor,
            } => {
                if !index.workspaces()?.iter().any(|p| p.id == workspace_id) {
                    return Err(Error::BadRequest);
                }
                // Ignore histories belonging to providers this build cannot open.
                let visible: std::collections::HashSet<_> = sessions.list().into_iter().collect();
                let rows = index
                    .sessions()?
                    .into_iter()
                    .filter(|s| s.workspace_id == workspace_id && visible.contains(&s.id))
                    .collect::<Vec<_>>();
                let offset = match cursor {
                    Some(id) => {
                        rows.iter()
                            .position(|s| s.id == id)
                            .ok_or(Error::BadRequest)?
                            + 1
                    }
                    None => 0,
                };
                let mut items = vec![];
                for row in rows.iter().skip(offset).take(50) {
                    let view = sessions.read(&runtime, &row.id)?;
                    items.push(
                        json!({"sessionId":row.id,"title":view.title,"updatedAt":row.updated_at,
                        "status":view.run.as_ref().map_or("idle",|run|run.state)}),
                    );
                }
                let next = (offset + items.len() < rows.len())
                    .then(|| rows[offset + items.len() - 1].id.clone());
                Ok(json!({"sessions":items,"nextCursor":next}))
            }
            _ => Err(Error::BadRequest),
        }
    })
    .await
    .map_err(|_| Error::Unavailable)?
}

// A stored session can be readable even when its model is absent from this build's
// catalog. Only an explicit network check may turn the snapshot into a probe.
fn diagnostic_probe(
    scope: CheckScope,
    stored: Option<Model>,
    provider: Option<&str>,
    model: Option<&str>,
) -> Result<Option<Model>, Error> {
    if provider != stored.map(|m| m.provider) || model != stored.map(|m| m.model) {
        return Err(Error::BadRequest);
    }
    if !matches!(scope, CheckScope::Network) {
        return Ok(None);
    }
    let selected = stored.ok_or(Error::BadRequest)?;
    if selected.provider == "mock" {
        return Err(Error::Model);
    }
    Model::resolve(selected.provider, selected.model).map(Some)
}

async fn diagnostics(
    window: &WebviewWindow,
    session: Option<String>,
    provider: Option<String>,
    model: Option<String>,
    scope: CheckScope,
) -> Result<Value, Error> {
    let state = window.state::<Host>();
    let (sessions, available) = {
        let guard = state.lock().unwrap();
        let host = guard.as_ref().ok_or(Error::Unavailable)?;
        (host.sessions.clone(), host.available)
    };
    let mut report = sessions.diagnostics(session.as_deref())?;
    if let Some(selected) =
        diagnostic_probe(scope, report.model, provider.as_deref(), model.as_deref())?
    {
        let id = session.ok_or(Error::BadRequest)?;
        if selected.online() {
            let workspace = sessions.snapshot(&id)?.workspace_id;
            if !sessions.grants().contains(&workspace) {
                return Err(Error::Consent);
            }
            let send = "发送测试";
            let answer=AsyncMessageDialog::new().set_parent(window)
                .set_title("测试在线模型连接？")
                .set_description(format!("将向 OpenAI 的 {} 发送固定测试句「请只回复『连接成功』。」可能产生费用。不会发送项目文件、会话历史或草稿。",selected.model))
                .set_buttons(MessageButtons::OkCancelCustom("取消".into(),send.into())).show().await;
            if answer != MessageDialogResult::Custom(send.into()) {
                return Ok(Value::Null);
            }
        }
        let (runtime, vault, lock) = {
            let guard = state.lock().unwrap();
            let host = guard.as_ref().ok_or(Error::Unavailable)?;
            (host.harness.clone(), host.vault, host.lock.clone())
        };
        report = async_runtime::spawn_blocking(move || {
            let _lock = lock;
            sessions.check_network(&runtime, &id, selected, || vault.key())?;
            sessions.diagnostics(Some(&id))
        })
        .await
        .map_err(|_| Error::Unavailable)??;
    }
    Ok(
        json!({"desktopVersion": env!("CARGO_PKG_VERSION"),"adapterAvailable":available,"network": report}),
    )
}

// Only the bundled main page can navigate this WebView or call the host.
fn trusted_page(label: &str, url: &tauri::Url) -> bool {
    label == "main"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            (url.scheme(), url.host_str()),
            ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost"))
        )
        && matches!(url.path(), "/" | "/index.html" | "")
}

#[tauri::command]
async fn workbench(window: WebviewWindow, request: Value) -> Value {
    if window.label() != "main" && request["command"] == "approval.decide" {
        return response(Err(Error::StaleApproval));
    }
    if !window
        .url()
        .is_ok_and(|url| trusted_page(window.label(), &url))
    {
        return failure("DENIED", "当前窗口无权使用本机工作台。", false);
    }
    let Ok(request) = serde_json::from_value::<Request>(request) else {
        return response(Err(Error::BadRequest));
    };
    if let Request::Diagnostics {
        session_id,
        provider,
        model,
        scope,
    } = request
    {
        return response(diagnostics(&window, session_id, provider, model, scope).await);
    }
    if let Request::Acknowledge { operation_id } = request {
        return response(acknowledge(&window, &operation_id).await);
    }
    if let Request::Clear { session_id } = request {
        return response(clear_session(&window, &session_id).await);
    }
    if matches!(
        request,
        Request::Snapshot { .. }
            | Request::Sessions { .. }
            | Request::Open {
                session_id: Some(_),
                ..
            }
    ) {
        return response(browse(&window, request).await);
    }
    if let Request::Credentials { provider, action } = request {
        if provider != "openai" {
            return response(Err(Error::BadRequest));
        }
        return response(configure_key(window, action).await);
    }
    let chosen = match request {
        Request::Pick {} => match pick(&window).await {
            Ok(Some((path, id))) => Some((path, Some(id))),
            Ok(None) => return response(Ok(Value::Null)),
            Err(Error::Workspace) => {
                return failure(
                    "DENIED",
                    "请选取独立的本机项目文件夹。系统临时目录、应用数据、链接和敏感目录无法授权。",
                    false,
                );
            }
            Err(error) => return response(Err(error)),
        },
        Request::Temporary {} => match env::temp_dir().canonicalize() {
            Ok(path) => Some((path, None)),
            Err(_) => return response(Err(Error::Workspace)),
        },
        _ => None,
    };
    let state = window.state::<Host>();
    let mut guard = state.lock().unwrap();
    let Some(host) = guard.as_mut() else {
        return response(Err(Error::Unavailable));
    };
    if matches!(request, Request::Practice {}) {
        let mut bytes = [0; 16];
        if getrandom::fill(&mut bytes).is_err() {
            return response(Err(Error::Unavailable));
        }
        return response(
            host.index
                .practice(&format!("{:032x}", u128::from_be_bytes(bytes)))
                .map(|workspace| {
                    let project = Project::from(workspace);
                    let result = json!(project);
                    host.projects.insert(0, project);
                    result
                })
                .map_err(Into::into),
        );
    }
    if let Some((path, grant)) = chosen {
        return response(host.remember(&path, grant.as_deref()));
    }
    response(host.dispatch(&window, request))
}

pub fn builder() -> tauri::Builder<Wry> {
    tauri::Builder::default()
        .plugin(
            tauri::plugin::Builder::<Wry>::new("workbench-origin")
                .on_navigation(|webview, url| trusted_page(webview.label(), url))
                .build(),
        )
        .invoke_handler(tauri::generate_handler![workbench])
}

pub fn handle_event(app: &AppHandle, event: RunEvent) {
    let state = app.state::<Host>();
    match event {
        RunEvent::Exit => {
            if let Some(host) = state.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = host.sessions.cancel_check(&host.harness, None);
            }
        }
        RunEvent::WindowEvent {
            event: WindowEvent::CloseRequested { api, .. },
            ..
        } if confirm_exit(app, &state) => api.prevent_close(),
        RunEvent::ExitRequested {
            code: None, api, ..
        } if confirm_exit(app, &state) => api.prevent_exit(),
        _ => (),
    }
}

fn confirm_exit(app: &AppHandle, state: &Host) -> bool {
    static ASKING: AtomicBool = AtomicBool::new(false);
    let Some(window) = app.get_webview_window("main") else {
        return false;
    };
    if state
        .lock()
        .unwrap()
        .as_ref()
        .is_none_or(|h| h.sessions.active().is_none())
    {
        return false;
    }
    if ASKING.swap(true, Ordering::AcqRel) {
        return true;
    }
    let app = app.clone();
    async_runtime::spawn(async move {
        let stop = "停止并退出";
        let answer = AsyncMessageDialog::new()
            .set_parent(&window)
            .set_title("任务正在运行")
            .set_description("退出会停止任务，清空草稿和发送授权。已完成的会话和系统密钥会保留。")
            .set_buttons(MessageButtons::OkCancelCustom(
                "继续等待".into(),
                stop.into(),
            ))
            .show()
            .await;
        ASKING.store(false, Ordering::Release);
        if answer == MessageDialogResult::Custom(stop.into()) {
            app.exit(0);
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a22_local_diagnostics_require_the_exact_stored_selection() {
        use CheckScope::{Local, Network};
        let demo = provider::MOCK;
        let p = Some(demo.provider);
        let m = Some(demo.model);
        assert_eq!(diagnostic_probe(Local, None, None, None).unwrap(), None);
        assert_eq!(diagnostic_probe(Local, Some(demo), p, m).unwrap(), None);
        for (provider, model) in [
            (None, None),
            (p, None),
            (None, m),
            (Some("other"), m),
            (p, Some("other")),
        ] {
            assert!(matches!(
                diagnostic_probe(Local, Some(demo), provider, model),
                Err(Error::BadRequest)
            ));
        }
        assert!(diagnostic_probe(Local, None, p, m).is_err());
        assert!(diagnostic_probe(Network, None, None, None).is_err());
        assert!(matches!(
            diagnostic_probe(Network, Some(demo), p, m),
            Err(Error::Model)
        ));
        let active = provider::QWEN;
        assert!(diagnostic_probe(Network, Some(active), p, m).is_err());
        let p = Some(active.provider);
        let m = Some(active.model);
        assert_eq!(diagnostic_probe(Local, Some(active), p, m), Ok(None));
        assert_eq!(
            diagnostic_probe(Network, Some(active), p, m),
            Ok(Some(active))
        );
    }

    #[test]
    fn a23_only_the_bundled_main_page_can_navigate_or_call_the_host() {
        for valid in [
            "tauri://localhost/",
            "http://tauri.localhost/",
            "https://tauri.localhost/index.html",
        ] {
            let url = tauri::Url::parse(valid).unwrap();
            assert!(trusted_page("main", &url));
            assert!(!trusted_page("other", &url));
        }
        for denied in [
            "https://example.invalid",
            "file:///example.md",
            "javascript:void(0)",
            "tauri://localhost/other",
            "http://tauri.localhost:3000/",
            "https://tauri.localhost.invalid",
            "https://example.invalid@tauri.localhost/",
            "custom:external",
        ] {
            assert!(!trusted_page("main", &tauri::Url::parse(denied).unwrap()));
        }
    }

    #[test]
    fn incoming_requests_cannot_choose_paths_or_override_window_identity() {
        for request in [
            json!({"command":"workspace.pick","path":"arbitrary"}),
            json!({"command":"diagnostics.check","scope":"network","url":"https://untrusted.invalid"}),
            json!({"command":"diagnostics.check","scope":"local","includeSecrets":true}),
            json!({"command":"diagnostics.check","scope":"network","confirmed":true}),
            json!({"command":"diagnostics.check","scope":"network","text":"override"}),
            json!({"command":"diagnostics.check","scope":"remote"}),
            json!({"command":"proxy.configure","policy":{"mode":"system","address":"other"}}),
            json!({"command":"proxy.configure","policy":{"mode":"manual","address":"localhost:88","key":"x"}}),
            json!({"command":"proxy.configure","policy":{"mode":"direct"}}),
            json!({"command":"run.start","sessionId":"a","clientRequestId":"b","text":"c","proxy":"other"}),
            json!({"command":"recovery.acknowledge","operationId":"op","confirmed":true}),
            json!({"command":"recovery.acknowledge","operationId":"op","path":"other"}),
            json!({"command":"recovery.acknowledge","operationId":"op","decision":"restore"}),
            json!({"command":"workspace.practice","path":"arbitrary"}),
            json!({"command":"approval.decide","approvalId":"a","decision":"approve","path":"x"}),
            json!({"command":"approval.decide","approvalId":"a","decision":"approve","newText":"x"}),
            json!({"command":"approval.decide","approvalId":"a","decision":"approve","windowId":"main"}),
            json!({"command":"approval.decide","approvalId":"a","decision":"accept"}),
            json!({"command":"session.clear","sessionId":"s","confirmed":true}),
            json!({"command":"session.clear","sessionId":"s","path":"fake"}),
            json!({"command":"session.open","workspaceId":"w","piSessionId":"s"}),
            json!({"command":"workspace.temporary","path":"."}),
            json!({"command":"run.start","sessionId":"a","clientRequestId":"b","text":"c","window":"main"}),
            json!({"command":"run.cancel","sessionId":"a","runId":"b","force":true}),
            json!({"command":"session.configure","mode":"confirm"}),
            json!({"command":"provider.configure","provider":"openai","action":"set","key":"fixture"}),
            json!({"command":"provider.configure","provider":"openai","action":"read"}),
            json!({"command":"consent.decide","workspaceId":"a","provider":"openai","allow":true}),
            json!({"command":"run.start","sessionId":"a","clientRequestId":"b","text":"c","model":"x"}),
        ] {
            assert!(serde_json::from_value::<Request>(request).is_err());
        }
    }

    #[test]
    fn picker_accepts_individual_directories_but_not_files_or_the_entire_temp_root() {
        let root = env::temp_dir();
        let dir = root.join(format!("xiuer-临时 项目-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("sample");
        std::fs::write(&file, b"test").unwrap();
        let data = std::env::current_dir().unwrap();
        assert_eq!(
            xiuer_harness::selection(&dir, &data).unwrap().0,
            dir.canonicalize().unwrap()
        );
        assert!(xiuer_harness::selection(&file, &data).is_err());
        assert!(xiuer_harness::selection(&root, &data).is_err());
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
