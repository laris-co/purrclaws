//! One turn: the host's news as the engine's events, in the order the contract promises, whatever the host does.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use purr_engine::{
    Answer, Approver, Ask, CancellationToken, Event, Events, Message, Mode, Outcome, Part, Stop, Turn, service_error, without_secrets,
};
use tokio::task::JoinSet;

use crate::Inner;
use crate::host::{Heard, lock};
use crate::wire::{Hidden, How, Order, Run, Said, What};

pub fn run(omp: Arc<Inner>, turn: Turn, approver: Arc<dyn Approver>, cancel: CancellationToken) -> Events {
    async_stream::stream! {
        // the id is made here, so the session is known before anything can go wrong; omp files the session under it
        let (session, mut resume) = match turn.resume.clone() {
            Some(id) => (id, true),
            None => (uuid::Uuid::now_v7().to_string(), false),
        };
        let here = omp.here().await;
        let mut model = turn.model.clone().filter(|m| m.contains('/'));
        if resume {
            let (store, id) = (omp.store.clone(), session.clone());
            match tokio::task::spawn_blocking(move || store.last_model(&id)).await.unwrap_or_default() {
                // nobody chose one now: it goes on with its own, when that runs on a key we have
                Some(last) => model = model.or(last.filter(|m| m.starts_with("zai/"))),
                // its first turn was stopped, or failed, before omp made the file; or the file is gone, and the server tells
                // what was said
                None => resume = turn.before.is_empty() && !lock(&omp.unborn).contains(&session),
            }
        } else {
            let mut unborn = lock(&omp.unborn);
            if unborn.len() >= 4096 {
                unborn.clear();
            }
            unborn.insert(session.clone());
        }
        let model = model.unwrap_or_else(|| omp.default_model.clone());
        let version = here.omp.as_ref().map_or("omp".into(), |p| p.version.clone());
        yield Event::Session { id: session.clone(), model: Some(without_level(&model).into()), version };

        if resume && !purr_engine::is_session_id(&session) {
            yield Event::Done(Outcome::failed(format!("not a session id: {session}")));
            return;
        }
        // a key of its own: the host gets it for this turn, or a pass for it that ends with this turn
        let own = turn.key.as_ref().map(|k| k.expose().trim()).filter(|k| !k.is_empty()).map(purr_engine::Key::new);
        let door = omp.launch.door.as_ref();
        let pass = own.as_ref().and_then(|k| (door?.pass)(Some(k)));
        let shown = own.as_ref().map(|k| match door {
            Some(_) => Hidden(pass.as_ref().map(|p| p.token.clone()).unwrap_or_default()), // none: the host says there is no key
            None => Hidden(k.expose().into()),
        });
        let known = here.key.clone();
        let host = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                yield Event::Done(Outcome::cancelled());
                return;
            }
            h = omp.host(here, own.is_some()) => h,
        };
        let host = match host {
            Ok(h) => h,
            Err(e) => {
                yield Event::Done(Outcome::failed(e));
                return;
            }
        };
        let secrets: Vec<&str> =
            [known.as_ref().map(|k| k.0.as_str()), own.as_ref().map(|k| k.expose()), shown.as_ref().map(|k| k.0.as_str())]
                .into_iter()
                .flatten()
                .collect();
        let clean = |s: String| without_secrets(&s, &secrets);
        let plain = without_level(&model).to_string();

        let mut ear = host.listen(&session);
        ear.tell(&Order::Run(Run {
            turn: ear.turn,
            session: session.clone(),
            resume,
            cwd: turn.cwd,
            prompt: turn.prompt,
            before: if resume { vec![] } else { said(&turn.before) },
            attachments: turn.attachments,
            model,
            plan: turn.mode == Mode::Plan,
            append: turn.append_system,
            fence: turn.fence.map(|f| f.root),
            env: turn.env,
            key: shown.clone(),
        }));
        drop(host);

        // questions wait beside the stream; when the turn ends they are dropped with it, and that is a no
        let mut asks: JoinSet<Answer> = JoinSet::new();
        let mut waiting: HashMap<tokio::task::Id, u64> = HashMap::new();
        let mut open: Vec<String> = Vec::new(); // tool calls without their end yet
        let mut stopping = false;
        let patience = omp.launch.patience.stop;
        let deadline = tokio::time::sleep(Duration::from_secs(86_400 * 365));
        tokio::pin!(deadline);

        let end = loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled(), if !stopping => {
                    stopping = true;
                    ear.cancel();
                    asks.abort_all();
                    deadline.as_mut().reset(tokio::time::Instant::now() + patience);
                }
                _ = &mut deadline, if stopping => {
                    ear.give_up();
                    break Outcome::cancelled();
                }
                Some(r) = asks.join_next_with_id(), if !asks.is_empty() => {
                    let (id, answer) = match r {
                        Ok((id, a)) => (id, a),
                        // whoever should have answered is gone
                        Err(e) => (e.id(), Answer::Deny("nobody could answer".into())),
                    };
                    if let Some(ask) = waiting.remove(&id) {
                        // "always" is remembered by the server; omp hears a yes for this one call
                        let (ok, why) = match answer {
                            Answer::Allow | Answer::AllowAlways => (true, None),
                            Answer::Deny(why) => (false, Some(why)),
                        };
                        ear.tell(&Order::Answer { ask, ok: ok && !stopping, why });
                    }
                }
                heard = ear.hear() => match heard {
                    Heard::What(What::Text { text }) => yield Event::Text(clean(text)),
                    Heard::What(What::Thinking { text }) => yield Event::Thinking(clean(text)),
                    Heard::What(What::Note { text }) => yield Event::Note(clean(text)),
                    Heard::What(What::Tool { id, name, input }) => {
                        if !open.contains(&id) {
                            open.push(id.clone());
                            yield Event::ToolStart { id, name, input };
                        }
                    }
                    Heard::What(What::Result { id, ok, output, images }) => {
                        if let Some(n) = open.iter().position(|o| *o == id) {
                            open.remove(n);
                            yield Event::ToolEnd { id, ok, output: clean(output), images };
                        }
                    }
                    Heard::Ask { ask, tool, name, kind, input, call } => {
                        if stopping {
                            ear.tell(&Order::Answer { ask, ok: false, why: Some("the turn was stopped".into()) });
                        } else {
                            if !open.contains(&call) {
                                open.push(call.clone());
                                yield Event::ToolStart { id: call.clone(), name: tool.clone(), input: input.clone() };
                            }
                            let approver = approver.clone();
                            let h = asks.spawn(async move { approver.ask(Ask { tool: name.unwrap_or(tool), kind, input, tool_use_id: Some(call) }).await });
                            waiting.insert(h.id(), ask);
                        }
                    }
                    Heard::Done(e) => {
                        ear.ended = true;
                        if matches!(e.stop, How::End | How::Limit) {
                            lock(&omp.unborn).remove(&session);
                        }
                        let stop = match e.stop {
                            _ if stopping => Stop::Cancelled,
                            How::End => Stop::End,
                            How::Cancelled => Stop::Cancelled,
                            How::Limit => Stop::Limit,
                            How::Failed => Stop::Failed,
                        };
                        let error = (stop == Stop::Failed).then(|| service_error(&e.error.unwrap_or_else(|| "omp said nothing about why".into()), &plain, &secrets));
                        break Outcome { stop, usage: e.usage, steps: e.steps, cost_usd: e.cost, api_ms: e.api_ms, error };
                    }
                    Heard::Lost(why) => {
                        ear.ended = true;
                        break if stopping {
                            Outcome::cancelled()
                        } else {
                            Outcome::failed(clean(format!("{why}. The session is kept: send the message again.")))
                        };
                    }
                },
            }
        };
        let why = if end.stop == Stop::Cancelled { "the turn was stopped" } else { "the turn ended before this call did" };
        for id in open {
            yield Event::ToolEnd { id, ok: false, output: why.into(), images: vec![] };
        }
        drop(asks);
        drop(ear);
        drop(pass);
        yield Event::Done(end);
    }
    .boxed()
}

fn said(before: &[Message]) -> Vec<Said> {
    let words = |m: &Message| {
        let t: Vec<&str> = m.parts.iter().filter_map(|p| if let Part::Text(t) = p { Some(t.trim()) } else { None }).collect();
        t.join("\n\n")
    };
    before.iter().map(|m| Said { role: m.role, text: words(m) }).filter(|s| !s.text.is_empty()).collect()
}

/// omp's thinking levels, as they may stand behind a model's name.
const LEVELS: [&str; 8] = ["off", "minimal", "low", "medium", "high", "xhigh", "max", "auto"];

/// `zai/glm-5.4:high` without `:high`. A colon that belongs to the name (`x/qwen:8b`) stays.
pub fn without_level(model: &str) -> &str {
    match model.rsplit_once(':') {
        Some((name, level)) if LEVELS.contains(&level) => name,
        _ => model,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_level_is_not_the_name() {
        assert_eq!(super::without_level("zai/glm-5.4:high"), "zai/glm-5.4");
        assert_eq!(super::without_level("zai/glm-5.4"), "zai/glm-5.4");
        assert_eq!(super::without_level("ollama/qwen:8b"), "ollama/qwen:8b");
    }
}
