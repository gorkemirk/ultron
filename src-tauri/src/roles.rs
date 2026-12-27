//! One exe, several roles. The first command-line argument picks the role.

/// What this process was started to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Role {
    /// The assistant itself: windows, agent, provider connections.
    App(AppOptions),
    /// Child process that owns the microphone, the wake word and local speech models.
    SpeechWorker,
    /// stdio MCP server that forwards tool calls to the running app.
    Mcp,
    /// Sends one command to the running app and prints the reply.
    Ctl(Vec<String>),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AppOptions {
    /// Started by Windows at sign-in: stay quiet, show no window besides the orb.
    pub autostart: bool,
    /// Open the `ultron ctl` control channel in a release build (debug builds always open it).
    pub dev_ctl: bool,
}

impl Role {
    /// Parses the arguments after the program name.
    ///
    /// Only the first argument can select a non-app role, so text passed to `ctl` can never be
    /// mistaken for a role switch. Unknown arguments are ignored: Windows and other programs
    /// may append their own (file paths, activation switches).
    pub fn from_args<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let args: Vec<String> = args.into_iter().map(Into::into).collect();
        match args.first().map(String::as_str) {
            Some("ctl") => Role::Ctl(args[1..].to_vec()),
            Some("--speech-worker") => Role::SpeechWorker,
            Some("--mcp") => Role::Mcp,
            _ => Role::App(AppOptions {
                autostart: args.iter().any(|a| a == "--autostart"),
                dev_ctl: args.iter().any(|a| a == "--dev-ctl"),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Role {
        Role::from_args(args.iter().copied())
    }

    #[test]
    fn no_arguments_start_the_app() {
        assert_eq!(parse(&[]), Role::App(AppOptions::default()));
    }

    #[test]
    fn app_flags_are_recognised_in_any_position() {
        assert_eq!(
            parse(&["--autostart"]),
            Role::App(AppOptions {
                autostart: true,
                dev_ctl: false
            })
        );
        assert_eq!(
            parse(&["C:\\some\\file.txt", "--dev-ctl", "--autostart"]),
            Role::App(AppOptions {
                autostart: true,
                dev_ctl: true
            })
        );
    }

    #[test]
    fn unknown_arguments_still_start_the_app() {
        assert_eq!(
            parse(&["--whatever", "x"]),
            Role::App(AppOptions::default())
        );
    }

    #[test]
    fn worker_roles_need_the_first_position() {
        assert_eq!(parse(&["--speech-worker"]), Role::SpeechWorker);
        assert_eq!(parse(&["--mcp"]), Role::Mcp);
        assert_eq!(
            parse(&["--autostart", "--mcp"]),
            Role::App(AppOptions {
                autostart: true,
                dev_ctl: false
            })
        );
    }

    #[test]
    fn ctl_keeps_the_rest_verbatim() {
        assert_eq!(
            parse(&["ctl", "state", "listening"]),
            Role::Ctl(vec!["state".into(), "listening".into()])
        );
        // Nothing after `ctl` can switch the role.
        assert_eq!(
            parse(&["ctl", "--mcp", "--autostart"]),
            Role::Ctl(vec!["--mcp".into(), "--autostart".into()])
        );
        assert_eq!(parse(&["ctl"]), Role::Ctl(vec![]));
    }
}
