import { Button, Card, Collapse, Flex, Skeleton, Typography } from "antd";
import {
  ArrowRightOutlined,
  PictureOutlined,
  ReloadOutlined,
} from "@ant-design/icons";
import { useQueryClient } from "@tanstack/react-query";
import dayjs from "dayjs";
import {
  useArtworkOverview,
  useAuditEvents,
  useConfig,
  useIndustrySession,
  useJobsOverview,
  useSystemInfo,
  useTelegramStatus,
} from "../../hooks/queries";
import { MetricGrid } from "../../components/MetricGrid";
import { ProgressPanel } from "../../components/ProgressPanel";
import { QueryError } from "../../components/QueryError";
import { StatusTag } from "../../components/StatusTag";
import { useNavigate } from "../../app/navigation";
import { formatBytes } from "../../utils/format";
import { ActivityLanes } from "../activity/ActivityLanes";
import { actionLabel } from "../logs/actionLabels";
import { describeSession } from "../industry/sessionView";
import { describeTelegram } from "../telegram/telegramView";
import { SystemDetails } from "./SystemDetails";

export function DashboardPage() {
  const qc = useQueryClient();
  const navigate = useNavigate();
  const artwork = useArtworkOverview();
  const queues = useJobsOverview();
  const counts = artwork.data?.counts;
  const failed = (queues.data ?? []).reduce((n, q) => n + q.failed, 0);
  return (
    <Flex vertical gap={20}>
      <div className="page-heading">
        <div>
          <span className="eyebrow">TRUNG TÂM VẬN HÀNH</span>
          <Typography.Title level={3}>Dashboard</Typography.Title>
        </div>
        <Flex gap={8}>
          <Button
            icon={<ReloadOutlined />}
            onClick={() => void qc.invalidateQueries()}
          >
            Refresh
          </Button>
          <Button
            type="primary"
            icon={<PictureOutlined />}
            onClick={() => navigate("artwork")}
          >
            Xử lý artwork
          </Button>
        </Flex>
      </div>
      {artwork.error && (
        <QueryError error={artwork.error} title="Không đọc được số liệu" />
      )}
      <MetricGrid
        items={[
          {
            label: "Đơn chờ Media",
            value: counts?.orders ?? "—",
            tone: "accent",
          },
          { label: "Library", value: counts?.mediaTotal ?? "—" },
          {
            label: "Media đã chọn",
            value: counts?.confirmed ?? "—",
            tone: "success",
          },
          {
            label: "Tác vụ cần xử lý",
            value: failed,
            tone: failed ? "warning" : "default",
          },
        ]}
      />
      <div className="dashboard-grid">
        <Card
          title="App đang làm gì"
          className="dashboard-work"
          extra={
            <Button type="link" onClick={() => navigate("jobs")}>
              Queue <ArrowRightOutlined />
            </Button>
          }
        >
          <ActivityLanes />
        </Card>
        <div className="dashboard-side">
          <ConnectionsCard />
          <ResourcesCard />
        </div>
        <ActivityCard />
      </div>
      <Collapse
        ghost
        items={[
          {
            key: "system",
            label: "Thông tin hệ thống",
            children: <SystemDetails />,
          },
        ]}
      />
    </Flex>
  );
}

function ConnectionsCard() {
  const config = useConfig();
  const session = useIndustrySession(false);
  const telegramQuery = useTelegramStatus();
  const industry = describeSession(session.data);
  const telegram = describeTelegram(telegramQuery.data);
  const navigate = useNavigate();
  return (
    <Card title="Kết nối" size="small">
      {config.error && (
        <QueryError error={config.error} title="Không đọc được cấu hình" />
      )}
      {session.error && (
        <QueryError
          error={session.error}
          title="Không đọc được phiên Industry"
        />
      )}
      {telegramQuery.error && (
        <QueryError
          error={telegramQuery.error}
          title="Không đọc được phiên Telegram"
        />
      )}
      <div className="connection-row">
        <span className="connection-icon telegram-icon">T</span>
        <div>
          <strong>Telegram</strong>
          <StatusTag status={telegram.status}>{telegram.label}</StatusTag>
        </div>
        <Button
          type="text"
          aria-label="Mở kết nối Telegram"
          icon={<ArrowRightOutlined />}
          onClick={() => navigate("telegram")}
        />
      </div>
      <div className="connection-row">
        <span className="connection-icon industry-icon">I</span>
        <div>
          <strong>Industry</strong>
          <StatusTag
            status={config.data?.industryBaseUrl ? industry.status : "pending"}
          >
            {config.data?.industryBaseUrl
              ? industry.label
              : "Chưa cấu hình URL"}
          </StatusTag>
        </div>
        <Button
          type="text"
          aria-label="Mở kết nối Industry"
          icon={<ArrowRightOutlined />}
          onClick={() => navigate("settings")}
        />
      </div>
    </Card>
  );
}

function ResourcesCard() {
  const { data, error, isLoading } = useSystemInfo();
  return (
    <Card title="Tài nguyên" size="small">
      {error && <QueryError error={error} title="Không đọc được tài nguyên" />}
      {isLoading && <Skeleton active paragraph={{ rows: 2 }} />}
      {data && (
        <>
          <MetricGrid
            compact
            items={[
              {
                label: "CPU ứng dụng",
                value:
                  data.processCpuPercent === null
                    ? "—"
                    : `${data.processCpuPercent.toFixed(1)}%`,
                detail:
                  data.processCpuCores === null
                    ? `trên ${data.cpuCount} lõi`
                    : `${data.processCpuCores.toFixed(1)} / ${data.cpuCount} lõi · TB 15 giây`,
              },
              {
                label: "RAM ứng dụng",
                value: formatBytes(data.processMemoryBytes),
                detail: "gồm cả giao diện và ffmpeg",
              },
            ]}
          />
          <ProgressPanel
            title="RAM máy"
            done={data.usedMemoryBytes}
            total={data.totalMemoryBytes}
            counter={`${formatBytes(data.usedMemoryBytes)} / ${formatBytes(data.totalMemoryBytes)}`}
          />
          {data.dataDisk && (
            <div className="resource-footer">
              Ổ đĩa còn trống{" "}
              <strong>{formatBytes(data.dataDisk.availableBytes)}</strong>
            </div>
          )}
        </>
      )}
    </Card>
  );
}

function ActivityCard() {
  const { data, error, isLoading } = useAuditEvents(6, 0);
  const navigate = useNavigate();
  return (
    <Card
      title="Hoạt động gần đây"
      className="dashboard-activity"
      extra={
        <Button type="link" onClick={() => navigate("logs")}>
          Log <ArrowRightOutlined />
        </Button>
      }
    >
      {error && <QueryError error={error} title="Không đọc được nhật ký" />}
      {isLoading ? (
        <Skeleton active paragraph={{ rows: 3 }} />
      ) : (
        <ul className="activity-list">
          {(data ?? []).map((e) => (
            <li key={e.id}>
              <div className="activity-row">
                <span className="activity-marker" />
                <span>{actionLabel(e.action)}</span>
                <time>{dayjs(e.occurredAt).format("DD/MM HH:mm:ss")}</time>
              </div>
            </li>
          ))}
          {data?.length === 0 && <li className="muted">Chưa có hoạt động</li>}
        </ul>
      )}
    </Card>
  );
}
