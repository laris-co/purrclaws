// Where the contract's files are, and where its temporary homes go.
import { existsSync, realpathSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";

export const ROOT = resolve(import.meta.dir, "../..");
export const CONTRACT = join(ROOT, "test", "contract");
export const SEED_DIR = join(CONTRACT, "seed");
export const GOLDEN = join(CONTRACT, "golden");
export const ALLOWED = join(CONTRACT, "allowed.json");
export const ROUTES = join(CONTRACT, "routes.json");
export const PEOPLE = join(CONTRACT, "people.json");
export const DOCS = join(ROOT, "docs", "contract");
/** servers say the real path of a folder, so a home must have one: a Mac's /tmp is a link, and so is many a ~/.cache */
const real = (p: string): string => (existsSync(p) || dirname(p) === p ? realpathSync(p) : join(real(dirname(p)), basename(p)));
/** where the test homes are made */
export const WORLDS = real(resolve(process.env.CONTRACT_TMP || join(homedir(), ".cache", "purrclaws-contract")));
