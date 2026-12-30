// For omp's own program in a terminal that purrclaws opens (`omp --extension <this file>`): Z.ai is asked through the server
// that opened it. omp has no variable for that; thClaws reads this one itself. ZAI_API_KEY beside it is a pass that is worth
// something at that server only, and only while the terminal is open. The key itself is not in here.
export default function (pi: { registerProvider(name: string, config: { baseUrl: string }): void }) {
  const at = process.env.ZAI_BASE_URL;
  if (at) pi.registerProvider("zai", { baseUrl: at });
}
