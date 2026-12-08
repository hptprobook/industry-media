import type { ReactNode } from "react";
import { Progress, Tag } from "antd";

export function ProgressPanel({
  title,
  done,
  total,
  active = false,
  paused = false,
  extra,
  detail,
  counter,
}: {
  title: string;
  done?: number;
  total?: number;
  active?: boolean;
  paused?: boolean | undefined;
  extra?: ReactNode;
  detail?: ReactNode;
  counter?: ReactNode;
}) {
  const measurable = total !== undefined && total > 0 && done !== undefined;
  const value = measurable
    ? Math.min(100, Math.max(0, Math.round((done / total) * 100)))
    : undefined;
  return (
    <section className="progress-panel" aria-label={title}>
      <div className="progress-heading">
        <span
          className={`status-dot ${paused ? "dot-warning" : active ? "dot-active" : "dot-idle"}`}
        />
        <strong>{title}</strong>
        <span className="progress-count">
          {counter ??
            (measurable
              ? `${done.toLocaleString("vi-VN")} / ${total.toLocaleString("vi-VN")}`
              : "")}
        </span>
        {paused ? (
          <Tag color="warning">Tạm dừng</Tag>
        ) : active ? (
          <Tag color="processing">Đang chạy</Tag>
        ) : null}
        {extra}
      </div>
      {measurable ? (
        <Progress
          percent={value ?? 0}
          size="small"
          status={active && !paused ? "active" : "normal"}
          showInfo
        />
      ) : (
        <div
          className={`progress-track${active && !paused ? " is-indeterminate" : ""}`}
          aria-label={active ? "Đang xử lý" : "Đang chờ"}
        />
      )}
      {detail && <div className="progress-detail">{detail}</div>}
    </section>
  );
}
