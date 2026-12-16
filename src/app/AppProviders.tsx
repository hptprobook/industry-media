import type { ReactNode } from "react";
import { useState } from "react";
import { App as AntApp, ConfigProvider } from "antd";
import viVN from "antd/locale/vi_VN";
import dayjs from "dayjs";
import "dayjs/locale/vi";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { NotificationsProvider } from "../components/Notify";
import { UploadQueueProvider } from "../features/upload/UploadQueue";

dayjs.locale("vi");

export function createQueryClient() {
  return new QueryClient({
    defaultOptions: {
      queries: { retry: 1, refetchOnWindowFocus: false, staleTime: 5_000 },
      mutations: { retry: 0 },
    },
  });
}

export function AppProviders({
  children,
  client,
}: {
  children: ReactNode;
  client?: QueryClient;
}) {
  const [queryClient] = useState(() => client ?? createQueryClient());
  return (
    <ConfigProvider
      locale={viVN}
      theme={{
        // Neumorphic theme: every surface shares the background colour and is raised or sunk by
        // shadows (styles/global.css). Pastel status colours are explicit, because the tints antd
        // derives from a dark colour come out greyish.
        token: {
          colorPrimary: "#5b7cf0",
          colorInfo: "#5b7cf0",
          colorSuccess: "#3fb68b",
          colorWarning: "#e0a23a",
          colorError: "#e5677d",
          colorLink: "#4d6be0",
          colorText: "#3b4357",
          colorTextSecondary: "#7f879a",
          colorTextTertiary: "#a3aabb",
          colorBgLayout: "#e9edf3",
          colorBgContainer: "#e9edf3",
          colorBgElevated: "#f1f3f8",
          colorBorder: "#d9dee8",
          colorBorderSecondary: "#dfe3eb",
          colorSplit: "rgba(163, 177, 198, 0.25)",
          colorPrimaryBg: "#e1e7fb",
          colorPrimaryBgHover: "#d3dcfa",
          colorInfoBg: "#e1e7fb",
          colorInfoBorder: "#c9d4f7",
          colorSuccessBg: "#dcf3ea",
          colorSuccessBorder: "#bfe8d8",
          colorWarningBg: "#fbefd9",
          colorWarningBorder: "#f3dcb0",
          colorErrorBg: "#fbe3e8",
          colorErrorBorder: "#f3c6d0",
          colorFillQuaternary: "#e2e6ee",
          borderRadius: 14,
          borderRadiusLG: 20,
          borderRadiusSM: 10,
          fontSize: 13,
          controlHeight: 38,
          boxShadow: "8px 8px 18px #c8ceda, -8px -8px 18px #ffffff",
          boxShadowSecondary: "10px 10px 24px #c3c9d6, -6px -6px 18px #ffffff",
          fontFamily:
            '-apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif',
        },
        components: {
          Card: { headerFontSize: 14, bodyPadding: 22, bodyPaddingSM: 16, headerBg: "transparent" },
          Table: { headerBg: "transparent", rowHoverBg: "#e2e7f0", cellPaddingBlockSM: 12, borderColor: "rgba(163, 177, 198, 0.22)" },
          Menu: {
            itemHeight: 42,
            itemBorderRadius: 14,
            itemBg: "transparent",
            itemColor: "#6b7489",
            itemHoverBg: "transparent",
            itemHoverColor: "#3b4357",
            itemSelectedBg: "#e9edf3",
            itemSelectedColor: "#4d6be0",
            groupTitleColor: "#a3aabb",
          },
          Button: { fontWeight: 600, primaryShadow: "none", defaultShadow: "none", dangerShadow: "none" },
          Tag: { defaultBg: "#e1e5ed", defaultColor: "#6b7489" },
          Segmented: { trackBg: "#e9edf3", itemSelectedBg: "#e9edf3" },
          Switch: { colorTextQuaternary: "#cfd5e0" },
        },
      }}
    >
      <AntApp notification={{ maxCount: 4 }} message={{ maxCount: 3 }}>
        <NotificationsProvider>
          <QueryClientProvider client={queryClient}>
            <UploadQueueProvider>{children}</UploadQueueProvider>
          </QueryClientProvider>
        </NotificationsProvider>
      </AntApp>
    </ConfigProvider>
  );
}
