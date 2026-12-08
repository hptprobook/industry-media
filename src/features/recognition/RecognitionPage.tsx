import { MetricGrid } from "../../components/MetricGrid";
import { ProgressPanel } from "../../components/ProgressPanel";
import { useState } from "react";
import {
  Button,
  Card,
  Flex,
  Image,
  Modal,
  Select,
  Spin,
  Table,
  Tag,
  Typography,
} from "antd";
import { EyeOutlined } from "@ant-design/icons";
import dayjs from "dayjs";
import { QueryError } from "../../components/QueryError";
import {
  useEvidence,
  useRecognitionOverview,
  useScans,
} from "../../hooks/queries";
import type { ScanFilter, ScanRow } from "../../types/api";
import { FILTER_LABELS, KIND_LABELS, SCAN_ERRORS } from "./scanLabels";

const PAGE_SIZE = 20;

export function RecognitionPage() {
  return (
    <Flex vertical gap={16}>
      <Typography.Title level={3} style={{ margin: 0 }}>
        Nhận diện
      </Typography.Title>

      <OverviewCard />
      <ScansCard />
    </Flex>
  );
}

function OverviewCard() {
  const { data, error, isLoading } = useRecognitionOverview();
  return (
    <Card loading={isLoading}>
      {error && (
        <QueryError error={error} title="Không đọc được số liệu nhận diện" />
      )}
      {data && (
        <Flex vertical gap={16}>
          <MetricGrid
            compact
            items={[
              { label: "Chờ quét", value: data.waiting, tone: "accent" },
              { label: "Đã quét", value: data.scanned },
              { label: "Có barcode", value: data.withBarcode, tone: "success" },
              {
                label: "Cần kiểm tra",
                value: data.multiple + data.failed,
                tone: data.multiple + data.failed ? "warning" : "default",
              },
            ]}
          />
          <ProgressPanel
            title="Quét barcode"
            done={data.scanned}
            total={data.scanned + data.waiting}
            active={data.waiting > 0}
            detail={
              data.averageMs === null
                ? undefined
                : `Trung bình ${data.averageMs} ms · lâu nhất ${data.maxMs} ms`
            }
          />
        </Flex>
      )}
    </Card>
  );
}

function Codes({ row }: { row: ScanRow }) {
  if (row.status !== "completed") {
    return (
      <Typography.Text type="danger">
        {SCAN_ERRORS[row.errorCode ?? ""] ?? row.errorCode}
      </Typography.Text>
    );
  }
  return (
    <Flex vertical gap={4} align="flex-start">
      {row.barcodes.length === 0 && (
        <Typography.Text type="secondary">Không thấy barcode</Typography.Text>
      )}
      {row.barcodes.map((code) => (
        <Flex
          key={`${code.format}:${code.rawValue}`}
          gap={8}
          align="center"
          wrap
        >
          <Typography.Text code copyable>
            {code.rawValue}
          </Typography.Text>
          <Tag>{code.format}</Tag>
          <Tag
            color={
              code.kind === "sub_barcode" || code.kind === "order_code"
                ? "blue"
                : "default"
            }
          >
            {KIND_LABELS[code.kind]}
          </Tag>
        </Flex>
      ))}
      {row.barcodeCount > 1 && (
        <Tag color="warning">Nhiều mã khác nhau — cần kiểm tra</Tag>
      )}
      {row.incomplete && (
        <Tag color="warning">Chưa quét hết — có thể sót mã</Tag>
      )}
    </Flex>
  );
}

function ScansCard() {
  const [filter, setFilter] = useState<ScanFilter>("all");
  const [page, setPage] = useState(1);
  const [viewing, setViewing] = useState<ScanRow | null>(null);
  const scans = useScans({
    filter,
    limit: PAGE_SIZE,
    offset: (page - 1) * PAGE_SIZE,
  });

  return (
    <Card title="Kết quả quét ảnh">
      <Flex vertical gap={12}>
        <Select<ScanFilter>
          aria-label="Lọc kết quả"
          style={{ width: 220 }}
          value={filter}
          onChange={(v) => {
            setFilter(v);
            setPage(1);
          }}
          options={Object.entries(FILTER_LABELS).map(([value, label]) => ({
            value: value as ScanFilter,
            label,
          }))}
        />
        {scans.error && (
          <QueryError error={scans.error} title="Không đọc được kết quả quét" />
        )}
        <Table<ScanRow>
          rowKey="mediaId"
          size="small"
          loading={scans.isLoading}
          dataSource={scans.data?.items ?? []}
          locale={{ emptyText: "Chưa có kết quả" }}
          pagination={{
            current: page,
            pageSize: PAGE_SIZE,
            total: scans.data?.total ?? 0,
            showSizeChanger: false,
            onChange: setPage,
          }}
          columns={[
            {
              title: "Ngày gửi",
              dataIndex: "messageDate",
              render: (v: string) => dayjs(v).format("DD/MM HH:mm"),
            },
            {
              title: "Chat",
              render: (_, row) => `${row.chatTitle} · tin ${row.messageId}`,
            },
            { title: "Barcode", render: (_, row) => <Codes row={row} /> },
            {
              title: "Thời gian",
              render: (_, row) =>
                row.elapsedMs === null ? "—" : `${row.elapsedMs} ms`,
            },
            {
              title: "",
              align: "right",
              render: (_, row) =>
                row.hasEvidence && (
                  <Button
                    size="small"
                    icon={<EyeOutlined />}
                    onClick={() => setViewing(row)}
                  >
                    Bằng chứng
                  </Button>
                ),
            },
          ]}
        />
      </Flex>
      <EvidenceModal row={viewing} onClose={() => setViewing(null)} />
    </Card>
  );
}

function EvidenceModal({
  row,
  onClose,
}: {
  row: ScanRow | null;
  onClose: () => void;
}) {
  const evidence = useEvidence(row?.mediaId ?? null);
  return (
    <Modal
      title="Ảnh bằng chứng"
      open={row !== null}
      onCancel={onClose}
      footer={null}
      width={900}
      destroyOnHidden
    >
      {row && (
        <Flex vertical gap={12}>
          {evidence.error && (
            <QueryError error={evidence.error} title="Không mở được ảnh" />
          )}
          {evidence.isLoading && <Spin />}
          {evidence.data && (
            <Image
              src={evidence.data}
              alt="Ảnh có khung đánh dấu barcode"
              preview={false}
            />
          )}
          <Codes row={row} />
          <Typography.Text type="secondary">
            Bộ đọc: {row.engineVersion}
          </Typography.Text>
        </Flex>
      )}
    </Modal>
  );
}
