import { useEffect, useState } from "react";
import { App, Button, Card, Flex, Input, Skeleton, Tag, Switch, Tooltip, Typography } from "antd";
import {
  SyncOutlined,
  CaretRightOutlined,
  PauseOutlined,
  DeleteOutlined,
  ReloadOutlined,
} from "@ant-design/icons";
import dayjs from "dayjs";
import { useQueryClient } from "@tanstack/react-query";
import { MetricGrid } from "../../components/MetricGrid";
import { Notify } from "../../components/Notify";
import { ProgressPanel } from "../../components/ProgressPanel";
import { QueryError } from "../../components/QueryError";
import {
  useArtworkAddOrder,
  useArtworkAskAiNow,
  useArtworkClean,
  useArtworkRescan,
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
  const askNow = useArtworkAskAiNow();
  const waiting = config.data?.aiEnabled ? data?.aiWaiting : null;
  const pause = useSetQueuePaused();
  const clean = useArtworkClean();
  const rescan = useArtworkRescan();
  const { modal, message } = App.useApp();
  const failed = (e: unknown) =>
    void message.error((e as { message?: string }).message ?? String(e), 8);
  const confirmClean = () =>
    modal.confirm({
      title: "Dọn rác?",
      content:
        "Xoá câu trả lời AI của model cũ, của ảnh không còn, và ảnh tạm thừa. Đơn, file đã chọn và file đã upload giữ nguyên. Nếu đang quét, việc dọn chờ quét xong.",
      okText: "Dọn",
      cancelText: "Huỷ",
      onOk: () =>
        clean.mutate(undefined, {
          onSuccess: (r) =>
            void message.success(`Đã dọn ${r.answers} dữ liệu cũ và ${r.files} ảnh tạm`, 8),
          onError: failed,
        }),
    });
  const confirmRescan = () =>
    modal.confirm({
      title: "Quét lại toàn bộ artwork?",
      content:
        "Tải lại artwork, đọc lại và so lại mọi file chưa có đơn. Tốn request AI như quét lần đầu. Nếu đang quét, việc này chờ quét xong.",
      okText: "Quét lại",
      cancelText: "Huỷ",
      onOk: () =>
        rescan.mutate(undefined, {
          onSuccess: () => void message.success("Đã xếp lượt quét lại artwork", 8),
          onError: failed,
        }),
    });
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
              Tự động upload{config.data && !config.data.aiEnabled && " (cần bật AI)"}
            </label>
            <Switch
              id="media-auto-upload"
              aria-label="Tự động quét và upload theo đợt"
              checkedChildren="Bật"
              unCheckedChildren="Tắt"
              checked={automatic}
              loading={updateConfig.isPending}
              // Turning it off stays possible without AI.
              disabled={!config.data || (!config.data.aiEnabled && !automatic)}
              onChange={(checked) => updateConfig.mutate({
                autoUploadEnabled: checked,
                ...(checked && { dryRun: false }),
              })}
            />
          </div>
          <Button icon={<ReloadOutlined />} loading={rescan.isPending} onClick={confirmRescan}>
            Quét lại artwork
          </Button>
          <Button icon={<DeleteOutlined />} loading={clean.isPending} onClick={confirmClean}>
            Dọn rác
          </Button>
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
      {waiting && !data?.syncing && (
        <Flex className="artwork-automation-status" gap={8} align="center" wrap>
          <Typography.Text>
            {waiting.pictures} ảnh đang chờ gom cho AI (đủ 30 ảnh hoặc sau 5 phút sẽ hỏi)
          </Typography.Text>
          <Button size="small" loading={askNow.isPending} onClick={() => askNow.mutate()}>
            Hỏi AI ngay
          </Button>
        </Flex>
      )}
      {askNow.error && <QueryError error={askNow.error} title="Không hỏi được AI" />}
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
            ]}
          />
          <div className="scan-progress-grid">
            <ProgressPanel
              title="AI so ảnh"
              done={c.mediaReady}
              total={c.mediaTotal}
              active={data.syncing && c.mediaReady < c.mediaTotal}
              paused={paused}
            />
          </div>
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
          {config.data && !config.data.aiEnabled && (
            <Notify
              type="warning"
              title="Chưa bật AI so ảnh"
              description="Bật trong Cài đặt thì app mới nhận diện được ảnh."
            />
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
