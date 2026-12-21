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
use xiuer_harness::sessions::{Change, Error, Snapshot};

type Host = Mutex<Option<DesktopRuntime>>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Project {
    workspace_id: String,
    name: String,
    display_path: String,
    mode: &'static str,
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
        Err(Error::Busy) => failure("BUSY", "已有任务在运行，请结束后再发送。", true),
        Err(Error::Resync) => failure("RESYNC_REQUIRED", "正在重新同步会话。", true),
        Err(Error::Unavailable) => failure(
            "UNAVAILABLE",
            "本机模拟进程不可用，请检查开发运行环境。",
            true,
        ),
    }
}

// Keep all shell paths local. Only the OS picker and the fixed temporary root can supply a path.
fn temporary_directory(path: &Path) -> Option<std::path::PathBuf> {
    let resolved = path.canonicalize().ok()?;
    if !resolved.is_dir() {
        return None;
    }
    let system = env::temp_dir().canonicalize().ok()?;
    if resolved.starts_with(&system) {
        return Some(resolved);
    }
    #[cfg(target_os = "macos")]
    if resolved.starts_with("/private/tmp") {
        return Some(resolved);
    }
    None
}

impl DesktopRuntime {
    fn remember(&mut self, path: &Path) -> Result<Value, Error> {
        let display = path.to_str().ok_or(Error::BadRequest)?;
        // Windows canonical paths carry the extended-length prefix. Show the ordinary local path.
        let display = display.strip_prefix(r"\\?\").unwrap_or(display);
        if let Some(project) = self.projects.iter().find(|p| p.display_path == display) {
            return Ok(json!(project));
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
            workspace_id: format!("{:032x}", u128::from_be_bytes(bytes)),
            name: name.to_owned(),
            display_path: display.to_owned(),
            mode: "read",
        };
        let result = json!(project);
        self.projects.insert(0, project);
        Ok(result)
    }

    fn dispatch(&self, window: &WebviewWindow, request: Request) -> Result<Value, Error> {
        let sessions = &self.sessions;
        match request {
            Request::List {} => Ok(json!({
                "projects": self.projects,
                "sessionIds": sessions.list(),
                "activeSessionId": sessions.active(),
                "available": self.available,
            })),
            Request::Open {
                workspace_id,
                session_id,
                provider,
                model,
            } => {
                if !self.projects.iter().any(|p| p.workspace_id == workspace_id) {
                    return Err(Error::BadRequest);
                }
                let view = match session_id {
                    Some(id) => {
                        let view = sessions.snapshot(&id)?;
                        if view.workspace_id != workspace_id
                            || provider.is_some()
                            || model.is_some()
                        {
                            return Err(Error::BadRequest);
                        }
                        view
                    }
                    None if provider.as_deref() == Some("mock")
                        && model.as_deref() == Some("fixture-v1") =>
                    {
                        sessions.open(&workspace_id)?
                    }
                    None => return Err(Error::BadRequest),
                };
                Ok(snapshot(view))
            }
            Request::Snapshot { session_id, run_id } => {
                let view = sessions.snapshot(&session_id)?;
                if let Some(id) = run_id
                    && view.run.as_ref().is_none_or(|r| r.run_id != id)
                {
                    return Err(Error::BadRequest);
                }
                Ok(snapshot(view))
            }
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
            } => Ok(json!(sessions.start(
                &self.harness,
                &session_id,
                &client_request_id,
                &text
            )?)),
            Request::Cancel { session_id, run_id } => Ok(json!(sessions.cancel(
                &self.harness,
                &session_id,
                &run_id
            )?)),
            Request::Pick {} | Request::Temporary {} => Err(Error::BadRequest),
        }
    }
}

fn snapshot(view: Snapshot) -> Value {
    let mut data = json!(view);
    data["status"] = json!(view.run.as_ref().map_or("idle", |r| r.state));
    data["mode"] = json!("read");
    data["tools"] = json!([]);
    data["pendingApproval"] = Value::Null;
    data["fileOutcome"] = Value::Null;
    data
}

#[tauri::command]
async fn workbench(window: WebviewWindow, request: Value) -> Value {
    if window.label() != "main"
        || !window.url().is_ok_and(|u| {
            matches!(
                (u.scheme(), u.host_str()),
                ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost"))
            )
        })
    {
        return failure("DENIED", "当前窗口无权使用本机工作台。", false);
    }
    let Ok(request) = serde_json::from_value::<Request>(request) else {
        return response(Err(Error::BadRequest));
    };
    let chosen = match request {
        Request::Pick {} => {
            let Some(folder) = AsyncFileDialog::new()
                .set_parent(&window)
                .set_title("选择系统临时目录内的演示文件夹")
                .set_directory(env::temp_dir())
                .pick_folder()
                .await
            else {
                return response(Ok(Value::Null));
            };
            Some(folder.path().to_owned())
        }
        Request::Temporary {} => Some(env::temp_dir()),
        _ => None,
    };
    let state = window.state::<Host>();
    let mut guard = state.lock().unwrap();
    let Some(host) = guard.as_mut() else {
        return response(Err(Error::Unavailable));
    };
    if let Some(path) = chosen {
        return match temporary_directory(&path) {
            Some(dir) => response(host.remember(&dir)),
            None => failure(
                "BAD_REQUEST",
                "请选择系统临时目录中的文件夹，或直接使用临时项目。",
                false,
            ),
        };
    }
    response(host.dispatch(&window, request))
}

pub fn builder() -> tauri::Builder<Wry> {
    tauri::Builder::default().invoke_handler(tauri::generate_handler![workbench])
}

pub fn handle_event(app: &AppHandle, event: RunEvent) {
    let state = app.state::<Host>();
    match event {
        RunEvent::Exit => {
            state.lock().unwrap_or_else(|e| e.into_inner()).take();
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
            .set_description("退出会停止本次模拟，并清空本机演示会话和草稿。")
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
    fn incoming_requests_cannot_choose_paths_or_override_window_identity() {
        for request in [
            json!({"command":"workspace.pick","path":"arbitrary"}),
            json!({"command":"workspace.temporary","path":"."}),
            json!({"command":"run.start","sessionId":"a","clientRequestId":"b","text":"c","window":"main"}),
            json!({"command":"run.cancel","sessionId":"a","runId":"b","force":true}),
            json!({"command":"session.configure","mode":"confirm"}),
        ] {
            assert!(serde_json::from_value::<Request>(request).is_err());
        }
    }

    #[test]
    fn the_picker_accepts_a_temporary_directory_and_rejects_files_and_outside_roots() {
        let root = env::temp_dir();
        let dir = root.join(format!("xiuer-临时 项目-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("sample");
        std::fs::write(&file, b"test").unwrap();
        assert_eq!(temporary_directory(&dir), dir.canonicalize().ok());
        assert!(temporary_directory(&file).is_none());
        let top = dir.ancestors().last().unwrap();
        assert!(temporary_directory(top).is_none());
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
