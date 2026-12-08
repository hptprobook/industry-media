import type { ReactNode } from "react";

export interface Metric {
  label: string;
  value: ReactNode;
  detail?: ReactNode;
  tone?: "default" | "accent" | "success" | "warning" | "danger";
}

export function MetricGrid({
  items,
  compact = false,
}: {
  items: Metric[];
  compact?: boolean;
}) {
  return (
    <div className={`metric-grid${compact ? " metric-grid-compact" : ""}`}>
      {items.map(({ label, value, detail, tone = "default" }) => (
        <div className={`metric metric-${tone}`} key={label}>
          <span className="metric-label">{label}</span>
          <strong className="metric-value">
            {typeof value === "number" ? value.toLocaleString("vi-VN") : value}
          </strong>
          {detail !== undefined && (
            <span className="metric-detail">{detail}</span>
          )}
        </div>
      ))}
    </div>
  );
}
