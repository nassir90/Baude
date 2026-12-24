//! pi-claude: stands in for `claude -p --input-format stream-json --output-format stream-json ...` for Baude, running
//! pi (the coding agent, in its RPC mode) on a model on this machine: one MLX serves (models.json), or one Ollama or
//! an OpenAI-compatible server serves (ollama/<name>, openai/<endpoint>/<id>: providers::resolve says where, and what
//! it can do), pi talking to the server's API (openai-completions).
//!
//! Of the flags Baude passes it uses --model, --resume (pi's session of that id, kept in sessions/ in models::pi_dir),
//! --effort (the thinking level, for a model that thinks) and --permission-mode. Each of pi's tool calls is put to
//! Baude as a permission question, through ask.ts (a pi extension), and shown to it as Claude's tool of that kind.
//! It answers rewind_conversation as claude does, through revert.ts. As claude does for Meta, it also takes
//! --system-prompt, --append-system-prompt, --tools, --mcp-config (stdio servers, whose tools pi calls through its
//! own MCP support) and --no-session-persistence.
//!
//! Every chat on an MLX model shares one server: `pi-claude --serve` (serve.rs) keeps mlx_vlm.server behind a gate.
//! A served model's server is its own: Ollama's or the endpoint's, there or not (said as the turn's error).

mod chat;
mod count;
mod model;
mod pi;
mod serve;
mod tools;

use std::{path::Path, process::ExitCode};

/// The flags pi-claude takes (the rest of claude's it's given, it doesn't need).
#[derive(Debug, Default)]
pub(crate) struct Args {
    pub model: Option<String>,
    pub resume: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: Option<String>,
    pub system_prompt: Option<String>,
    pub append_prompt: Option<String>,
    pub tools: Option<String>,
    pub mcp_config: Option<String>,
    pub keep_session: bool,
    pub serve: bool,
}

impl Args {
    fn parse(argv: &[String]) -> Self {
        let flag = |name: &str| {
            argv.iter()
                .position(|a| a == name)
                .and_then(|i| argv.get(i + 1))
                .cloned()
        };
        Self {
            model: flag("--model"),
            resume: flag("--resume"),
            effort: flag("--effort"),
            permission_mode: flag("--permission-mode"),
            system_prompt: flag("--system-prompt"),
            append_prompt: flag("--append-system-prompt"),
            tools: flag("--tools"),
            mcp_config: flag("--mcp-config"),
            keep_session: !argv.iter().any(|a| a == "--no-session-persistence"),
            serve: argv.iter().any(|a| a == "--serve"),
        }
    }
}

/// pi's extensions pi-claude runs it with (pi-claude/*.ts in the checkout, built in), written beside pi's other
/// files for a run.
pub(crate) struct ExtensionFiles {
    pub ask: std::path::PathBuf,
    pub revert: std::path::PathBuf,
    pub session: std::path::PathBuf,
}

impl ExtensionFiles {
    const ASK: &str = include_str!("../../../../pi-claude/ask.ts");
    const REVERT: &str = include_str!("../../../../pi-claude/revert.ts");
    const SESSION: &str = include_str!("../../../../pi-claude/session.ts");

    fn write(dir: &Path) -> std::io::Result<Self> {
        let ext = dir.join("extensions");
        std::fs::create_dir_all(&ext)?;
        let files = Self {
            ask: ext.join("ask.ts"),
            revert: ext.join("revert.ts"),
            session: ext.join("session.ts"),
        };
        std::fs::write(&files.ask, Self::ASK)?;
        std::fs::write(&files.revert, Self::REVERT)?;
        std::fs::write(&files.session, Self::SESSION)?;
        Ok(files)
    }
}

/// (any JSON: a value pi gave, judged as JavaScript does)
fn truthy(v: &serde_json::Value) -> bool {
    crate::state::truthy(v)
}

/// pi-claude's main: `--serve` keeps the MLX server; else a chat on stdin and stdout.
pub fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let args = Args::parse(&argv);
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("pi-claude: {e}");
            return ExitCode::FAILURE;
        }
    };
    let done = if args.serve {
        runtime.block_on(serve::serve())
    } else {
        runtime.block_on(chat::run(args))
    };
    // (exited outright: dropping the runtime would wait on stdin's blocking read, which only ends as the caller closes it)
    let code = match done {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("pi-claude: {e}");
            1
        }
    };
    let _ = std::io::Write::flush(&mut std::io::stdout());
    std::process::exit(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags() {
        let argv: Vec<String> = [
            "-p",
            "--model",
            "ollama/qwen3:4b",
            "--resume",
            "abc",
            "--no-session-persistence",
            "--tools",
        ]
        .map(String::from)
        .to_vec();
        let a = Args::parse(&argv);
        assert_eq!(a.model.as_deref(), Some("ollama/qwen3:4b"));
        assert_eq!(a.resume.as_deref(), Some("abc"));
        assert!(!a.keep_session);
        assert_eq!(a.tools, None);
        assert!(!a.serve);
    }
}
