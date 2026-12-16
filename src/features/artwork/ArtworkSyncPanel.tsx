import { useEffect, useState } from "react";
import { App, Button, Card, Dropdown, Flex, Input, Skeleton, Tag, Switch, Typography } from "antd";
import {
  SyncOutlined,
  CaretRightOutlined,
  PauseOutlined,
  DeleteOutlined,
  ReloadOutlined,
  MoreOutlined,
} from "@ant-design/icons";
import { useQueryClient } from "@tanstack/react-query";
import { MetricGrid } from "../../components/MetricGrid";
import { Notify } from "../../components/Notify";
import { ProgressPanel } from "../../components/ProgressPanel";
import { ActivityLanes } from "../activity/ActivityLanes";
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
      okText: "Clean up",
      cancelText: "Cancel",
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
      okText: "Rescan",
      cancelText: "Cancel",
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
  const more = {
    items: [
      { key: "rescan", icon: <ReloadOutlined />, label: "Rescan artwork", onClick: confirmRescan },
      { key: "clean", icon: <DeleteOutlined />, label: "Clean up", onClick: confirmClean },
    ],
  };
  return (
    <Card className="artwork-overview media-control">
      <div className="media-control-bar">
        <Flex gap={10} align="center" wrap className="media-control-main">
          <Button
            type="primary"
            icon={<SyncOutlined />}
            loading={sync.isPending || (data?.syncing ?? false)}
            onClick={() => sync.mutate()}
          >
            Fetch & match
          </Button>
          <Input.Search
            className="media-code-search"
            aria-label="Mã đơn"
            placeholder="Thêm đơn theo mã"
            enterButton="Fetch"
            value={code}
            loading={add.isPending}
            onChange={(e) => setCode(e.target.value)}
            onSearch={(value) =>
              value.trim() &&
              !add.isPending &&
              add.mutate(value.trim(), { onSuccess: () => setCode("") })
            }
          />
        </Flex>
        <Flex gap={10} align="center" wrap>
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
              {queue.paused ? "Resume" : "Pause"}
            </Button>
          )}
          {queue?.paused && (
            <Tag color="warning">
              {queue.running > 0 ? "Pause sau lượt này" : "Paused"}
            </Tag>
          )}
          <Dropdown menu={more} trigger={["click"]}>
            <Button icon={<MoreOutlined />} loading={rescan.isPending || clean.isPending}>
              Tools
            </Button>
          </Dropdown>
        </Flex>
      </div>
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
      {askNow.error && <QueryError error={askNow.error} title="Không hỏi được AI" />}
      {add.isSuccess && (
        <Notify
          type="success"
          title="Đã lấy đơn, đang so ảnh"
          eventKey={add.submittedAt}
        />
      )}
      {data && c && (
        <div className="media-control-body">
          <div className="media-stats">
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
            <ProgressPanel
              title="AI so ảnh"
              done={c.mediaReady}
              total={c.mediaTotal}
              active={data.syncing && c.mediaReady < c.mediaTotal}
              paused={paused}
            />
            {waiting && !data.syncing && (
              <Flex className="media-waiting" gap={8} align="center" justify="space-between" wrap>
                <Typography.Text>
                  {waiting.pictures} ảnh đang chờ gom cho AI (đủ 30 ảnh hoặc sau 5 phút sẽ hỏi)
                </Typography.Text>
                <Button size="small" loading={askNow.isPending} onClick={() => askNow.mutate()}>
                  Ask AI now
                </Button>
              </Flex>
            )}
          </div>
          <ActivityLanes only={["media", "upload"]} />
        </div>
      )}
      {data && c && (
        <>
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
