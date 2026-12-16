import { createContext, useContext } from "react";

export type PageKey =
  | "dashboard"
  | "telegram"
  | "library"
  | "albums"
  | "packaging"
  | "artwork"
  | "jobs"
  | "settings"
  | "logs";
export const PAGE_LABELS: Record<PageKey, string> = {
  dashboard: "Dashboard",
  artwork: "Media",
  packaging: "Packing",
  library: "Library",
  albums: "Album",
  telegram: "Telegram",
  jobs: "Queue",
  settings: "Settings",
  logs: "Log",
};
export const NavigationContext = createContext<(page: PageKey) => void>(
  () => {},
);
export const useNavigate = () => useContext(NavigationContext);
