# purrclaws

**English** · [ภาษาไทย](README.th.md)

purrclaws is a web page for your own AI agents: talk to them, give them rooms and tasks, open their terminals, from your desk
or from your phone. The agents run on [thClaws](https://github.com/thClaws/thClaws) or [omp](https://github.com/can1357/oh-my-pi),
both on the model GLM, with one key from [Z.ai](https://z.ai). Everything else stays on your computer, in one container.

![The team page: five cats, each with a job and an engine](docs/proof/13-docs/team.png)

## Install

You need Docker 28 or newer with `docker compose`, and an API key from Z.ai. Tested on Linux, x86-64 and ARM.

```bash
git clone https://github.com/laris-co/purrclaws.git && cd purrclaws
(umask 077; cat > secrets/glm_key)              # paste the key, press Enter, then Ctrl-D
docker compose up -d --build --wait             # the first time takes some minutes
docker compose logs | grep pair= | tail -1      # the link: open it in a browser on this computer
```

The link signs that browser in for a year. After that <http://127.0.0.1:4747> is enough. Treat the link like a password:
whoever opens it is an admin.

On a server without a screen, first run `ssh -L 4747:127.0.0.1:4747 <server>` on your own computer, then open the link there.

| When you see | Do |
|---|---|
| `bind source path does not exist: …/secrets/glm_key` | the second command, then the third |
| `port is already allocated`, `address already in use` | `echo PURRCLAWS_PORT=4750 >> .env`, then the third command again |
| a chat that answers `401` or `no API key found` | the key is wrong or empty: the second command, then `docker compose restart` |
| "Sign in" in the browser | the fourth command prints the link again |
| anything else | `docker compose logs` |

Every setting is in [`.env.example`](.env.example): copy the lines you want into a file `.env` and run
`docker compose up -d`.

## First steps

1. The page opens on a team of five cats. Press **Siam** and write what you want done, in English or in Thai.
2. Before an agent changes a file or runs a command, a card asks you: **Allow**, **Always** or **Deny**. The bell says when one
   waits. How much it asks is up to you: the button **Ask me** under the chat.
3. **New chat** starts one in any folder. Give each project a folder of its own ([bring your own folders in](#your-files)).
4. On the team page, **Room with everyone** opens a chat with all five. `@Korat` asks one of them.
5. **Tasks** gives a member a job and shows its result when it is done.
6. The switch **Chat | Terminal** at the top opens the same chat in the engine's own program, and back.

The page is there in Thai and in four looks: Settings → This browser.
