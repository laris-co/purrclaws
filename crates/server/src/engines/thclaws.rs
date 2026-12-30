//! thClaws in this server: made from Settings and the GLM key, put in the list. The engine itself is `crates/thclaws-sdk`.

use std::sync::Arc;

use thclaws_sdk::ThClaws;

use crate::App;
use crate::core::secret::Secret;

pub fn install(app: &App) {
    let file = app.settings.glm_key_file.clone();
    let hint = format!("put your Z.ai (GLM) key in {} (or name another file in PURRCLAWS_GLM_KEY_FILE)", file.display());
    // the file is read at every turn, so a new key counts without a restart
    let key = file.clone();
    let mut engine = ThClaws::new(move || Secret::from_file(&key).map(|k| k.expose().to_string()))
        .key_file(file)
        .key_hint(hint)
        // which folders have sessions of thClaws: with it a session is found again by its id after a restart
        .folders_file(app.settings.data("thclaws-folders"))
        // and what still runs of a server that was killed ends now
        .commands_file(app.settings.data("thclaws-commands"));
    if let Some(model) = std::env::var("PURRCLAWS_GLM_MODEL").ok().map(|m| m.trim().to_string()).filter(|m| !m.is_empty()) {
        engine = engine.default_model(model);
    }
    app.engines.add(Arc::new(engine));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engines::{pick, views};

    #[tokio::test]
    async fn it_is_ready_when_there_is_a_key() {
        let (app, dir) = App::for_test();
        install(&app);
        let v = views(&app).await;
        assert_eq!((v[0].id.as_str(), v[0].ready, v[0].default), ("thclaws", false, Some(true)));
        assert!(v[0].status.as_ref().is_some_and(|s| s.contains("glm_key")), "{v:?}");
        assert!(pick(&app, "thclaws").await.is_err());

        std::fs::write(dir.path().join("glm_key"), "made-up-key-123456\n").unwrap();
        let v = views(&app).await;
        assert!(v[0].ready && v[0].status.as_ref().is_some_and(|s| s.starts_with("thClaws ")), "{v:?}");
        assert!(!format!("{v:?}").contains("made-up"));
        assert!(pick(&app, "thclaws").await.is_ok());
    }
}
