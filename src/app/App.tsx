import { lazy, Suspense, useState } from "react";
import { Button, Divider, Drawer, Layout, Menu, Skeleton, Tooltip } from "antd";
import {
  AppstoreOutlined,
  InboxOutlined,
  DashboardOutlined,
  FileSearchOutlined,
  FolderOpenOutlined,
  MenuFoldOutlined,
  MenuUnfoldOutlined,
  OrderedListOutlined,
  PictureOutlined,
  SendOutlined,
  SettingOutlined,
  ThunderboltOutlined,
} from "@ant-design/icons";
import { ActivityLanes, LaneDot, useActivity } from "../features/activity/ActivityLanes";
import { headline } from "../features/activity/activity";
import { WorkPanel } from "../features/jobs/WorkPanel";
import { NavigationContext, PAGE_LABELS, type PageKey } from "./navigation";

const PAGES = {
  packaging: lazy(() => import("../features/packaging/PackagingPage").then((m) => ({ default: m.PackagingPage }))),
  dashboard: lazy(() =>
    import("../features/dashboard/DashboardPage").then((m) => ({
      default: m.DashboardPage,
    })),
  ),
  artwork: lazy(() =>
    import("../features/artwork/ArtworkPage").then((m) => ({
      default: m.ArtworkPage,
    })),
  ),
  library: lazy(() =>
    import("../features/library/LibraryPage").then((m) => ({
      default: m.LibraryPage,
    })),
  ),
  albums: lazy(() =>
    import("../features/albums/AlbumsPage").then((m) => ({
      default: m.AlbumsPage,
    })),
  ),
  jobs: lazy(() =>
    import("../features/jobs/JobsPage").then((m) => ({ default: m.JobsPage })),
  ),
  telegram: lazy(() =>
    import("../features/telegram/TelegramPage").then((m) => ({
      default: m.TelegramPage,
    })),
  ),
  settings: lazy(() =>
    import("../features/settings/SettingsPage").then((m) => ({
      default: m.SettingsPage,
    })),
  ),
  logs: lazy(() =>
    import("../features/logs/AuditLogPage").then((m) => ({
      default: m.AuditLogPage,
    })),
  ),
};
const item = (key: PageKey, icon: React.ReactNode) => ({
  key,
  icon,
  label: PAGE_LABELS[key],
});

export function App() {
  const [page, setPage] = useState<PageKey>("dashboard");
  const [collapsed, setCollapsed] = useState(false);
  const [workOpen, setWorkOpen] = useState(false);
  const lanes = useActivity();
  const now = headline(lanes);
  const busy = lanes.filter((l) => l.state === "running").length;
  const Page = PAGES[page];
  return (
    <NavigationContext.Provider value={setPage}>
      <Layout className="app-shell">
        <Layout.Sider
          className="app-sidebar"
          width={226}
          collapsedWidth={72}
          collapsed={collapsed}
          breakpoint="lg"
          onBreakpoint={setCollapsed}
        >
          <div className="brand">
            <div className="brand-mark">
              <PictureOutlined />
            </div>
            {!collapsed && (
              <div>
                <strong>Industry Media</strong>
                <small>WORKSPACE</small>
              </div>
            )}
          </div>
          <Menu
            theme="light"
            mode="inline"
            selectedKeys={[page]}
            onClick={({ key }) => setPage(key as PageKey)}
            items={[
              item("dashboard", <DashboardOutlined />),
              {
                type: "group",
                label: collapsed ? "" : "XỬ LÝ MEDIA",
                children: [
                  item("artwork", <PictureOutlined />),
                  item("packaging", <InboxOutlined />),
                  item("library", <FolderOpenOutlined />),
                  item("albums", <AppstoreOutlined />),
                ],
              },
              {
                type: "group",
                label: collapsed ? "" : "VẬN HÀNH",
                children: [
                  item("jobs", <OrderedListOutlined />),
                  item("telegram", <SendOutlined />),
                ],
              },
              {
                type: "group",
                label: collapsed ? "" : "HỆ THỐNG",
                children: [
                  item("settings", <SettingOutlined />),
                  item("logs", <FileSearchOutlined />),
                ],
              },
            ]}
          />
          <div className="sidebar-bottom">
            <span className="status-dot dot-active" />
            {!collapsed && <span>Lưu trữ trên máy</span>}
          </div>
        </Layout.Sider>
        <Layout className="app-main">
          <header className="app-topbar">
            <div className="topbar-location">
              <Tooltip title={collapsed ? "Mở menu" : "Thu gọn menu"}>
                <Button
                  type="text"
                  aria-label="Thu gọn menu"
                  icon={
                    collapsed ? <MenuUnfoldOutlined /> : <MenuFoldOutlined />
                  }
                  onClick={() => setCollapsed(!collapsed)}
                />
              </Tooltip>
              <span>
                Workspace <span className="breadcrumb-slash">/</span>{" "}
                <strong>{PAGE_LABELS[page]}</strong>
              </span>
            </div>
            <button
              type="button"
              className="activity-ticker"
              title="Xem app đang làm gì"
              onClick={() => setWorkOpen(true)}
            >
              <LaneDot state={now?.state ?? "idle"} />
              <span className="ticker-text">
                <strong>{now ? now.title : "Đang nghỉ"}</strong>
                <span>{now ? now.headline : "Không có việc nào đang chạy"}</span>
              </span>
              {now?.percent !== undefined && (
                <span className="ticker-percent">{now.percent}%</span>
              )}
              {busy > 1 && <span className="activity-count">+{busy - 1} việc</span>}
              <ThunderboltOutlined />
            </button>
          </header>
          <Layout.Content className="app-content" key={page}>
            <Suspense fallback={<Skeleton active paragraph={{ rows: 8 }} />}>
              <Page />
            </Suspense>
          </Layout.Content>
        </Layout>
      </Layout>
      <Drawer
        title="App đang làm gì"
        open={workOpen}
        onClose={() => setWorkOpen(false)}
        size={500}
        destroyOnHidden
      >
        <ActivityLanes onOpen={() => setWorkOpen(false)} />
        <Divider titlePlacement="start" plain>Tác vụ trong hàng đợi</Divider>
        <WorkPanel />
        <Button
          block
          className="mt-16"
          onClick={() => {
            setPage("jobs");
            setWorkOpen(false);
          }}
        >
          Mở Hàng đợi
        </Button>
      </Drawer>
    </NavigationContext.Provider>
  );
}
