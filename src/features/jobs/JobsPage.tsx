import { MetricGrid } from "../../components/MetricGrid";
import { ProgressPanel } from "../../components/ProgressPanel";
import { useState } from "react";
import {
  App,
  Button,
  Card,
  Flex,
  Popconfirm,
  Select,
  Table,
  Tag,
  Typography,
} from "antd";
import {
  CaretRightOutlined,
  PauseOutlined,
  RedoOutlined,
  StopOutlined,
} from "@ant-design/icons";
import dayjs from "dayjs";
import { QueryError } from "../../components/QueryError";
import {
  useCancelJob,
  useJobs,
  useJobsOverview,
  useRetryFailedJobs,
  useRetryJob,
  useSetQueuePaused,
} from "../../hooks/queries";
import { toBackendError } from "../../services/backend";
import type { Job, JobCategory, JobState } from "../../types/api";
import {
  canCancel,
  canRetry,
  CATEGORY_LABELS,
  jobError,
  STATE_LABELS,
} from "./jobLabels";

const PAGE_SIZE = 20;

const STATE_COLORS: Record<JobState, string> = {
  pending: "default",
  running: "processing",
  completed: "success",
  failed: "error",
  cancelled: "default",
};

function useReport() {
  const { message } = App.useApp();
  return (action: Promise<unknown>) =>
    void action.catch((e) => void message.error(toBackendError(e).message));
}

export function JobsPage() {
  return (
    <Flex vertical gap={16}>
      <Typography.Title level={3} style={{ margin: 0 }}>
        Hàng đợi
      </Typography.Title>
      <QueuesCard />
      <JobsCard />
    </Flex>
  );
}

/** One row per queue that has a worker; pausing stops new jobs and lets running ones finish. */
function QueuesCard() {
  const { data, error, isLoading } = useJobsOverview();
  const setPaused = useSetQueuePaused();
  const report = useReport();
  const queues = (data ?? []).filter((q) => q.active);

  return (
    <Card
      title="Các hàng đợi"
      extra={
        <Flex gap={8}>
          <Button
            icon={<PauseOutlined />}
            disabled={!queues.some((q) => !q.paused)}
            onClick={() =>
              report(setPaused.mutateAsync({ category: null, paused: true }))
            }
          >
            Tạm dừng tất cả
          </Button>
          <Button
            icon={<CaretRightOutlined />}
            disabled={!queues.some((q) => q.paused)}
            onClick={() =>
              report(setPaused.mutateAsync({ category: null, paused: false }))
            }
          >
            Tiếp tục tất cả
          </Button>
        </Flex>
      }
    >
      {error && <QueryError error={error} title="Không đọc được hàng đợi" />}
      <div className="queue-grid" aria-busy={isLoading}>
        {queues.map((q) => (
          <section className="queue-card" key={q.category}>
            <Flex justify="space-between" align="center" gap={8}>
              <Typography.Text strong>
                {CATEGORY_LABELS[q.category]}
              </Typography.Text>
              <Tag
                color={
                  q.paused ? "warning" : q.running ? "processing" : "default"
                }
              >
                {q.paused
                  ? q.running > 0
                    ? "Dừng sau lượt này"
                    : "Tạm dừng"
                  : q.running
                    ? "Đang chạy"
                    : "Sẵn sàng"}
              </Tag>
            </Flex>
            <MetricGrid
              compact
              items={[
                { label: "Đang chờ", value: q.pending },
                { label: "Đang chạy", value: q.running, tone: "accent" },
                {
                  label: "Lỗi",
                  value: q.failed,
                  tone: q.failed ? "danger" : "default",
                },
              ]}
            />
            <div className="queue-card-footer">
              <span>
                {q.completed.toLocaleString("vi-VN")} hoàn tất · {q.concurrency}{" "}
                luồng
              </span>
              <Button
                size="small"
                icon={q.paused ? <CaretRightOutlined /> : <PauseOutlined />}
                loading={setPaused.isPending}
                onClick={() =>
                  report(
                    setPaused.mutateAsync({
                      category: q.category,
                      paused: !q.paused,
                    }),
                  )
                }
              >
                {q.paused ? "Tiếp tục" : "Tạm dừng"}
              </Button>
            </div>
          </section>
        ))}
      </div>
    </Card>
  );
}

function JobsCard() {
  const [page, setPage] = useState(1);
  const [category, setCategory] = useState<JobCategory | null>(null);
  const [state, setState] = useState<JobState | null>(null);
  const jobs = useJobs({
    category,
    state,
    limit: PAGE_SIZE,
    offset: (page - 1) * PAGE_SIZE,
  });
  const overview = useJobsOverview();
  const cancel = useCancelJob();
  const retry = useRetryJob();
  const retryFailed = useRetryFailedJobs();
  const report = useReport();
  const active = (overview.data ?? []).filter((q) => q.active);
  const failed = active
    .filter((q) => category === null || q.category === category)
    .reduce((sum, q) => sum + q.failed, 0);

  return (
    <Card
      title="Danh sách job"
      extra={
        <Button
          icon={<RedoOutlined />}
          disabled={!failed}
          loading={retryFailed.isPending}
          onClick={() => report(retryFailed.mutateAsync(category))}
        >
          Thử lại job lỗi
        </Button>
      }
    >
      <Flex vertical gap={12}>
        <Flex gap={8}>
          <Select<JobCategory | "all">
            aria-label="Lọc hàng đợi"
            style={{ width: 200 }}
            value={category ?? "all"}
            onChange={(v) => {
              setCategory(v === "all" ? null : v);
              setPage(1);
            }}
            options={[
              { value: "all", label: "Tất cả hàng đợi" },
              ...active.map((q) => ({
                value: q.category,
                label: CATEGORY_LABELS[q.category],
              })),
            ]}
          />
          <Select<JobState | "all">
            aria-label="Lọc trạng thái job"
            style={{ width: 180 }}
            value={state ?? "all"}
            onChange={(v) => {
              setState(v === "all" ? null : v);
              setPage(1);
            }}
            options={[
              { value: "all", label: "Tất cả trạng thái" },
              ...Object.entries(STATE_LABELS).map(([value, label]) => ({
                value: value as JobState,
                label,
              })),
            ]}
          />
        </Flex>
        {jobs.error && (
          <QueryError error={jobs.error} title="Không đọc được danh sách job" />
        )}
        <Table<Job>
          rowKey="id"
          size="small"
          loading={jobs.isLoading}
          dataSource={jobs.data?.items ?? []}
          locale={{ emptyText: "Chưa có job" }}
          pagination={{
            current: page,
            pageSize: PAGE_SIZE,
            total: jobs.data?.total ?? 0,
            showSizeChanger: false,
            onChange: setPage,
          }}
          columns={[
            {
              title: "Tạo lúc",
              dataIndex: "createdAt",
              render: (v: number) => dayjs(v).format("DD/MM HH:mm:ss"),
            },
            {
              title: "Hàng đợi",
              dataIndex: "category",
              render: (c: JobCategory) => CATEGORY_LABELS[c],
            },
            { title: "Nội dung", dataIndex: "label", ellipsis: true },
            {
              title: "Trạng thái",
              render: (_, j) => (
                <Flex vertical align="flex-start">
                  <Tag color={STATE_COLORS[j.state]}>
                    {STATE_LABELS[j.state]}
                  </Tag>
                  {j.lastError && j.state !== "running" && (
                    <Typography.Text type="secondary">
                      {jobError(j.lastError)}
                    </Typography.Text>
                  )}
                  {j.state === "pending" && j.scheduledAt > Date.now() && (
                    <Typography.Text type="secondary">
                      Chạy lại lúc {dayjs(j.scheduledAt).format("HH:mm:ss")}
                    </Typography.Text>
                  )}
                </Flex>
              ),
            },
            {
              title: "Tiến độ",
              width: 160,
              render: (_, j) =>
                j.state === "running" || j.state === "pending" ? (
                  <ProgressPanel
                    title={
                      j.state === "running" ? "Đang xử lý" : "Chờ đến lượt"
                    }
                    active={j.state === "running"}
                    counter=""
                    {...(j.state === "running" && j.progress > 0
                      ? { done: j.progress, total: 100 }
                      : {})}
                  />
                ) : (
                  "—"
                ),
            },
            {
              title: "Lần thử",
              render: (_, j) => `${j.attempts}/${j.maxAttempts}`,
            },
            {
              title: "",
              align: "right",
              render: (_, j) => (
                <Flex gap={8} justify="flex-end">
                  {canRetry(j) && (
                    <Button
                      size="small"
                      icon={<RedoOutlined />}
                      onClick={() => report(retry.mutateAsync(j.id))}
                    >
                      Thử lại
                    </Button>
                  )}
                  {canCancel(j) && (
                    <Popconfirm
                      title="Hủy job này?"
                      okText="Hủy job"
                      cancelText="Giữ lại"
                      onConfirm={() => report(cancel.mutateAsync(j.id))}
                    >
                      <Button size="small" danger icon={<StopOutlined />}>
                        Hủy
                      </Button>
                    </Popconfirm>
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
