//! omp in this server: made from Settings and the GLM key, put in the list. omp's own settings and caches are in
//! `<data>/omp`; its sessions stay in `~/.omp/agent/sessions`, where `omp --resume <id>` in a terminal finds them.

use std::sync::Arc;

use omp_sdk::Omp;

use crate::App;
use crate::core::den;
use crate::core::secret::Secret;

pub fn install(app: &App) {
    let file = app.settings.glm_key_file.clone();
    let hint = format!("install -m 600 /dev/stdin {} (then type the key, Enter, Ctrl-D)", file.display());
    let mut omp = Omp::new(app.settings.open("omp"), move || Secret::from_file(&file).map(|s| s.expose().to_string()))
        .sessions_in(app.settings.home.join(".omp/agent/sessions"))
        .key_hint(hint)
        // from inside the den, so that no command of an agent looks into it, not even while it starts (`den::private`)
        .started_by(|c| den::private(|| c.spawn()));
    // the same variable as the Bun server's
    if let Some(m) = std::env::var("PURRCLAWS_GLM_MODEL").ok().filter(|m| m.contains('/')) {
        omp = omp.default_model(m);
    }
    app.engines.add(Arc::new(omp));
}
