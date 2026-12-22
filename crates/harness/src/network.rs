//! Only the host chooses a route. The endpoint never enters a snapshot, log or bridge frame.
use crate::{
    Event, Fault, Outcome,
    provider::{MOCK, Model, QWEN},
};
use serde::Serialize;
use std::sync::Arc;

pub const SDK_VERSION: &str = "1.10.0";

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Problem {
    Unsupported,
    Auth,
    Automatic,
    Unavailable,
}

impl Problem {
    pub fn message(self) -> &'static str {
        match self {
            Self::Unsupported => "仅支持 HTTP 代理，请填写主机名和端口，不能包含路径或参数。",
            Self::Auth => "暂不支持需要认证的代理，请使用无需认证的 HTTP 代理。",
            Self::Automatic => "暂不支持 PAC 或自动发现代理，请为本次应用指定 HTTP 代理。",
            Self::Unavailable => "无法读取系统代理，请检查系统设置或为本次应用指定代理。",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    Direct,
    System,
    Bypass,
    Application,
    Loopback,
    Offline,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Route {
    pub(crate) source: Source,
    pub(crate) endpoint: Option<String>,
}

impl Route {
    fn plain(source: Source) -> Self {
        Self {
            source,
            endpoint: None,
        }
    }

    pub fn direct() -> Self {
        Self::plain(Source::Direct)
    }

    fn proxy(value: &str, source: Source) -> Result<Self, Problem> {
        let value = value.trim();
        if value.contains('@') {
            return Err(Problem::Auth);
        }
        if value.len() > 300 || !value.is_ascii() {
            return Err(Problem::Unsupported);
        }
        let value = value.to_ascii_lowercase();
        let authority = value.strip_prefix("http://").unwrap_or(&value);
        let authority = authority.strip_suffix('/').unwrap_or(authority);
        let (host, port) = authority.rsplit_once(':').ok_or(Problem::Unsupported)?;
        let port = port
            .parse::<u16>()
            .ok()
            .filter(|&n| n > 0 && port.bytes().all(|b| b.is_ascii_digit()))
            .ok_or(Problem::Unsupported)?;
        if host.starts_with('[') && host.ends_with(']') {
            host[1..host.len() - 1]
                .parse::<std::net::Ipv6Addr>()
                .map_err(|_| Problem::Unsupported)?;
        } else if host.len() > 253
            || host.split('.').any(|s| {
                s.is_empty()
                    || s.len() > 63
                    || s.starts_with('-')
                    || s.ends_with('-')
                    || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            return Err(Problem::Unsupported);
        } else if host
            .rsplit('.')
            .next()
            .is_some_and(|s| s.parse::<u64>().is_ok() || s.starts_with("0x"))
            && host.parse::<std::net::Ipv4Addr>().is_err()
        {
            // Reject URL parsers' legacy, octal or abbreviated address spellings.
            return Err(Problem::Unsupported);
        }
        Ok(Self {
            source,
            endpoint: Some(format!("http://{host}:{port}")),
        })
    }

    /// Windows can specify per-scheme proxies. Only the pinned HTTPS service matters.
    pub fn manual(servers: &str, exceptions: &str) -> Result<Self, Problem> {
        let server = if servers.contains('=') {
            let mut selected = None;
            for entry in servers.split(';').map(str::trim).filter(|e| !e.is_empty()) {
                let (scheme, value) = entry.split_once('=').ok_or(Problem::Unsupported)?;
                if scheme.trim().eq_ignore_ascii_case("https") && selected.replace(value).is_some()
                {
                    return Err(Problem::Unsupported);
                }
            }
            selected.ok_or(Problem::Unsupported)?
        } else {
            servers
        };
        let route = Self::proxy(server, Source::System)?;
        for value in exceptions.split([';', ',']).map(str::trim) {
            let pattern = value.to_ascii_lowercase();
            let pattern = pattern.strip_prefix("https://").unwrap_or(&pattern);
            let pattern = pattern.strip_suffix(":443").unwrap_or(pattern);
            if pattern == "*"
                || pattern == "api.openai.com"
                || pattern.strip_prefix("*.").is_some_and(|suffix| {
                    "api.openai.com"
                        .strip_suffix(suffix)
                        .is_some_and(|p| p.ends_with('.'))
                })
            {
                return Ok(Self::plain(Source::Bypass));
            }
        }
        Ok(route)
    }
}

pub(crate) struct Network {
    system: Arc<dyn Fn() -> Result<Route, Problem> + Send + Sync>,
    custom: Option<Route>,
}
impl Default for Network {
    fn default() -> Self {
        Self::new(|| Ok(Route::direct()))
    }
}
impl Network {
    pub fn new(system: impl Fn() -> Result<Route, Problem> + Send + Sync + 'static) -> Self {
        Self {
            system: Arc::new(system),
            custom: None,
        }
    }

    pub fn update(&mut self, address: Option<&str>) -> Result<(), Problem> {
        self.custom = address
            .map(|s| Route::proxy(s, Source::Application))
            .transpose()?;
        Ok(())
    }

    pub fn resolve(&self, model: Model) -> Result<Route, Problem> {
        if model == QWEN {
            return Ok(Route::plain(Source::Loopback));
        }
        if !model.online() {
            return Ok(Route::plain(Source::Offline));
        }
        self.online()
    }

    fn online(&self) -> Result<Route, Problem> {
        self.custom.clone().map_or_else(|| (self.system)(), Ok)
    }

    pub fn report(
        &self,
        model: Option<Model>,
        last: Option<Attempt>,
        checking: bool,
    ) -> Diagnostics {
        let online = self.online();
        Diagnostics {
            sdk_version: SDK_VERSION,
            checking,
            online_source: online.as_ref().map(|r| r.source).unwrap_or(Source::System),
            problem: online.err(),
            model,
            last,
        }
    }
}

// Restricted projection. Deliberately no free-form strings from SDK, proxy, project or user.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostics {
    checking: bool,
    sdk_version: &'static str,
    online_source: Source,
    problem: Option<Problem>,
    pub model: Option<Model>,
    last: Option<Attempt>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Attempt {
    source: Source,
    sdk_ready: bool,
    pub(crate) diagnostic: bool,
    auth: &'static str,
    stream: &'static str,
}
impl Attempt {
    pub fn started(route: &Route) -> Self {
        Self {
            source: route.source,
            sdk_ready: false,
            diagnostic: false,
            auth: if matches!(route.source, Source::Offline | Source::Loopback) {
                "notRequired"
            } else {
                "unverified"
            },
            stream: "starting",
        }
    }

    pub fn observe(&mut self, model: Model, event: &Event) {
        match event {
            Event::Started => {
                self.sdk_ready = model != MOCK;
                self.stream = "waiting";
            }
            Event::Delta { .. } | Event::Final { .. } => {
                self.stream = "receiving";
                if model.online() {
                    self.auth = "accepted";
                }
            }
            Event::Finished(outcome) => {
                self.stream = match outcome {
                    Outcome::Completed => {
                        if self.source == Source::Offline {
                            "simulated"
                        } else {
                            "completed"
                        }
                    }
                    Outcome::Handled => "handled",
                    Outcome::Cancelled => "cancelled",
                    Outcome::Interrupted(Fault::Timeout) => "timeout",
                    Outcome::Interrupted(_) => "interrupted",
                    Outcome::Failed(code) => match code.as_str() {
                        "PROXY_AUTH_REQUIRED" => "proxyAuth",
                        "PROXY_ERROR" => "proxy",
                        "NETWORK" => "network",
                        "AUTH_REQUIRED" if model.online() => {
                            self.auth = "rejected";
                            "auth"
                        }
                        "MODEL_UNAVAILABLE" => "model",
                        "PROVIDER_ERROR" => "provider",
                        "SESSION_UNAVAILABLE" | "IO_ERROR" => "history",
                        _ => "configuration",
                    },
                };
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::QWEN;

    #[test]
    fn a22_windows_uses_the_https_entry_and_only_explicit_exceptions() {
        let manual = "http=other.invalid:80;https=127.0.0.1:8888";
        let route = Route::manual(manual, "<local>;*.notopenai.com;localhost").unwrap();
        assert_eq!(route.endpoint.as_deref(), Some("http://127.0.0.1:8888"));
        for exception in [
            "*.openai.com",
            "API.OPENAI.COM:443",
            "<local>;*.invalid;https://api.openai.com",
        ] {
            assert_eq!(
                Route::manual(manual, exception).unwrap().source,
                Source::Bypass
            );
        }
        for invalid in [
            "http=host:80",
            "https=h:1;https=h:2",
            "socks=h:1",
            "",
            "ftp://h:1",
            "host",
            "host:0",
            "host:65536",
            "127.1:80",
            "host:80/a",
            "host:80#x",
            "host:80?q",
            "host\nname:80",
            "@host:80",
            "host:a",
            "host:80;fallback:81",
        ] {
            assert!(Route::manual(invalid, "").is_err());
        }
        assert!(Route::manual("http://[::1]:3128", "").is_ok());
    }

    #[test]
    fn a22_custom_precedence_automatic_blocks_and_local_never_inherits() {
        let mut network = Network::new(|| Err(Problem::Automatic));
        let online = Model::resolve("openai", "gpt-5-mini").unwrap();
        assert!(matches!(network.resolve(online), Err(Problem::Automatic)));
        network.update(Some("http://Proxy.Invalid:3128")).unwrap();
        assert_eq!(network.resolve(online).unwrap().source, Source::Application);
        assert_eq!(
            network.update(Some("person:private@host:88")),
            Err(Problem::Auth)
        );
        // Rejecting bad input must not silently clear the previous selection.
        assert_eq!(
            network.resolve(online).unwrap().endpoint.as_deref(),
            Some("http://proxy.invalid:3128")
        );
        assert!(network.resolve(QWEN).unwrap().endpoint.is_none());
        assert!(network.resolve(MOCK).unwrap().endpoint.is_none());
        network.update(None).unwrap();
        assert!(matches!(network.resolve(online), Err(Problem::Automatic)));
    }
}
