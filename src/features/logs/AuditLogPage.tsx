import { useState } from "react";
import { Button, Card, Flex, Table, Tag, Typography } from "antd";
import dayjs from "dayjs";
import { useAuditEvents } from "../../hooks/queries";
import { QueryError } from "../../components/QueryError";
import type { AuditEvent } from "../../types/api";
import { actionLabel } from "./actionLabels";

const PAGE_SIZE = 50;

export function AuditLogPage() {
  const [page, setPage] = useState(0);
  const { data, error, isFetching } = useAuditEvents(
    PAGE_SIZE,
    page * PAGE_SIZE,
  );
  const rows = data ?? [];

  return (
    <Flex vertical gap={16}>
      <Typography.Title level={3} style={{ margin: 0 }}>
        Nhật ký hoạt động
      </Typography.Title>
      {error && <QueryError error={error} title="Không đọc được nhật ký" />}
      <Card>
        <Table<AuditEvent>
          rowKey="id"
          size="small"
          loading={isFetching}
          dataSource={rows}
          pagination={false}
          expandable={{
            expandedRowRender: (row) => (
              <pre className="audit-detail selectable">{row.detail}</pre>
            ),
            rowExpandable: (row) => !!row.detail,
          }}
          columns={[
            {
              title: "Thời gian",
              dataIndex: "occurredAt",
              width: 180,
              render: (v: string) => dayjs(v).format("DD/MM/YYYY HH:mm:ss"),
            },
            {
              title: "Tác nhân",
              dataIndex: "actor",
              width: 110,
              render: (v: AuditEvent["actor"]) =>
                v === "user" ? (
                  <Tag color="blue">Người dùng</Tag>
                ) : (
                  <Tag>Hệ thống</Tag>
                ),
            },
            { title: "Hành động", dataIndex: "action", render: actionLabel },
            {
              title: "Đối tượng",
              dataIndex: "target",
              render: (v: string | null) => v ?? "—",
            },
          ]}
        />
        <Flex justify="flex-end" gap={8} style={{ marginTop: 12 }}>
          <Button disabled={page === 0} onClick={() => setPage((p) => p - 1)}>
            Trang trước
          </Button>
          <Button
            disabled={rows.length < PAGE_SIZE}
            onClick={() => setPage((p) => p + 1)}
          >
            Trang sau
          </Button>
        </Flex>
      </Card>
    </Flex>
  );
}
