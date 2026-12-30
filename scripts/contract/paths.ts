// Where the contract's files are, and where its temporary homes go.
import { homedir } from "node:os";
import { join, resolve } from "node:path";

export const ROOT = resolve(import.meta.dir, "../..");
export const CONTRACT = join(ROOT, "test", "contract");
export const SEED_DIR = join(CONTRACT, "seed");
export const GOLDEN = join(CONTRACT, "golden");
export const ALLOWED = join(CONTRACT, "allowed.json");
export const ROUTES = join(CONTRACT, "routes.json");
export const PEOPLE = join(CONTRACT, "people.json");
export const DOCS = join(ROOT, "docs", "contract");
// not the system's temp folder: the server leaves chats of /tmp and /var/folders out of its agent list, and on a Mac those
// two are links, so an answer would name one folder in two ways
export const WORLDS = process.env.CONTRACT_TMP || join(homedir(), ".cache", "purrclaws-contract");
