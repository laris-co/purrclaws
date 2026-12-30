//! omp in this server: made from Settings and the GLM key, put in the list. omp's own settings and caches are in
//! `<data>/omp`; its sessions stay in `~/.omp/agent/sessions`, where `omp --resume <id>` in a terminal finds them.

use std::sync::Arc;
use std::time::Duration;

use omp_sdk::{Omp, Patience};

use crate::App;
use crate::core::secret::Secret;

pub fn install(app: &App) {
    let file = app.settings.glm_key_file.clone();
    let hint = format!("install -m 600 /dev/stdin {} (then type the key, Enter, Ctrl-D)", file.display());
    let mut omp = Omp::new(app.settings.data("omp"), move || Secret::from_file(&file).map(|s| s.expose().to_string()))
        .sessions_in(app.settings.home.join(".omp/agent/sessions"))
        .key_hint(hint);
    // how long an idle host stays: the variable the engine plugins' agents know too
    if let Some(ms) = std::env::var("PURRBOT_WARM_MS").ok().and_then(|v| v.parse().ok()).filter(|n| *n > 0) {
        omp = omp.patience(Patience { idle: Duration::from_millis(ms), ..Default::default() });
    }
    // the same variable as the Bun server's
    if let Some(m) = std::env::var("PURRCLAWS_GLM_MODEL").ok().filter(|m| m.contains('/')) {
        omp = omp.default_model(m);
    }
    app.engines.add(Arc::new(omp));
}
