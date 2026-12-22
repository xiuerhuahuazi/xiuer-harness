//! Engine-independent workspace permissions. New sessions always start read-only.

mod approval;
pub use approval::{Approval, FileResult};
pub mod network;
mod protocol;
pub mod provider;
mod runtime;
pub mod sessions;
mod tools;
mod transport;
pub use xiuer_workspace::selection;
mod wire;

pub use runtime::{Event, Fault, Outcome, Run, Runtime};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AccessMode {
    #[default]
    Read,
    Confirm,
}

impl AccessMode {
    /// Tools an adapter may offer. A patch still requires separate user approval.
    pub fn tools(self) -> &'static [&'static str] {
        match self {
            Self::Read => &["workspace_list", "workspace_read"],
            Self::Confirm => &["workspace_list", "workspace_read", "workspace_patch"],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_read_only() {
        assert_eq!(AccessMode::default(), AccessMode::Read);
        assert_eq!(
            AccessMode::Read.tools(),
            ["workspace_list", "workspace_read"]
        );
    }

    #[test]
    fn confirm_only_adds_the_patch_request() {
        assert_eq!(
            AccessMode::Confirm.tools(),
            ["workspace_list", "workspace_read", "workspace_patch"]
        );
    }
}

// Only linked by the standalone Release acceptance runner, never by the desktop package.
#[cfg(feature = "acceptance")]
pub mod acceptance {
    use std::{
        sync::{OnceLock, atomic::AtomicUsize},
        time::Instant,
    };
    pub static FIRST_DELTA: OnceLock<Instant> = OnceLock::new();
    pub static CHILDREN: AtomicUsize = AtomicUsize::new(0);
}
