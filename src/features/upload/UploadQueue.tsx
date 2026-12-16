import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { Button, Card, Flex, Tag, Typography } from "antd";
import { useQueryClient } from "@tanstack/react-query";
import { refreshAfterUpload } from "../../hooks/queries";
import { backend, toBackendError } from "../../services/backend";
import type { UploadOutcome } from "../../types/api";
import { OrderUploadModal } from "./OrderUploadModal";
import { replaced } from "./replaced";

type JobState =
  | "waiting"
  | "checking"
  | "uploading"
  | "cancelling"
  | "cancelled"
  | "done"
  | "warning"
  | "review"
  | "error";

export interface UploadJob {
  id: number;
  pwOrderId: string;
  mediaIds: string[];
  state: JobState;
  message?: string;
}

const STATES: Record<JobState, { label: string; color: string }> = {
  waiting: { label: "Đang chờ", color: "default" },
  checking: { label: "Đang kiểm tra", color: "processing" },
  uploading: { label: "Đang upload", color: "processing" },
  cancelling: { label: "Đang huỷ", color: "warning" },
  cancelled: { label: "Đã huỷ", color: "default" },
  done: { label: "Xong", color: "success" },
  warning: { label: "Xong, cần xem", color: "warning" },
  review: { label: "Chưa gửi", color: "warning" },
  error: { label: "Lỗi", color: "error" },
};

const ACTIVE: JobState[] = ["waiting", "checking", "uploading", "cancelling"];
const CANCELLABLE: JobState[] = ["waiting", "checking", "uploading"];

interface Queue {
  /** The order's job that has not finished yet. */
  active: (pwOrderId: string) => UploadJob | undefined;
  add: (pwOrderId: string, mediaIds: string[]) => void;
}

const Context = createContext<Queue | null>(null);

export function useUploadQueue() {
  const queue = useContext(Context);
  if (!queue) throw new Error("UploadQueueProvider is missing");
  return queue;
}

/**
 * Uploads orders one after another in the background, whichever page is shown. A file that needs a
 * human look stops its order before anything is sent, and nothing is retried by itself. Any order
 * can be cancelled until Industry has all its files. The queue lives only as long as the window.
 */
export function UploadQueueProvider({ children }: { children: ReactNode }) {
  const client = useQueryClient();
  const [jobs, setJobs] = useState<UploadJob[]>([]);
  const [viewing, setViewing] = useState<string | null>(null);
  // The list the worker reads; state is only its copy for drawing.
  const list = useRef<UploadJob[]>([]);
  const working = useRef(false);
  const nextId = useRef(0);

  const save = useCallback((next: UploadJob[]) => {
    list.current = next;
    setJobs(next);
  }, []);

  const work = useCallback(async () => {
    if (working.current) return;
    working.current = true;
    for (;;) {
      const job = list.current.find((j) => j.state === "waiting");
      if (!job) break;
      const set = (state: JobState, message?: string) =>
        save(
          list.current.map((j) =>
            j.id === job.id
              ? { ...j, state, ...(message !== undefined && { message }) }
              : j,
          ),
        );
      const current = () => list.current.find((j) => j.id === job.id)?.state;
      try {
        set("checking");
        const order = (await backend.uploadCheck(job.pwOrderId)).orders[0];
        if (current() !== "checking") continue;
        if (!order) {
          set("review", "Đơn không còn file chờ upload.");
          continue;
        }
        const held = order.files.filter(
          (f) =>
            job.mediaIds.includes(f.mediaId) &&
            (f.verdict === "review" || f.verdict === "blocked"),
        );
        if (order.problem || held.length > 0) {
          set(
            "review",
            order.problem ??
              `${held.length} file cần xem lại: ${[...new Set(held.flatMap((f) => f.reasons))].join("; ")}`,
          );
          continue;
        }
        set("uploading");
        const outcome = await backend.uploadOrder(job.pwOrderId, job.mediaIds);
        if (current() === "cancelling" && outcome.failed.length > 0) {
          set("cancelled", `Industry đã nhận ${outcome.uploaded.length} file, phần còn lại đã huỷ.`);
        } else {
          set(...result(outcome));
        }
      } catch (error) {
        if (current() === "cancelling") set("cancelled", "");
        else if (current() !== "cancelled") set("error", toBackendError(error).message);
      }
      // Not awaited: the next order must not wait for the pages to be redrawn.
      void refreshAfterUpload(client);
    }
    working.current = false;
  }, [client, save]);

  const queue = useMemo<Queue>(() => {
    const active = (pwOrderId: string) =>
      jobs.find((j) => j.pwOrderId === pwOrderId && ACTIVE.includes(j.state));
    return {
      active,
      add: (pwOrderId, mediaIds) => {
        const queued = list.current.some(
          (j) => j.pwOrderId === pwOrderId && ACTIVE.includes(j.state),
        );
        if (queued || mediaIds.length === 0) return;
        save([
          ...list.current.filter((j) => j.pwOrderId !== pwOrderId),
          { id: ++nextId.current, pwOrderId, mediaIds, state: "waiting" },
        ]);
        void work();
      },
    };
  }, [jobs, save, work]);

  const drop = (id: number) => save(list.current.filter((j) => j.id !== id));

  const change = (id: number, patch: Partial<UploadJob>) =>
    save(list.current.map((j) => (j.id === id ? { ...j, ...patch } : j)));

  // The backend is told too, so that automatic does not send what was just cancelled.
  const cancel = (job: UploadJob) => {
    change(job.id, { state: job.state === "uploading" ? "cancelling" : "cancelled" });
    backend.uploadCancel(job.pwOrderId).catch((error: unknown) =>
      change(job.id, { state: "error", message: `Chưa huỷ được: ${toBackendError(error).message}` }),
    );
  };

  return (
    <Context.Provider value={queue}>
      {children}
      {jobs.length > 0 && (
        <UploadQueuePanel
          jobs={jobs}
          onCancel={cancel}
          onClear={() =>
            save(list.current.filter((j) => ACTIVE.includes(j.state)))
          }
          onView={(job) => {
            drop(job.id);
            setViewing(job.pwOrderId);
          }}
        />
      )}
      {viewing && (
        <OrderUploadModal
          pwOrderId={viewing}
          onClose={() => setViewing(null)}
        />
      )}
    </Context.Provider>
  );
}

function result(outcome: UploadOutcome): [JobState, string] {
  const [state, message] = sentResult(outcome);
  return [state, [replaced(outcome), message].filter(Boolean).join(" ")];
}

function sentResult(outcome: UploadOutcome): [JobState, string] {
  const sent = `Industry đã nhận ${outcome.uploaded.length} file.`;
  if (outcome.failed.length > 0) {
    const reasons = [...new Set(outcome.failed.map((f) => f.reason))];
    return ["error", `${sent} ${reasons.join("; ")}`];
  }
  const { approval } = outcome;
  if (!approval) {
    return outcome.uploaded.length > 0
      ? ["done", sent]
      : ["review", "Không có file nào được gửi."];
  }
  const notes = approval.like?.notes ?? [];
  const liked = approval.like?.liked
    ? ` Đã 👍 ${approval.like.liked} bài.`
    : "";
  const status = {
    confirmed: " Đã sang Pending Approval.",
    statusSkipped:
      " Đơn còn sản phẩm chưa hoàn thiện nên chưa sang Pending Approval.",
    failed: ` Chưa xác nhận được Pending Approval${approval.reason ? `: ${approval.reason}` : ""}.`,
  }[approval.state];
  const state =
    approval.state === "failed" || notes.length > 0 ? "warning" : "done";
  return [state, [sent + status + liked, ...notes].join(" ")];
}

function UploadQueuePanel({
  jobs,
  onCancel,
  onClear,
  onView,
}: {
  jobs: UploadJob[];
  onCancel: (job: UploadJob) => void;
  onClear: () => void;
  onView: (job: UploadJob) => void;
}) {
  const [folded, setFolded] = useState(false);
  const left = jobs.filter((j) => ACTIVE.includes(j.state)).length;
  const attention = jobs.filter(
    (j) => !ACTIVE.includes(j.state) && j.state !== "done" && j.state !== "cancelled",
  ).length;
  return (
    <Card
      size="small"
      className="upload-queue"
      role="region"
      aria-label="Hàng đợi upload"
      title={
        <Flex gap={8} align="center">
          <Typography.Text strong>Hàng đợi upload</Typography.Text>
          {left > 0 && <Tag color="processing">{left} đang chờ</Tag>}
          {attention > 0 && <Tag color="warning">{attention} cần xem</Tag>}
        </Flex>
      }
      extra={
        <Flex gap={4}>
          {jobs.length > left && (
            <Button type="link" size="small" onClick={onClear}>
              Clear done
            </Button>
          )}
          <Button type="link" size="small" onClick={() => setFolded(!folded)}>
            {folded ? "Mở" : "Thu"}
          </Button>
        </Flex>
      }
      styles={{ body: { display: folded ? "none" : undefined } }}
    >
      {jobs.map((job) => (
        <Flex key={job.id} vertical gap={4} className="upload-queue-job">
          <Flex gap={8} align="center" justify="space-between">
            <Flex gap={8} align="center">
              <Typography.Text code>{job.pwOrderId}</Typography.Text>
              <Tag color={STATES[job.state].color}>
                {STATES[job.state].label}
              </Tag>
            </Flex>
            <Flex gap={4}>
              {CANCELLABLE.includes(job.state) && (
                <Button size="small" danger onClick={() => onCancel(job)}>
                  Cancel
                </Button>
              )}
              {!ACTIVE.includes(job.state) && job.state !== "done" && (
                <Button size="small" onClick={() => onView(job)}>
                  View
                </Button>
              )}
            </Flex>
          </Flex>
          {job.message && (
            <Typography.Text type="secondary">{job.message}</Typography.Text>
          )}
        </Flex>
      ))}
    </Card>
  );
}
