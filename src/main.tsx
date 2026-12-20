import "./index.css";

import React from "react";
import ReactDOM from "react-dom/client";

import { AppShell } from "@/app/AppShell";
import { initTaskbarProgress } from "@/shared/lib/taskbarProgressController";

void initTaskbarProgress();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <AppShell />
  </React.StrictMode>
);
