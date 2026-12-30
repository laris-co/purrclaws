//! A person with role user talks to a team bot from a folder of their own inside the bot's: `.purrbot-users/<login>`. Their
//! turns are fenced there (`purr_engine::Fence`). Skeleton: the folder's name; the limits are issue #7.

use std::path::Path;

use sha2::{Digest, Sha256};

use crate::http::Fail;

/// The person's own folder inside a bot's, made when it is not there.
pub fn user_scratch(bot_cwd: &str, login: &str) -> Result<String, Fail> {
    // a readable part and a short hash: two logins never share a folder, and no login can name a way out
    let safe: String = login.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).take(40).collect();
    let hash: String = Sha256::digest(login.as_bytes()).iter().take(4).map(|b| format!("{b:02x}")).collect();
    let dir = Path::new(bot_cwd).join(".purrbot-users").join(format!("{safe}-{hash}"));
    std::fs::create_dir_all(&dir)?;
    Ok(dir.to_string_lossy().into_owned())
}
