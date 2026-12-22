//! The app selects a fixed provider/model pair. A WebView cannot supply endpoints or credentials.
use crate::sessions::Error;
use serde::Serialize;
use std::path::PathBuf;

pub const DISCLOSURE: &str = "openai-v2";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Model {
    pub provider: &'static str,
    pub model: &'static str,
}

pub const MOCK: Model = Model {
    provider: "mock",
    model: "fixture-v1",
};
const TEST: Model = Model {
    provider: "mock",
    model: "sdk-fixture",
};
pub const QWEN: Model = Model {
    provider: "ollama",
    model: "qwen3-8b:latest",
};
const OPENAI: &[Model] = &[
    Model {
        provider: "openai",
        model: "gpt-5-mini",
    },
    Model {
        provider: "openai",
        model: "gpt-4.1-mini",
    },
];

pub fn catalog() -> Vec<Model> {
    let mut models = Vec::new();
    if cfg!(any(debug_assertions, feature = "acceptance")) {
        models.extend([MOCK, TEST]);
    }
    models.push(QWEN);
    models.extend(OPENAI);
    models
}

impl Model {
    pub fn resolve(provider: &str, model: &str) -> Result<Self, Error> {
        catalog()
            .into_iter()
            .find(|p| p.provider == provider && p.model == model)
            .ok_or(Error::Model)
    }

    // Keep previously created demo sessions readable even when the build hides their models.
    pub(crate) fn stored(provider: &str, model: &str) -> Result<Self, Error> {
        [MOCK, TEST, QWEN]
            .into_iter()
            .chain(OPENAI.iter().copied())
            .find(|p| p.provider == provider && p.model == model)
            .ok_or(Error::Model)
    }

    pub fn online(self) -> bool {
        self.provider == "openai"
    }
}

// Only crosses a private Rust channel. Never serialize or derive Debug for this type.
pub(crate) struct Launch {
    pub diagnostic: bool,
    pub route: Option<crate::network::Route>,
    pub model: Model,
    pub cwd: PathBuf,
    pub key: Option<String>,
    pub archive: Option<Archive>,
}

pub(crate) struct Archive {
    pub mode: crate::AccessMode,
    pub path: PathBuf,
    pub pi_id: String,
    pub workspace: String,
    pub identity: String,
    pub resume: bool,
    pub inspect: bool,
    pub index: xiuer_store::Index,
    pub request: String,
    pub revision: u64,
}

pub(crate) fn failure_message(model: Model, code: &str) -> &'static str {
    if model == QWEN {
        match code {
            "NETWORK" => return "无法连接本机 Ollama，请检查服务是否已在 127.0.0.1:11434 启动。",
            "MODEL_UNAVAILABLE" => {
                return "本机未找到可用的 qwen3-8b:latest，请在 Ollama 中核对模型和工具支持。";
            }
            "CONFIG_ERROR" | "AUTH_REQUIRED" => {
                return "无法确认本机 Ollama 服务或模型来源，请检查本地配置。";
            }
            "PROVIDER_ERROR" => return "本机 Qwen 未完成回复，请检查 Ollama 的运行状态和可用内存。",
            _ => (),
        }
    }
    match code {
        "SESSION_UNAVAILABLE" => "历史文件缺失或与本机会话不匹配，已阻止发送。",
        "IO_ERROR" => "保存本机会话失败，请检查磁盘空间和权限。",
        "AUTH_REQUIRED" => "OpenAI 拒绝了凭据，请在设置中检查或替换密钥。",
        "MODEL_UNAVAILABLE" => "当前模型不可用，请检查账户权限或在设置中重新选择模型。",
        "PROXY_AUTH_REQUIRED" => "代理要求认证，暂不支持。请在设置的「网络诊断」中更换代理。",
        "PROXY_ERROR" => "代理连接失败，请在设置的「网络诊断」中检查代理。",
        "NETWORK" => "连接中断，请检查网络后重新发送。",
        "CONFIG_ERROR" => "无法加载模型配置，请检查设置和本机适配器。",
        "TOOLSET_MISMATCH" => "工具集合不匹配，已阻止运行。请检查适配器版本。",
        _ => "模型请求未完成，请检查设置、额度或稍后重试。",
    }
}
