import { expect, test } from "bun:test";
import { left } from "../../scripts/steady-left";

test.skipIf(process.platform !== "linux")("a program left behind without the run's variable and folder is seen", async () => {
  // as a test would leave one: no environment, standing elsewhere, its parent gone
  const p = Bun.spawn(["/bin/sh", "-c", "cd / && env -i sleep 37 >/dev/null 2>&1 & exit 0"], { detached: true });
  await p.exited;
  try {
    const seen = () => left("/nowhere", "STEADY_RUN=nothing", new Set([p.pid]));
    for (let i = 0; i < 500 && !seen().includes("sleep 37"); i++) await Bun.sleep(10);
    expect(seen()).toContain("sleep 37");
    expect(left("/nowhere", "STEADY_RUN=nothing", new Set())).not.toContain("sleep 37");
  } finally {
    left.stop(p.pid);
  }
});
