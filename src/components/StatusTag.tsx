import { Tag } from "antd";
import { CheckCircleOutlined, CloseCircleOutlined, MinusCircleOutlined } from "@ant-design/icons";

export type Status = "ok" | "error" | "pending";

const MAP = {
  ok: { color: "success", icon: <CheckCircleOutlined /> },
  error: { color: "error", icon: <CloseCircleOutlined /> },
  pending: { color: "default", icon: <MinusCircleOutlined /> },
} as const;

export function StatusTag({ status, children }: { status: Status; children: React.ReactNode }) {
  const { color, icon } = MAP[status];
  return (
    <Tag color={color} icon={icon}>
      {children}
    </Tag>
  );
}
