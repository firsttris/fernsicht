import { LanguageRoot } from "@fernsicht/ui";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider } from "@tanstack/react-router";
import { startTheme } from "@fernsicht/ui";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import "./index.css";
import { createViewerRouter } from "./router";

startTheme();
createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <LanguageRoot>
      <QueryClientProvider client={new QueryClient()}>
        <RouterProvider router={createViewerRouter()} />
      </QueryClientProvider>
    </LanguageRoot>
  </StrictMode>,
);
