//! omp in this server: made from Settings, put in the list. omp's own settings and caches are in `<data>/omp`; its sessions
//! stay in `~/.omp/agent/sessions`, where `omp --resume <id>` in a terminal finds them.
//!
//! omp is a program of its own, so it never has the GLM key: its host asks this server for the model (`http::model`) with a
//! ticket that ends with it, and a turn on another key brings a ticket of its own.

use std::sync::{Arc, Weak};
use std::time::Duration;

use omp_sdk::{Door, Omp, Pass, Patience};

use crate::App;
use crate::core::den;
use crate::http::model;

/// Where the image has the omp host's source, root's and read-only (the Dockerfile puts it there). Behind the fence it
/// runs from here: in the data folder of omp, which every command of an agent writes, a changed file or a `bunfig.toml`
/// would be code inside the host, and the host asks you the cards of every omp chat.
const HOST_SOURCE: &str = "/usr/local/lib/purrclaws/omp-host";

pub fn install(app: &Arc<App>) {
    let at: Weak<App> = Arc::downgrade(app);
    let key = at.clone();
    let mut omp = Omp::new(app.settings.open("omp"), move || Some(key.upgrade()?.glm_key()?.expose().to_string()))
        .sessions_in(app.settings.home.join(".omp/agent/sessions"))
        .key_hint(super::key_hint(&app.settings))
        .through(door(at))
        // from inside the den, so that no command of an agent looks into it, not even while it starts (`den::private`)
        .started_by(|c| den::private(|| c.spawn()));
    if den::is_on() {
        omp = omp.source_in(HOST_SOURCE);
    }
    // without a container the keys are files like any other: omp's file tools are told where. Whole paths: the host's
    // folder is not ours
    if !app.settings.key_on_stdin() {
        let places = [app.settings.glm_key_file.clone(), app.settings.keys_dir()];
        omp = omp.closed(places.into_iter().filter_map(|p| std::path::absolute(p).ok()).collect());
    }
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

fn door(app: Weak<App>) -> Door {
    let at = app.clone();
    Door {
        address: Arc::new(move || at.upgrade().map(|a| model::base(&a)).unwrap_or_default()),
        pass: Arc::new(move |own| {
            let t = app.upgrade()?.tickets.give(if own.is_some() { "omp, its own key" } else { "omp" }, own);
            Some(Pass { token: t.token().into(), hold: Box::new(t) })
        }),
    }
}
