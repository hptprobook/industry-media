import { useEffect, useState } from "react";
import { Button, Card, Flex, Input, Skeleton, Tag, Switch, Tooltip, Typography } from "antd";
import {
  SyncOutlined,
  CaretRightOutlined,
  PauseOutlined,
} from "@ant-design/icons";
import dayjs from "dayjs";
import { useQueryClient } from "@tanstack/react-query";
import { MetricGrid } from "../../components/MetricGrid";
import { Notify } from "../../components/Notify";
import { ProgressPanel } from "../../components/ProgressPanel";
import { QueryError } from "../../components/QueryError";
import {
  useArtworkAddOrder,
  useArtworkOverview,
  useArtworkSync,
  useConfig,
  useUpdateConfig,
  useJobsOverview,
  useSetQueuePaused,
  refreshAfterUpload,
} from "../../hooks/queries";
import { artworkError } from "./artworkLabels";

export function ArtworkSyncPanel() {
  const [code, setCode] = useState("");
  const { data, error, isLoading } = useArtworkOverview();
  const sync = useArtworkSync();
  const config = useConfig();
  const updateConfig = useUpdateConfig();
  const automation = data?.automation;
  const automatic = config.data?.autoUploadEnabled ?? false;
  const client = useQueryClient();
  const phase = automation?.phase;
  const finished = automation?.finishedOrders;
  useEffect(() => {
    if (phase === "uploading" || phase === "done") void refreshAfterUpload(client);
  }, [client, phase, finished]);
  const add = useArtworkAddOrder();
  const pause = useSetQueuePaused();
  const queue = useJobsOverview().data?.find(
    (q) => q.category === "artwork_index",
  );
  const c = data?.counts;
  const paused = !!queue?.paused && queue.running === 0;
  return (
    <Card className="artwork-overview">
      <div className="artwork-toolbar">
        <Flex gap={8} align="center" wrap>
          <Button
            type="primary"
            icon={<SyncOutlined />}
            loading={sync.isPending || (data?.syncing ?? false)}
            onClick={() => sync.mutate()}
          >
            Lấy đơn và so ảnh
          </Button>
          <div className={`artwork-auto-toggle${automatic ? " is-enabled" : ""}`}>
            <label htmlFor="media-auto-upload">
              Tự động upload{config.data?.aiEnabled && " (tạm dừng khi dùng AI)"}
            </label>
            <Switch
              id="media-auto-upload"
              aria-label="Tự động quét và upload theo đợt"
              checkedChildren="Bật"
              unCheckedChildren="Tắt"
              checked={automatic && !config.data?.aiEnabled}
              loading={updateConfig.isPending}
              disabled={!config.data || config.data.aiEnabled}
              onChange={(checked) => updateConfig.mutate({
                autoUploadEnabled: checked,
                ...(checked && { dryRun: false }),
              })}
            />
          </div>
          {data?.syncing && queue && (
            <Button
              icon={queue.paused ? <CaretRightOutlined /> : <PauseOutlined />}
              loading={pause.isPending}
              onClick={() =>
                pause.mutate({
                  category: "artwork_index",
                  paused: !queue.paused,
                })
              }
            >
              {queue.paused ? "Tiếp tục" : "Tạm dừng"}
            </Button>
          )}
          <Tag
            color={
              queue?.paused
                ? "warning"
                : data?.syncing
                  ? "processing"
                  : "success"
            }
          >
            {queue?.paused
              ? queue.running > 0
                ? "Dừng sau lượt này"
                : "Tạm dừng"
              : data?.syncing
                ? "Đang đồng bộ"
                : "Sẵn sàng"}
          </Tag>
        </Flex>
        <Input.Search
          aria-label="Mã đơn"
          placeholder="Tìm theo mã đơn"
          enterButton="Lấy đơn"
          value={code}
          loading={add.isPending}
          onChange={(e) => setCode(e.target.value)}
          onSearch={(value) =>
            value.trim() &&
            !add.isPending &&
            add.mutate(value.trim(), { onSuccess: () => setCode("") })
          }
        />
      </div>
      {automation?.phase && (
        <Flex className="artwork-automation-status" gap={6} align="center" wrap>
          <Tooltip title={automation.message}>
            <Tag color={automation.phase === "error" ? "error" : automatic ? "processing" : "default"}>
              {({ waiting: "Chờ tải", scanning: "Đang quét", assigning: "Đang gán",
                uploading: "Đang upload", done: "Xong đợt", error: "Có lỗi", stopped: "Đã dừng",
              } as Record<string, string>)[automation.phase] ?? "Chờ bắt đầu"}
            </Tag>
          </Tooltip>
          <Tag>Đơn {automation.finishedOrders}/{automation.plannedOrders}</Tag>
          <Tag>{automation.uploadedFiles} file đã upload</Tag>
          {automation.currentOrder && <Tag color="processing">{automation.currentOrder}</Tag>}
          {automation.failedOrders > 0 && <Tag color="error">{automation.failedOrders} đơn cần xem</Tag>}
          {automation.unmatchedFiles > 0 && <Tag>{automation.unmatchedFiles} file chưa khớp</Tag>}
          {automation.ambiguousFiles > 0 && <Tag color="warning">{automation.ambiguousFiles} file nhiều đơn</Tag>}
          {automation.phase === "error" && automation.message && <Typography.Text type="danger">{automation.message}</Typography.Text>}
        </Flex>
      )}
      {config.error && <QueryError error={config.error} title="Không đọc được cấu hình tự động" />}
      {updateConfig.error && <QueryError error={updateConfig.error} title="Không đổi được chế độ tự động" />}
      {isLoading && <Skeleton active paragraph={{ rows: 1 }} title={false} />}
      {error && (
        <QueryError error={error} title="Không đọc được số liệu artwork" />
      )}
      {sync.error && (
        <QueryError error={sync.error} title="Không xếp được việc đồng bộ" />
      )}
      {add.error && <QueryError error={add.error} title="Không lấy được đơn" />}
      {pause.error && (
        <QueryError
          error={pause.error}
          title="Không đổi được trạng thái hàng đợi"
        />
      )}
      {add.isSuccess && (
        <Notify
          type="success"
          title="Đã lấy đơn, đang so ảnh"
          eventKey={add.submittedAt}
        />
      )}
      {data && c && (
        <>
          <MetricGrid
            compact
            items={[
              {
                label: "Đơn chờ Media",
                value: c.orders,
                detail: c.ordersWithoutArtwork
                  ? `${c.ordersWithoutArtwork} chưa có artwork`
                  : undefined,
                tone: "accent",
              },
              { label: "Artwork sẵn sàng", value: c.picturesReady },
              { label: "Media đã chọn", value: c.confirmed, tone: "success" },
              {
                label: "Ảnh/video lỗi",
                value: c.mediaFailed,
                tone: c.mediaFailed ? "danger" : "default",
              },
            ]}
          />
          <div className="scan-progress-grid">
            <ProgressPanel
              title="Đọc chữ"
              done={c.mediaRead}
              total={c.mediaTotal}
              active={data.syncing && c.mediaRead < c.mediaTotal}
              paused={paused}
            />
            <ProgressPanel
              title="Phân tích XFeat"
              done={c.mediaReady + c.mediaFailed}
              total={c.mediaTotal}
              active={
                data.syncing && c.mediaReady + c.mediaFailed < c.mediaTotal
              }
              paused={paused}
            />
          </div>
          {data.syncing && c.mediaReady + c.mediaFailed >= c.mediaTotal && (
            <ProgressPanel
              title="Đồng bộ và đối chiếu chi tiết"
              active
              paused={paused}
            />
          )}
          <div className="resource-footer">
            Cập nhật{" "}
            <time>
              {c.lastSyncedAt
                ? dayjs(c.lastSyncedAt).format("DD/MM HH:mm")
                : "—"}
            </time>
          </div>
          {!data.ffmpegFound && (
            <Notify
              type="warning"
              title="Chưa có FFmpeg"
              description="Chưa xử lý được video."
            />
          )}
          {!data.modelInstalled && (
            <Notify type="warning" title="Chưa có model so ảnh" />
          )}
          {!data.syncing && data.syncError && (
            <Notify
              type="error"
              title="Đồng bộ artwork thất bại"
              description={artworkError(data.syncError)}
            />
          )}
          {data.errors.length > 0 && (
            <Notify
              type="warning"
              title="Có artwork chưa xử lý được"
              description={data.errors
                .map(([e, n]) => `${artworkError(e)} (${n})`)
                .join(" · ")}
            />
          )}
        </>
      )}
    </Card>
  );
}
