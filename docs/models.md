# Models from other places than Z.ai

thClaws answers on GLM, with your Z.ai key. It can also answer on the models of another maker, or on a server of your own.
With one of those, purrclaws runs without a Z.ai key at all.

1. **Settings → Engines → Model services → Add a service.** For Anthropic and OpenAI there is nothing to type. For a server of
   your own: a name, and its address.
2. **Put its key in its file**, on the computer that runs purrclaws, in its folder. The page shows the commands, for example:

   ```bash
   (umask 077; cat > secrets/keys/api.anthropic.com)    # paste the key, press Enter, then Ctrl-D
   docker compose restart
   ```

   A server of your own that asks for no key needs no file. The page never shows a key and never asks for one.
3. **Pick a model**: in the box under a chat, in the app by the mark in the head of a chat, in a member's settings, or for the whole
   engine in Settings → Engines. Its name says where it is asked: `anthropic/claude-opus-5-6`, `upstairs/qwen3-8b`.

People you invited (role user) can use a service only after you say so, with the switch in its row: it is your money, or your
machine.

![The settings page with a server of one's own and Anthropic](proof/115-model-services/settings.webp)

## A server of your own

It has to talk like OpenAI (`/chat/completions`, with streaming and tool calls), as these do. An agent begins with some 10,000
tokens of instructions and tools, so a model has to take at least **16k tokens at once**, and is comfortable from 32k. A smaller one
is refused before anything is sent, with the number it needs.

| | start it with | |
|---|---|---|
| [vLLM](https://docs.vllm.ai/en/latest/features/tool_calling.html) | `vllm serve <model> --enable-auto-tool-choice --tool-call-parser <the one for your model>` | without the two flags it calls no tools. `--max-model-len` sets the size |
| [llama.cpp](https://github.com/ggml-org/llama.cpp/tree/master/tools/server) | `llama-server -m <model.gguf> --ctx-size 32768` | purrclaws reads the size from it |
| [Ollama](https://docs.ollama.com/context-length) | `OLLAMA_CONTEXT_LENGTH=64000 ollama serve` | set the size: on a small graphics card it is 4k, and Ollama does not tell purrclaws |

llama.cpp and Ollama listen on their own computer only, until you name an address of your network (`--host`, `OLLAMA_HOST`).
vLLM listens on every address, until you name one. Whoever reaches it can use it, so give vLLM and llama.cpp a key
(`--api-key`). `http://` is accepted only for addresses inside your own network; over the
internet it is `https://`. In Docker, this very computer is called `host.docker.internal`: `http://host.docker.internal:8000/v1`.

A model that cannot see pictures is asked again without them, and told that there was one.

## What is kept from whom

- **A key goes to the address whose name is on its file**, whatever the settings say. Change a service's address, and it has no key
  until you make a file for the new one. The Z.ai key goes to no other service, and no other key to Z.ai.
- In the container the keys come in as the Z.ai key does: read once at the start, in no file or variable that an agent's
  command can open ([rust.md](rust.md#the-model-key)). A changed key counts after `docker compose restart`.
- **What you write, and the files an agent reads, go to the service you picked.** The Proof page says for every answer where it was asked.

## Not there yet

- **omp** answers on GLM only. An engine from a plugin picks its models by itself.
- **thClaws' own screen in a terminal** (Terminal, Run in herdr) answers on GLM only. A chat on another service says so and goes on
  in the chat.
- OpenAI models that answer at `/responses` only (the `-pro` and `-codex` ones) are not offered.
- The price of an answer is shown for GLM, Anthropic and OpenAI, at their list prices.
