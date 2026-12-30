// Names of what the seed holds, for the cases. {home} is filled in when a case runs.
export const ALPHA = "{home}/Code/github.com/demo-org/alpha-oracle"; // git, a worktree, an .envrc direnv may load, a brain
export const FIX = `${ALPHA}/wt/login-fix`; // its linked worktree
export const BETA = "{home}/Code/github.com/demo-org/beta-app"; // git with no branch, an .envrc that is blocked
export const NOTES = "{home}/Code/notes"; // a folder outside git
export const CHARTER = "{home}/Code/github.com/demo-org/demo-charter";
export const GAMMA = "{home}/.purrbot-bots/gamma-oracle"; // a member whose folder is not there; its team file says sleep: short
export const DOWN = "{home}/Downloads";

// thClaws' sessions
export const LOGIN = "a1000000-0000-4000-8000-000000000001"; // alpha's main one: words, thinking, tools, pictures
export const LONG = "a1000000-0000-4000-8000-000000000002"; // 280 messages, one result far over what a page gets
export const MAIS = "a1000000-0000-4000-8000-000000000003"; // Mai's own
export const THAI = "a1000000-0000-4000-8000-000000000004"; // in the worktree, its first prompt is long and Thai
export const GONE = "a1000000-0000-4000-8000-000000000005"; // its folder is no longer there
export const MUTE = "a1000000-0000-4000-8000-000000000006"; // nobody asked anything in it
// omp's
export const OMP = "b2000000-0000-7000-8000-000000000001"; // alpha's, with a title, in a folder named the older way
export const OMP_BETA = "b2000000-0000-7000-8000-000000000002"; // beta's, without one, in a folder named the newer way
export const NOBODY = "e5000000-0000-4000-8000-00000000dead"; // no session has this id

/** teams come in the order the disk lists their files, which is no order: by id here, this computer first */
export const byId = (list: { id: string }[]) => (Array.isArray(list) ? [...list.slice(0, 1), ...list.slice(1).sort((a, b) => (a.id < b.id ? -1 : 1))] : list);
