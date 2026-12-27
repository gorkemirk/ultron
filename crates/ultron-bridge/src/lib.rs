//! Agents that run in their vendor's own program, on the user's subscription:
//! - `antigravity`: Google's `agy`, driven through its documented ACP interface.
//! - `claude_code`: an installed `claude.exe` (`claude-code-bridge` feature, personal builds).
//! - `mcp_server`: how both of them get Ultron's tools.
//! - `skills`: instructions the user has added (`SKILL.md`).
//!
//! Neither program's credentials are read, copied or stored.

pub mod antigravity;
#[cfg(feature = "claude-code-bridge")]
pub mod claude_code;
pub mod mcp_server;
pub mod skills;

/// What an agent did, as its program reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentEvent {
    Text(String),
    /// It used a tool that is not ours (a web search, a file read): whatever it does next may
    /// follow somebody else's text.
    ForeignTool,
}

/// Why a turn of an agent ended without an answer.
#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    #[error("the user has to sign in: {0}")]
    SignIn(String),
    #[error("a limit of the plan is reached: {0}")]
    Limit(String),
    #[error("{0}")]
    Failed(String),
}

impl BridgeError {
    /// The programs report every problem as text.
    fn from_message(message: &str) -> Self {
        let lower = message.to_lowercase();
        let any = |words: &[&str]| words.iter().any(|word| lower.contains(word));
        if any(&[
            "log in",
            "login",
            "sign in",
            "signed in",
            "authenticat",
            "unauthorized",
            "-32000",
        ]) {
            Self::SignIn(message.to_owned())
        } else if any(&["limit", "quota", "exhausted", "429"]) {
            Self::Limit(message.to_owned())
        } else {
            Self::Failed(message.to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn problems_are_told_apart() {
        assert!(matches!(
            BridgeError::from_message("Please run /login"),
            BridgeError::SignIn(_)
        ));
        assert!(matches!(
            BridgeError::from_message("You've hit your usage limit"),
            BridgeError::Limit(_)
        ));
        assert!(matches!(
            BridgeError::from_message("spawn failed"),
            BridgeError::Failed(_)
        ));
    }
}
