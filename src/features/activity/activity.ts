import dayjs from "dayjs";
import type { PageKey } from "../../app/navigation";
import type {
  AppConfig,
  ArtworkOverview,
  Job,
  MonitorStatus,
  QueueSummary,
} from "../../types/api";
import { artworkError } from "../artwork/artworkLabels";
import { CATEGORY_LABELS, jobError } from "../jobs/jobLabels";
import { mediaError } from "../telegram/mediaLabels";

export type LaneState = "running" | "waiting" | "idle" | "warning" | "error";

/** One line of work the app does on its own, in words a user can act on. */
export interface Lane {
  key: string;
  title: string;
  state: LaneState;
  headline: string;
  detail?: string;
  /** Percentage of the current step, when the backend measures it. */
  percent?: number;
  page: PageKey;
}

export interface ActivityInput {
  monitor?: MonitorStatus | undefined;
  artwork?: ArtworkOverview | undefined;
  config?: AppConfig | undefined;
  queues?: QueueSummary[] | undefined;
  running?: Job[] | undefined;
  /** The latest failed jobs, to say what went wrong. */
  failed?: Job[] | undefined;
}

const PHASES: Record<string, string> = {
  waiting: "Chờ tải xong media",
  scanning: "Đang quét, đủ 5 đơn là upload",
  assigning: "Đang gán file vào đơn",
  uploading: "Đang upload",
  done: "Xong đợt gần nhất",
  error: "Có lỗi",
  stopped: "Đã dừng",
};

const count = (n: number) => n.toLocaleString("vi-VN");
const time = (at: string | null | undefined) =>
  at ? dayjs(at).format("HH:mm DD/MM") : null;

function telegramLane(monitor: MonitorStatus | undefined): Lane {
  const lane = { key: "telegram", title: "Telegram", page: "telegram" as const };
  if (!monitor) return { ...lane, state: "idle", headline: "Đang đọc trạng thái…" };
  const { counts } = monitor;
  const groups = monitor.chats.length;
  const backfill = monitor.chats.reduce((n, c) => n + c.backfillRemaining, 0);
  const failed = counts.failed > 0 ? `${count(counts.failed)} file tải lỗi` : undefined;
  if (monitor.quotaExceeded)
    return { ...lane, state: "error", headline: "Hết dung lượng lưu, đã ngừng tải", detail: "Dọn bớt media hoặc tăng hạn mức trong Cài đặt" };
  if (monitor.pausedSeconds > 0)
    return { ...lane, state: "warning", headline: `Telegram giới hạn tốc độ, chờ ${monitor.pausedSeconds} giây`, ...(failed ? { detail: failed } : {}) };
  if (!monitor.connected)
    return { ...lane, state: groups ? "error" : "idle", headline: groups ? "Mất kết nối Telegram" : "Chưa theo dõi group nào",
      detail: mediaError(monitor.lastErrorCode) ?? "Mở trang Telegram để kiểm tra" };
  if (counts.downloading > 0 || counts.pending > 0)
    return { ...lane, state: "running",
      headline: `Đang tải ${count(counts.downloading)} file, ${count(counts.pending)} file chờ`,
      detail: failed ?? `Đang nghe ${groups} group` };
  if (backfill > 0)
    return { ...lane, state: "running", headline: `Đang lấy lịch sử, còn ${count(backfill)} tin`, ...(failed ? { detail: failed } : {}) };
  return { ...lane, state: failed ? "warning" : "idle",
    headline: groups ? `Đang nghe ${groups} group, chưa có file mới` : "Chưa theo dõi group nào",
    ...(failed ? { detail: failed } : {}) };
}

function mediaLane(input: ActivityInput): Lane {
  const lane = { key: "media", title: "Quét Media & AI", page: "artwork" as const };
  const { artwork, queues, running } = input;
  const job = running?.find((j) => j.category === "artwork_index");
  const counts = artwork?.counts;
  const summary = counts
    ? `${count(counts.orders)} đơn chờ · AI đã xem ${count(counts.mediaReady)}/${count(counts.mediaTotal)} ảnh/video`
    : undefined;
  const withSummary = summary ? { detail: summary } : {};
  if (job)
    return { ...lane, state: "running", headline: job.step ?? "Đang khởi động",
      ...(job.step && job.progress > 0 ? { percent: job.progress } : {}), ...withSummary };
  if (artwork?.syncError)
    return { ...lane, state: "error", headline: artworkError(artwork.syncError), ...withSummary };
  const queue = queues?.find((q) => q.category === "artwork_index");
  if (queue?.paused) return { ...lane, state: "warning", headline: "Đang tạm dừng", ...withSummary };
  if ((queue?.pending ?? 0) > 0 || artwork?.syncing)
    return { ...lane, state: "waiting", headline: "Chờ đến lượt quét", ...withSummary };
  if (input.config?.aiEnabled && artwork?.aiWaiting)
    return { ...lane, state: "waiting",
      headline: `Gom ${count(artwork.aiWaiting.pictures)} ảnh trước khi hỏi AI (từ ${dayjs(artwork.aiWaiting.since).format("HH:mm")})`,
      ...withSummary };
  const last = time(counts?.lastSyncedAt);
  return { ...lane, state: "idle", headline: last ? `Nghỉ · cập nhật đơn lúc ${last}` : "Chưa quét lần nào", ...withSummary };
}

function uploadLane(input: ActivityInput): Lane {
  const lane = { key: "upload", title: "Tự động upload", page: "artwork" as const };
  const automation = input.artwork?.automation;
  if (!input.config?.autoUploadEnabled)
    return { ...lane, state: "idle", headline: "Đang tắt", detail: "Bật ở trang Media để app tự gán và upload" };
  if (!automation?.phase) return { ...lane, state: "waiting", headline: "Chờ lượt quét đầu tiên" };
  const label = PHASES[automation.phase] ?? "Chờ bắt đầu";
  const order = automation.currentOrder ? ` · đơn ${automation.currentOrder}` : "";
  const parts = [
    `Xong ${automation.finishedOrders}/${automation.plannedOrders} đơn`,
    `${automation.uploadedFiles} file đã upload`,
    automation.failedOrders ? `${automation.failedOrders} đơn lỗi` : "",
    automation.unmatchedFiles ? `${automation.unmatchedFiles} file chưa khớp` : "",
    automation.ambiguousFiles ? `${automation.ambiguousFiles} file khớp nhiều đơn` : "",
  ].filter(Boolean);
  const active = ["scanning", "assigning", "uploading"].includes(automation.phase);
  return { ...lane,
    state: automation.phase === "error" ? "error" : active ? "running" : automation.phase === "waiting" ? "waiting" : "idle",
    headline: `${label}${order}`,
    detail: automation.phase === "error" && automation.message ? automation.message : parts.join(" · ") };
}

/** Queues that are not summed up by another lane: packaging, cleanup, image and video work. */
function otherLane(input: ActivityInput): Lane | null {
  const others = (input.queues ?? []).filter(
    (q) => !["artwork_index", "download", "telegram_sync"].includes(q.category) && q.running + q.pending > 0,
  );
  if (others.length === 0) return null;
  const job = input.running?.find((j) => others.some((q) => q.category === j.category));
  return {
    key: "other",
    title: "Việc khác",
    state: others.some((q) => q.running > 0) ? "running" : "waiting",
    headline: job ? `${CATEGORY_LABELS[job.category]}: ${job.step ?? job.label}` : "Chờ đến lượt",
    ...(job?.step && job.progress > 0 ? { percent: job.progress } : {}),
    detail: others.map((q) => `${CATEGORY_LABELS[q.category]} ${q.running} chạy, ${q.pending} chờ`).join(" · "),
    page: "jobs",
  };
}

const RECENT_MS = 60 * 60 * 1000;

function failedLane(queues: QueueSummary[] | undefined, jobs: Job[] | undefined): Lane | null {
  const failed = (queues ?? []).filter((q) => q.failed > 0);
  if (failed.length === 0) return null;
  const latest = jobs?.[0];
  // An old failure stays listed until someone retries or cancels it, but it is no emergency.
  const recent = latest ? Date.now() - latest.updatedAt < RECENT_MS : true;
  return {
    key: "failed",
    title: "Tác vụ lỗi",
    state: recent ? "error" : "warning",
    headline: `${count(failed.reduce((n, q) => n + q.failed, 0))} tác vụ lỗi cần xem`,
    detail: latest
      ? `Gần nhất: ${latest.label} — ${latest.lastError ? jobError(latest.lastError) : "không rõ lỗi"} (${dayjs(latest.updatedAt).format("HH:mm DD/MM")})`
      : failed.map((q) => `${CATEGORY_LABELS[q.category]}: ${q.failed}`).join(" · "),
    page: "jobs",
  };
}

export function activityLanes(input: ActivityInput): Lane[] {
  return [
    telegramLane(input.monitor),
    mediaLane(input),
    uploadLane(input),
    otherLane(input),
    failedLane(input.queues, input.failed),
  ].filter((lane): lane is Lane => lane !== null);
}

const RANK: Record<LaneState, number> = { running: 0, error: 1, warning: 2, waiting: 3, idle: 4 };

/** The single line for the top bar: what matters most right now. */
export function headline(lanes: Lane[]): Lane | null {
  // Telegram is listed first on the page, but the Media work is what people wait for.
  const order = (lane: Lane) => RANK[lane.state] * 10 + (lane.key === "telegram" ? 5 : 0);
  const sorted = [...lanes].sort((a, b) => order(a) - order(b));
  const top = sorted[0];
  return top && top.state !== "idle" ? top : null;
}
