export default ({ args, writer }: { args: string[]; writer: (...x: unknown[]) => void }) => {
  writer("hello", ...args);
  return { ok: args[0] !== "fail", exitCode: args[0] === "fail" ? 3 : 0 };
};
