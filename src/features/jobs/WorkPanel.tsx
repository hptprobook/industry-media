import { App, Button, Empty, Flex, Popconfirm, Skeleton, Tag } from "antd";
import {
  CaretRightOutlined,
  PauseOutlined,
  StopOutlined,
} from "@ant-design/icons";
import { ProgressPanel } from "../../components/ProgressPanel";
import { QueryError } from "../../components/QueryError";
import {
  useCancelJob,
  useJobs,
  useJobsOverview,
  useSetQueuePaused,
} from "../../hooks/queries";
import { toBackendError } from "../../services/backend";
import { CATEGORY_LABELS } from "./jobLabels";

/** Bounded live work list. No invented percentage for queued work or startup. */
export function WorkPanel() {
  const running = useJobs({
    category: null,
    state: "running",
    limit: 6,
    offset: 0,
  });
  const waiting = useJobs({
    category: null,
    state: "pending",
    limit: 4,
    offset: 0,
  });
  const queues = useJobsOverview();
  const pause = useSetQueuePaused();
  const cancel = useCancelJob();
  const { message } = App.useApp();
  const report = (work: Promise<unknown>) =>
    void work.catch(
      (error) => void message.error(toBackendError(error).message),
    );
  const jobs = [...(running.data?.items ?? []), ...(waiting.data?.items ?? [])];
  return (
    <div className="work-list">
      {running.error && (
        <QueryError error={running.error} title="Không đọc được tác vụ" />
      )}
      {waiting.error && (
        <QueryError error={waiting.error} title="Không đọc được tác vụ chờ" />
      )}
      {running.isLoading && <Skeleton active paragraph={{ rows: 2 }} />}
      {!running.isLoading && jobs.length === 0 && (
        <Empty
          image={Empty.PRESENTED_IMAGE_SIMPLE}
          description="Không có tác vụ đang chờ"
        />
      )}
      {jobs.map((job) => {
        const queue = queues.data?.find((q) => q.category === job.category);
        const active = job.state === "running";
        return (
          <ProgressPanel
            key={job.id}
            title={job.label}
            active={active}
            counter=""
            paused={!active && queue?.paused}
            {...(active && job.progress > 0
              ? { done: job.progress, total: 100 }
              : {})}
            detail={
              <Flex justify="space-between" align="center" gap={8} wrap>
                <span>
                  {CATEGORY_LABELS[job.category]} ·{" "}
                  {active
                    ? job.progress > 0
                      ? job.category === "artwork_index"
                        ? "Tiến độ bước hiện tại"
                        : "Đang xử lý"
                      : "Đang khởi động"
                    : queue?.paused
                      ? "Chờ tiếp tục"
                      : "Chờ đến lượt"}
                </span>
                <Flex gap={4}>
                  {queue && (
                    <Button
                      type="text"
                      size="small"
                      loading={pause.isPending}
                      icon={
                        queue.paused ? (
                          <CaretRightOutlined />
                        ) : (
                          <PauseOutlined />
                        )
                      }
                      onClick={() =>
                        report(
                          pause.mutateAsync({
                            category: job.category,
                            paused: !queue.paused,
                          }),
                        )
                      }
                    >
                      {queue.paused ? "Tiếp tục" : "Tạm dừng"}
                    </Button>
                  )}
                  <Popconfirm
                    title="Hủy tác vụ này?"
                    okText="Hủy tác vụ"
                    cancelText="Giữ lại"
                    onConfirm={() => report(cancel.mutateAsync(job.id))}
                  >
                    <Button
                      type="text"
                      danger
                      size="small"
                      icon={<StopOutlined />}
                      loading={cancel.isPending}
                    >
                      Hủy
                    </Button>
                  </Popconfirm>
                </Flex>
              </Flex>
            }
            extra={!active && <Tag>Đang chờ</Tag>}
          />
        );
      })}
      {(running.data?.total ?? 0) + (waiting.data?.total ?? 0) >
        jobs.length && (
        <div className="muted">
          Còn{" "}
          {(running.data?.total ?? 0) +
            (waiting.data?.total ?? 0) -
            jobs.length}{" "}
          tác vụ trong Hàng đợi
        </div>
      )}
    </div>
  );
}
