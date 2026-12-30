# The team charter

A charter says who is in a team: a few YAML files in a folder that is a git repository. purrclaws reads it when it starts and makes the team from it, so a fresh install opens with somebody to talk to.

| member | job | engine |
|---|---|---|
| **Siam** สยาม | leads: splits the work, keeps everyone honest | thClaws |
| **Supha** ศุภา | builds | omp |
| **Korat** โคราช | reviews, and tries to break it | thClaws |
| **Manee** มณี | writes, in Thai and in English | thClaws |
| **Konja** โกนจา | keeps the machine healthy | omp |

They are Thailand's five old cat breeds: the Siamese, the Suphalak, the Korat, the Khao Manee and the Konja. Supha and Konja are on omp because it asks before each command and each edit: they can do the work, and you still say yes or no.

## Where it is

`PURRBOT_CHARTER` points at a charter. If that folder is a git repository of its own, it is used where it is. If it is not (the one in the image is read-only and has no history), the first start copies it to `~/charter`, makes the copy a repository, and uses the copy from then on. **`~/charter` is yours**: a newer image never writes over it. `PURRBOT_CHARTER_HOME` names another place for the copy. A first start that was stopped half way is finished by the next one.

Each member gets a home, `~/team/<name>`, with who it is in `AGENTS.md` (`CLAUDE.md` is a link to the same file). Its chats run there.

## Change it

1. Edit the files in `~/charter`, for example `engine: thclaws` to `engine: omp` in `oracles/korat/config.yaml`.
2. Commit: `git -C ~/charter commit -am "Korat on omp"`. The page shows the last commit beside the files.
3. Restart purrclaws, or press **Read it again** on the Team page.

What a new chat gets is the new engine and soul. A chat that is there already stays on the engine it began with.

The team can get another name too: change `name:` in its file, and it is the same team with its new name, its chats and its rooms. It is known by its file; if you rename the file, by its name; if you rename both at once, by who is in it.

A mistake in a file (an engine this server does not have, YAML that does not parse) changes nothing: the team stays as it was, and the Team page and the log say what is wrong and where.

**Add a member** on the Team page writes the new member into the charter as a commit on a branch of its own, and the member is in the team at once. To make it part of the charter: `git -C ~/charter merge <the branch the page named>`. Several of them can be merged one after the other: `.gitattributes` tells git to keep the lines of both.

## Who wins, the charter or the app?

A member can also be changed in the app (its page → Bot settings). purrclaws remembers what the charter said the last time it was read, so it can tell the two apart, field by field:

- **You did not touch the field in the app:** the charter wins. Its new word comes in at the next start.
- **You changed it in the app:** the app wins, also when the charter changes later. The start's log and **Read it again** name the field and what the charter says. To give it back to the charter, type the charter's own value in Bot settings: from then on it follows the charter again.
- **A member left the charter:** it leaves the team. If you had changed it in the app, it stays.
- **A member you added in the app** stays. When the charter gets a member with the same folder, they are one.
- **You deleted the whole team in the app:** it stays deleted. *Workspaces → Import a team → Team charter repo* brings it back.

The same goes for `AGENTS.md` in a member's home. While it is still exactly what purrclaws wrote, it follows the soul. Once you or the member wrote in it, purrclaws never touches it again: a new soul in the charter is then not in it, and the log and **Read it again** say so. To let purrclaws write it again, move your file away and read the charter again. A folder that had an `AGENTS.md` or a `CLAUDE.md` before keeps it.

Nothing is thrown away: folders, chats and rooms of a member that left are still there.

## The files

`teams/<team>.yaml`

| key | what it says |
|---|---|
| `name`, `purpose` | the team (any language), and what it is for |
| `lead` | which member leads |
| `bodies` | where the members' folders are. `~/team/{name}` gives each a home that purrclaws makes |
| `engine`, `model` | for members that name none |
| `members` | a list: `name` (its folder's name too: small letters, no `/`), `role`, and if you like any key of the table below |

`oracles/<name>/config.yaml`, one member. Every key is optional.

| key | what it says |
|---|---|
| `display`, `aliases` | the name on the page, and other names it answers to (`@สยาม` works in a room) |
| `engine` | who answers for it: `thclaws`, `omp`, or another engine of this server (Settings → Engine lists them) |
| `model` | that engine's model, `provider/id`, for example `zai/glm-5.4`. None: the engine's own default |
| `soul` | who it is, how it works, what it never does; at most 2000 characters |
| `body` | a folder of its own instead of a home |

`oracles/<name>/icon.jpg` (or png, webp, gif, svg) is its face.

A turn runs on the first engine that somebody names, in this order: the turn itself, the chat it continues, the member, the folder's choice in the composer, Settings.

A `role` can hold two languages with ` · ` between them. A page in Thai shows the Thai first.

## Your own team

Make a folder with the same two kinds of files, `git init` it, commit, and set `PURRBOT_CHARTER` to it before the first start. On a server that has a team already, use *Workspaces → Import a team → Team charter repo*. Several files in `teams/` are several teams.
