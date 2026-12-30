// The engine that answers for a team member (thClaws, omp ...), with its model when it has one of its own: on the Team
// page, the team's home, the member's page and beside its answers in a room.
import { Workflow } from "lucide-react";
import { engineLabel, engineStatus, shortModel, useEngines } from "../lib/engines";
import { LOOK } from "../lib/look";
import { t } from "../lib/i18n";

export function EngineChip({ engine, model, className = "" }: { engine?: string; model?: string; className?: string }) {
  const engines = useEngines();
  if (!engine) return null;
  const view = engines.find((e) => e.id === engine);
  const label = engineLabel(engines, engine);
  // the list is asked for once a page load: until it is here nothing can be called missing
  const bad = !engines.length || view?.ready ? null : view ? t("Not ready: @status. See Settings → Engines", { "@status": engineStatus(view) }) : t("This server has no engine named @engine", { "@engine": engine });
  const tip = [t("Answers on @engine", { "@engine": label }), model ? t("model @model", { "@model": model }) : "", bad].filter(Boolean).join(" · ");
  return (
    <span
      data-engine={engine}
      title={tip}
      className={`inline-flex shrink-0 items-center sp-gap-5 rounded-md px-1.5 py-0.5 text-[11.5px] leading-[15px] ${bad ? "text-danger" : "text-soft"} ${LOOK === "purple" ? "bg-select font-semibold" : "bg-code"} ${className}`}
    >
      <Workflow size={11} strokeWidth={1.9} className="shrink-0" />
      {label}
      {model && <span className="font-mono text-[10.5px] text-faint">{shortModel(model)}</span>}
    </span>
  );
}
