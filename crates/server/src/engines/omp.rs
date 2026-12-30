//! omp in this server: made from Settings and the GLM key, put in the list. omp's own settings and caches are in
//! `<data>/omp`; its sessions stay in `~/.omp/agent/sessions`, where `omp --resume <id>` in a terminal finds them.

use std::sync::Arc;

use omp_sdk::Omp;

use crate::App;
use crate::core::den;
use crate::core::secret::Secret;

/// Where the image has the omp host's source, root's and read-only (the Dockerfile puts it there). Behind the fence it
/// runs from here: in the data folder of omp, which every command of an agent writes, a changed file or a `bunfig.toml`
/// would be code inside the host, and the host asks you the cards of every omp chat.
const HOST_SOURCE: &str = "/usr/local/lib/purrclaws/omp-host";

pub fn install(app: &App) {
    let file = app.settings.glm_key_file.clone();
    let mut omp = Omp::new(app.settings.open("omp"), move || Secret::from_file(&file).map(|s| s.expose().to_string()))
        .sessions_in(app.settings.home.join(".omp/agent/sessions"))
        .key_hint(super::key_hint(&app.settings))
        // from inside the den, so that no command of an agent looks into it, not even while it starts (`den::private`)
        .started_by(|c| den::private(|| c.spawn()));
    if den::is_on() {
        omp = omp.source_in(HOST_SOURCE);
    }
    // the same variable as the Bun server's
    if let Some(m) = std::env::var("PURRCLAWS_GLM_MODEL").ok().filter(|m| m.contains('/')) {
        omp = omp.default_model(m);
    }
    app.engines.add(Arc::new(omp));
}
