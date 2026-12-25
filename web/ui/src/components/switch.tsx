import type * as React from "react";

import { cn } from "../lib/utils";

/** On or off, at once (a checkbox drawn as a switch). */
export function Switch({ className, ...props }: Omit<React.ComponentProps<"input">, "type">) {
  return (
    <input
      type="checkbox"
      // biome-ignore lint/a11y/useAriaPropsForRole: a checkbox has its state by itself
      role="switch"
      className={cn(
        "relative m-0 h-5 w-9 shrink-0 cursor-pointer appearance-none rounded-full border border-input bg-muted transition-colors",
        "before:absolute before:top-[2px] before:left-[2px] before:size-3.5 before:rounded-full before:bg-muted-foreground before:transition-transform",
        "checked:border-primary checked:bg-primary checked:before:translate-x-4 checked:before:bg-primary-foreground",
        "disabled:cursor-default disabled:opacity-50",
        className,
      )}
      {...props}
    />
  );
}
