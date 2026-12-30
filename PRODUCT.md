# Product

<!-- impeccable:product-schema 1 -->

What purrclaws is for, for whoever designs or changes its pages. How to install it is in [`README.md`](README.md).

## Platform

web

## Stack

React and Tailwind CSS, built by Vite, served by the Rust server in `crates/server`.

## Users

People who let AI agents work for them on a computer of their own: a laptop, a small server at home. Some are developers, some
have never opened a terminal. They come from a desk, and between two other things from a phone. Many write Thai and English in
one sentence.

## Product Purpose

One page for all your agents: talk to them, see who works and who waits for you, give them a team, rooms and tasks. Somebody
who comes back after an hour sees within seconds what happened, what was refused and what needs a yes.

## Positioning

- Agents work as a team with names, faces and jobs, not as numbered sessions.
- Easier to read than a terminal, and the terminal is one click away: the same session, in its engine's own program.
- Open engines: thClaws first, omp second, both on GLM with one key.
- Your computer, your files: nothing goes out but what the model has to read.

## Capabilities and Constraints

- An engine asks before it changes something, and the page is where a person answers. A question that nobody sees is a bug.
- A session has one writer: a chat, a terminal or a pane. The page says who.
- The server is reached on the computer itself or over the owner's tailnet. No public listener.
- Four looks, light and dark, English and Thai. Thai text has to look right everywhere, also cut and in tables.
- Works from 390 px to a wide screen. Nothing is hidden on a phone without a way to it.

## Brand Commitments

- Name: **purrclaws**, a fork of purrbot from the Cat Lab family. The cats are Thailand's own breeds.
- No product of Z.ai, thClaws or omp; the page names each engine as what it is.

## Evidence on Hand

- Pictures of the running app in `docs/proof/`.
- No testimonials and no numbers about users: do not invent any.

## Product Principles

1. What waits for you comes first, on every page.
2. Reading beats raw output: the same transcript, laid out to be read.
3. Honest state: which engine and model answered, what was denied, when a turn failed and what to do then.
4. The first minute counts: a new install opens with a team that answers.
5. Private by default.
