import { lazy, Suspense, useState } from "react";
import { Badge, Button, Drawer, Layout, Menu, Skeleton, Tooltip } from "antd";
import {
  AppstoreOutlined,
  BarcodeOutlined,
  CloudUploadOutlined,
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
import { useJobsOverview } from "../hooks/queries";
import { WorkPanel } from "../features/jobs/WorkPanel";
import { NavigationContext, PAGE_LABELS, type PageKey } from "./navigation";

const PAGES = {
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
  upload: lazy(() =>
    import("../features/upload/UploadPage").then((m) => ({
      default: m.UploadPage,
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
  recognition: lazy(() =>
    import("../features/recognition/RecognitionPage").then((m) => ({
      default: m.RecognitionPage,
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
  const queues = useJobsOverview().data ?? [];
  const running = queues.reduce((sum, q) => sum + q.running, 0);
  const pending = queues.reduce((sum, q) => sum + q.pending, 0);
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
            theme="dark"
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
                  item("upload", <CloudUploadOutlined />),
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
                  item("recognition", <BarcodeOutlined />),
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
            <Button
              className="activity-button"
              icon={<ThunderboltOutlined />}
              onClick={() => setWorkOpen(true)}
            >
              <Badge status={running ? "processing" : "default"} />
              <span>{running ? `${running} đang chạy` : "Tác vụ"}</span>
              {pending > 0 && (
                <span className="activity-count">{pending} chờ</span>
              )}
            </Button>
          </header>
          <Layout.Content className="app-content" key={page}>
            <Suspense fallback={<Skeleton active paragraph={{ rows: 8 }} />}>
              <Page />
            </Suspense>
          </Layout.Content>
        </Layout>
      </Layout>
      <Drawer
        title="Tác vụ đang xử lý"
        open={workOpen}
        onClose={() => setWorkOpen(false)}
        size={500}
        destroyOnHidden
      >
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
