//! pi-claude: Baude's chats on local models (MLX, Ollama, OpenAI-compatible endpoints) through pi, speaking
//! Claude's stream-json; `pi-claude --serve` keeps the shared MLX server. Its logic: daemon_core::piclaude.

fn main() -> std::process::ExitCode {
    daemon_core::piclaude::main()
}
