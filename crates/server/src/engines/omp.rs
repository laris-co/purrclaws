//! omp in this server: made from Settings, put in the list. omp's own settings and caches are in `<data>/omp`; its sessions
//! stay in `~/.omp/agent/sessions`, where `omp --resume <id>` in a terminal finds them.
//!
//! omp is a program of its own, so it never has the GLM key: its host asks this server for the model (`http::model`) with a
//! ticket that ends with it, and a turn on another key brings a ticket of its own.

use std::sync::{Arc, Weak};

use omp_sdk::{Door, Omp, Pass};

use crate::App;
use crate::http::model;

pub fn install(app: &Arc<App>) {
    let hint = format!("install -m 600 /dev/stdin {} (then type the key, Enter, Ctrl-D)", app.settings.glm_key_file.display());
    let at: Weak<App> = Arc::downgrade(app);
    let key = at.clone();
    let mut omp = Omp::new(app.settings.data("omp"), move || Some(key.upgrade()?.glm_key()?.expose().to_string()))
        .sessions_in(app.settings.home.join(".omp/agent/sessions"))
        .key_hint(hint)
        .through(door(at));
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
