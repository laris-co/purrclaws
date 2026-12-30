// A segmented control (Paper M3): All 6 · Working 3 · Needs you 2.
export function Segmented<T extends string>({ value, options, onChange, label }: { value: T; options: { id: T; label: string }[]; onChange: (v: T) => void; label: string }) {
  return (
    <div role="tablist" aria-label={label} className="flex gap-1 rounded-[14px] bg-raise p-1">
      {options.map((o) => (
        <button
          key={o.id}
          type="button"
          role="tab"
          aria-selected={value === o.id}
          onClick={() => onChange(o.id)}
          className={`flex-auto rounded-[10px] px-1.5 py-2 whitespace-nowrap text-[13px] leading-4 ${value === o.id ? "bg-card font-bold text-ink shadow-[0_1px_3px_rgb(37_36_59/0.12)]" : "font-semibold text-soft"}`}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}
