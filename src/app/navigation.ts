import { createContext, useContext } from "react";

export type PageKey =
  | "dashboard"
  | "telegram"
  | "library"
  | "albums"
  | "recognition"
  | "artwork"
  | "upload"
  | "jobs"
  | "settings"
  | "logs";
export const PAGE_LABELS: Record<PageKey, string> = {
  dashboard: "Tổng quan",
  artwork: "So artwork",
  upload: "Upload",
  library: "Ảnh & video",
  albums: "Album",
  telegram: "Telegram",
  recognition: "Nhận diện",
  jobs: "Hàng đợi",
  settings: "Cài đặt",
  logs: "Nhật ký",
};
export const NavigationContext = createContext<(page: PageKey) => void>(
  () => {},
);
export const useNavigate = () => useContext(NavigationContext);
