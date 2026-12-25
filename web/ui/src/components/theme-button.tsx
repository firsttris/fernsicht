import { Moon, Sun } from "lucide-react";

import { chooseTheme, useTheme } from "../lib/theme";
import { t } from "../strings";
import { IconButton } from "./button";

/** Switches between dark and light. */
export function ThemeButton() {
  const { shown } = useTheme();
  const next = shown === "dark" ? "light" : "dark";
  const label = t(next === "light" ? "Helles Design" : "Dunkles Design");
  return (
    <IconButton label={label} onClick={() => chooseTheme(next)}>
      {next === "light" ? <Sun size={16} /> : <Moon size={16} />}
    </IconButton>
  );
}
