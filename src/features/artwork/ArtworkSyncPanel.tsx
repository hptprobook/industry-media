import { useState } from "react";
import { Button, Card, Flex, Input, Skeleton, Tag } from "antd";
import {
  SyncOutlined,
  CaretRightOutlined,
  PauseOutlined,
} from "@ant-design/icons";
import dayjs from "dayjs";
import { MetricGrid } from "../../components/MetricGrid";
import { Notify } from "../../components/Notify";
import { ProgressPanel } from "../../components/ProgressPanel";
import { QueryError } from "../../components/QueryError";
import {
  useArtworkAddOrder,
  useArtworkOverview,
  useArtworkSync,
  useJobsOverview,
  useSetQueuePaused,
} from "../../hooks/queries";
import { artworkError } from "./artworkLabels";

export function ArtworkSyncPanel() {
  const [code, setCode] = useState("");
  const { data, error, isLoading } = useArtworkOverview();
  const sync = useArtworkSync();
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
            Cập nhật gần nhất{" "}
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
