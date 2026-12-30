import type { Group } from "../runner";
import { claude } from "./claude";
import { chains, edges, plugin } from "./edges";
import { files, proof } from "./files";
import { brain, data, debug, mcp, plugins } from "./library";
import { herdr, hub, term } from "./machine";
import { people, signin } from "./people";
import { roles } from "./roles";
import { rooms, tasks } from "./rooms";
import { sessions } from "./sessions";
import { settings } from "./settings";
import { shell } from "./shell";
import { system } from "./system";
import { charter, teams } from "./teams";
import { events, omp, turns } from "./turns";

/** in the order of the issues they belong to */
export const groups: Group[] = [shell, roles, people, signin, settings, system, turns, omp, sessions, claude, events, files, proof, teams, charter, rooms, tasks, herdr, term, hub, plugins, brain, mcp, debug, data, edges, chains, plugin];
