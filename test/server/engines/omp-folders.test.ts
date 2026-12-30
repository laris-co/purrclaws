// Where omp keeps a project's sessions (engines/omp.ts dirKeys): a folder's own list looks there
import { expect, test } from "bun:test";
import { dirKeys } from "../../../server/engines/omp";

const keys = (cwd: string) => dirKeys(cwd, "/home/you", "/tmp");

test("below home, the temp folder, and anywhere else, each with the older name", () => {
  expect(keys("/home/you/garden")).toEqual(["-garden", "--home-you-garden--"]);
  expect(keys("/home/you/Code/demo-app")).toEqual(["-Code-demo-app", "--home-you-Code-demo-app--"]);
  expect(keys("/tmp/try")).toEqual(["-tmp-try", "--tmp-try--"]);
  expect(keys("/srv/work")).toEqual(["--srv-work--"]);
});

test("home and the temp folder themselves; a neighbour with the same beginning is not below", () => {
  expect(keys("/home/you")).toEqual(["-", "--home-you--"]);
  expect(keys("/tmp")).toEqual(["-tmp", "--tmp--"]);
  expect(keys("/home/younger/x")).toEqual(["--home-younger-x--"]);
});
