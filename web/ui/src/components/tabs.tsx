import type { KeyboardEvent, ReactNode } from "react";

import { cn } from "../lib/utils";

export interface Tab<T extends string> {
  value: T;
  label: string;
}

/** Tabs over the page they switch (WAI-ARIA tabs: one tab stop, the arrow
 * keys choose). */
export function Tabs<T extends string>({
  label,
  tabs,
  value,
  onChange,
  children,
}: {
  label: string;
  tabs: Tab<T>[];
  value: T;
  onChange: (value: T) => void;
  children: ReactNode;
}) {
  const step = (e: KeyboardEvent<HTMLDivElement>) => {
    const now = tabs.findIndex((x) => x.value === value);
    const next = {
      ArrowRight: (now + 1) % tabs.length,
      ArrowLeft: (now - 1 + tabs.length) % tabs.length,
      Home: 0,
      End: tabs.length - 1,
    }[e.key];
    if (next === undefined) return;
    e.preventDefault();
    onChange(tabs[next]!.value);
    e.currentTarget.querySelectorAll<HTMLElement>("[role=tab]")[next]?.focus();
  };
  return (
    <>
      <div
        role="tablist"
        aria-label={label}
        onKeyDown={step}
        className="flex flex-wrap gap-x-6 border-b border-border"
      >
        {tabs.map((x) => (
          <button
            key={x.value}
            type="button"
            role="tab"
            id={`tab-${x.value}`}
            aria-selected={x.value === value}
            aria-controls="tab-panel"
            tabIndex={x.value === value ? 0 : -1}
            onClick={() => onChange(x.value)}
            className={cn(
              "-mb-px cursor-pointer border-0 border-b-2 border-solid border-transparent bg-transparent px-0.5 pb-2.5 text-sm text-muted-foreground transition-colors hover:text-foreground",
              x.value === value && "border-foreground font-medium text-foreground",
            )}
          >
            {x.label}
          </button>
        ))}
      </div>
      <div
        role="tabpanel"
        id="tab-panel"
        aria-labelledby={`tab-${value}`}
        className="flex flex-col gap-6"
      >
        {children}
      </div>
    </>
  );
}
