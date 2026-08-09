use anyhow::Result;
use colored::Colorize;
use serde_json::json;

pub fn execute(message: Option<String>, json_mode: bool) -> Result<()> {
    let msg = message.unwrap_or_else(|| "Push triggered from CLI".to_string());

    if json_mode {
        println!(
            "{}",
            json!({ "status": "success", "message": msg })
        );
    } else {
        println!(
            "{} Triggered push event: {}",
            "🚀".cyan(),
            msg.bold()
        );
    }

    Ok(())
}
