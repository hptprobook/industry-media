import { MetricGrid } from "../../components/MetricGrid";
import { Notify } from "../../components/Notify";
import { ProgressPanel } from "../../components/ProgressPanel";
import { useState } from "react";
import { App, Button, Card, Flex, Select, Table, Typography } from "antd";
import { RedoOutlined } from "@ant-design/icons";
import { QueryError } from "../../components/QueryError";
import {
  useRetryFailedMedia,
  useTelegramMedia,
  useTelegramMonitorStatus,
} from "../../hooks/queries";
import { toBackendError } from "../../services/backend";
import type { DownloadStatus, TelegramMedia } from "../../types/api";
import { formatBytes, mediaError, STATUS_LABELS } from "./mediaLabels";

const PAGE_SIZE = 20;

/** Download progress and the media rows, paged in SQLite. */
export function MediaCard() {
  const { message } = App.useApp();
  const [page, setPage] = useState(1);
  const [status, setStatus] = useState<DownloadStatus | null>(null);
  const monitor = useTelegramMonitorStatus();
  const media = useTelegramMedia({
    chatId: null,
    status,
    limit: PAGE_SIZE,
    offset: (page - 1) * PAGE_SIZE,
  });
  const retry = useRetryFailedMedia();
  const m = monitor.data;

  return (
    <Card
      title="Media đã nhận"
      extra={
        <Button
          icon={<RedoOutlined />}
          loading={retry.isPending}
          disabled={!m?.counts.failed}
          onClick={() =>
            retry
              .mutateAsync(undefined)
              .catch((e) => void message.error(toBackendError(e).message))
          }
        >
          Tải lại mục lỗi
        </Button>
      }
    >
      <Flex vertical gap={12}>
        {m && m.pausedSeconds > 0 && (
          <Notify
            type="warning"
            title="Telegram đang tạm dừng tải"
            description="Telegram yêu cầu chờ trước khi tiếp tục."
          />
        )}
        {m?.quotaExceeded && (
          <Notify
            type="error"
            title="Đã chạm hạn mức đĩa, tạm ngừng tải. Tăng hạn mức trong Cài đặt."
          />
        )}
        {m?.lastErrorCode && (
          <Notify
            type="error"
            title={`Lỗi gần nhất: ${mediaError(m.lastErrorCode)}`}
          />
        )}
        {m && (
          <>
            <MetricGrid
              compact
              items={[
                { label: "Đã tải", value: m.counts.completed, tone: "success" },
                {
                  label: "Đang tải",
                  value: m.counts.downloading,
                  tone: "accent",
                },
                { label: "Đang chờ", value: m.counts.pending },
                {
                  label: "Lỗi",
                  value: m.counts.failed,
                  tone: m.counts.failed ? "danger" : "default",
                },
              ]}
            />
            <ProgressPanel
              title="Tải media"
              done={m.counts.completed}
              total={
                m.counts.completed +
                m.counts.downloading +
                m.counts.pending +
                m.counts.failed
              }
              active={m.counts.downloading > 0}
              paused={m.pausedSeconds > 0}
              detail={
                m.pausedSeconds > 0
                  ? `Tiếp tục sau ${m.pausedSeconds} giây`
                  : `${formatBytes(m.usedBytes)} / ${formatBytes(m.quotaBytes)}`
              }
            />
          </>
        )}
        <Select<DownloadStatus | "all">
          aria-label="Lọc trạng thái"
          style={{ width: 180 }}
          value={status ?? "all"}
          onChange={(v) => {
            setStatus(v === "all" ? null : v);
            setPage(1);
          }}
          options={[
            { value: "all", label: "Tất cả trạng thái" },
            ...Object.entries(STATUS_LABELS).map(([value, label]) => ({
              value: value as DownloadStatus,
              label,
            })),
          ]}
        />
        {media.error && (
          <QueryError
            error={media.error}
            title="Không đọc được danh sách media"
          />
        )}
        <Table<TelegramMedia>
          rowKey="id"
          size="small"
          loading={media.isLoading}
          dataSource={media.data?.items ?? []}
          pagination={{
            current: page,
            pageSize: PAGE_SIZE,
            total: media.data?.total ?? 0,
            showSizeChanger: false,
            onChange: setPage,
          }}
          columns={[
            {
              title: "Thời gian",
              dataIndex: "messageDate",
              render: (d: string) => new Date(d).toLocaleString("vi-VN"),
            },
            { title: "Chat", dataIndex: "chatTitle" },
            { title: "Chú thích", dataIndex: "caption", ellipsis: true },
            { title: "Loại", dataIndex: "mimeType" },
            { title: "Kích thước", dataIndex: "fileSize", render: formatBytes },
            {
              title: "Trạng thái",
              render: (_, r) => (
                <Flex vertical>
                  <span>{STATUS_LABELS[r.downloadStatus]}</span>
                  {r.errorCode && (
                    <Typography.Text type="secondary">
                      {mediaError(r.errorCode)}
                    </Typography.Text>
                  )}
                </Flex>
              ),
            },
          ]}
        />
      </Flex>
    </Card>
  );
}
