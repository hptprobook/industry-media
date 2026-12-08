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
        token: {
          colorPrimary: "#0f766e",
          colorInfo: "#0f766e",
          colorSuccess: "#15803d",
          colorWarning: "#b7791f",
          colorError: "#c2413a",
          colorText: "#172b3a",
          colorTextSecondary: "#75828e",
          colorBgLayout: "#f4f6f8",
          colorBorderSecondary: "#e9edf1",
          borderRadius: 10,
          fontSize: 13,
          controlHeight: 36,
          fontFamily:
            '-apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif',
        },
        components: {
          Card: { headerFontSize: 14, bodyPadding: 20, bodyPaddingSM: 16 },
          Table: { headerBg: "#f6f8fa", cellPaddingBlockSM: 12 },
          Menu: { itemHeight: 42, itemBorderRadius: 8 },
          Button: { fontWeight: 550, primaryShadow: "none" },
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
