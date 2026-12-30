// What a browser cannot see of a running container: is the file there, is the program gone, what did the server write. The
// chat scenarios (chat-*.mjs) ask this helper; scripts/proof/chats.sh starts it inside the container for as long as they run:
//   docker exec -d -e BOX=<a random word> <container> bun /app/scripts/proof/box.ts
// POST /  {"sh": "ls /home/purr"}  ->  {"out": "...", "code": 0}
// It runs any command, so: loopback only, and only for who knows the word. For a container made for tests, never one in use.
const word = process.env.BOX;
if (!word) throw new Error("BOX=<a word the scenarios know too>");
Bun.serve({
  hostname: "127.0.0.1",
  port: Number(process.env.BOX_PORT ?? 4750),
  idleTimeout: 120,
  async fetch(q) {
    if (q.headers.get("x-box") !== word) return new Response("who are you?", { status: 403 });
    const { sh } = (await q.json()) as { sh: string };
    const p = Bun.spawn(["bash", "-c", sh], { stdout: "pipe", stderr: "pipe", stdin: "ignore" });
    const [out, err] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text()]);
    return Response.json({ out: out + err, code: await p.exited });
  },
});
