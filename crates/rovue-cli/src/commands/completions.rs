use anyhow::{anyhow, Result};
use clap::CommandFactory;
use clap_complete::{generate, Shell};
use std::io;

pub fn execute(shell_name: &str) -> Result<()> {
    let shell = match shell_name.to_ascii_lowercase().as_str() {
        "bash" => Shell::Bash,
        "zsh" => Shell::Zsh,
        "fish" => Shell::Fish,
        "powershell" | "pwsh" => Shell::PowerShell,
        "elvish" => Shell::Elvish,
        other => {
            return Err(anyhow!(
                "Unknown shell '{}'. Supported: bash, zsh, fish, powershell, elvish.",
                other
            ))
        }
    };

    let mut cmd = crate::Cli::command();
    generate(shell, &mut cmd, "rovue", &mut io::stdout());
    Ok(())
}
