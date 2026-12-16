import { MediaGallery } from "../../components/MediaGallery";
import { useRef, useState } from "react";
import {
  Button,
  Card,
  Empty,
  Flex,
  Image,
  Pagination,
  Spin,
  Tag,
  Typography,
} from "antd";
import { PictureOutlined, VideoCameraOutlined } from "@ant-design/icons";
import dayjs from "dayjs";
import { NoteButton } from "../../components/NoteButton";
import { QueryError } from "../../components/QueryError";
import { MediaPreview } from "../../components/MediaPreview";
import {
  useArtworkConfirm,
  useArtworkConfirmAll,
  useArtworkOrders,
  useArtworkOverview,
  useArtworkReject,
  useArtworkRemoveOrder,
  useLibraryThumbnail,
} from "../../hooks/queries";
import type {
  ArtworkConfirmAllInput,
  ArtworkConfirmInput,
  ArtworkOrderMatch,
  ArtworkPhoto,
} from "../../types/api";
import { OrderMedia } from "./OrderMedia";
import { ArtworkSyncPanel } from "./ArtworkSyncPanel";

const PAGE_SIZE = 20;
const TILE = 280;

export function ArtworkPage() {
  return (
    <Flex vertical gap={16}>
      <Typography.Title level={3} style={{ margin: 0 }}>
        Media
      </Typography.Title>
      <ArtworkSyncPanel />
      <OrderList />
    </Flex>
  );
}

function OrderList() {
  const [page, setPage] = useState(1);
  const orders = useArtworkOrders(PAGE_SIZE, (page - 1) * PAGE_SIZE);
  const confirm = useArtworkConfirm();
  const confirmAll = useArtworkConfirmAll();
  const remove = useArtworkRemoveOrder();
  const reject = useArtworkReject();
  const overview = useArtworkOverview().data;
  const {
    mediaReady = 0,
    mediaTotal = 0,
  } = overview?.counts ?? {};
  const syncing = overview?.syncing ?? false;
  const reading = syncing && mediaReady < mediaTotal;
  const total = orders.data?.total ?? 0;
  const top = useRef<HTMLDivElement>(null);
  const showPage = (next: number) => {
    setPage(next);
    // The pager is under 20 orders; the next page should start at its first one.
    top.current?.scrollIntoView?.();
  };
  return (
    <Flex ref={top} vertical gap={12}>
      {orders.error && (
        <QueryError error={orders.error} title="Không đọc được danh sách đơn" />
      )}
      {confirm.error && (
        <QueryError error={confirm.error} title="Không lưu được lựa chọn" />
      )}
      {confirmAll.error && (
        <QueryError error={confirmAll.error} title="Không lưu được lựa chọn" />
      )}
      {reject.error && (
        <QueryError error={reject.error} title="Không lưu được lựa chọn" />
      )}
      {remove.error && (
        <QueryError error={remove.error} title="Không bỏ được đơn" />
      )}
      {orders.isLoading && (
        <Flex gap={8} align="center">
          <Spin /> Đang so ảnh…
        </Flex>
      )}
      {orders.data && total === 0 && (
        <Empty description="Chưa có đơn. Bấm “Lấy đơn và so ảnh”." />
      )}
      {orders.data?.items.map((item) => (
        <OrderCard
          key={item.order.subBarcode}
          item={item}
          reading={reading}
          saving={confirm.isPending || confirmAll.isPending || reject.isPending}
          onReject={reject.mutate}
          onAnswer={confirm.mutate}
          onAnswerAll={confirmAll.mutate}
          onRemove={remove.mutate}
        />
      ))}
      {total > PAGE_SIZE && (
        <Pagination
          align="end"
          current={page}
          pageSize={PAGE_SIZE}
          total={total}
          showSizeChanger={false}
          onChange={showPage}
        />
      )}
    </Flex>
  );
}

function OrderCard({
  item,
  reading,
  saving,
  onAnswer,
  onAnswerAll,
  onRemove,
  onReject,
}: {
  item: ArtworkOrderMatch;
  reading: boolean;
  saving: boolean;
  onAnswer: (input: ArtworkConfirmInput) => void;
  onAnswerAll: (input: ArtworkConfirmAllInput) => void;
  onRemove: (code: string) => void;
  onReject: ReturnType<typeof useArtworkReject>["mutate"];
}) {
  const { order, artwork, words } = item;
  const byText = item.photos.some((p) => p.words.length > 0);
  // The artwork has lettering but no photo shows it (often misread), so these are look-alikes.
  const textMissed = !byText && words.length > 0;
  const photos = item.photos;
  // Pressing the button is the user's own check, so it takes the ones flagged for review too.
  const unanswered = photos.filter((p) => !p.confirmed);
  const answerAll = () =>
    onAnswerAll({
      subBarcode: order.subBarcode,
      picks: unanswered.map(({ mediaId, rank, similarity }) => ({
        mediaId,
        rank,
        ...(similarity !== null && { similarity }),
      })),
    });
  // The sub-barcode is only the key used to save a choice; people know an order by its Industry order id.
  const code = order.pwOrderId ?? "";
  return (
    <Card
      size="small"
      className="artwork-order-card"
      title={
        <Flex gap={8} align="center" wrap>
          {code ? (
            <Typography.Text code copyable>
              {code}
            </Typography.Text>
          ) : (
            <Typography.Text type="secondary">Không có mã đơn</Typography.Text>
          )}
          {order.pinned && <Tag color="processing">{photos.some((p) => p.confirmed) ? "Đã gán media" : "Lấy theo mã"}</Tag>}
        </Flex>
      }
      extra={
        <Flex gap={8}>
          <NoteButton
            subBarcode={order.subBarcode}
            mediaIds={photos.map((p) => p.mediaId)}
            title={`Ghi chú cho đơn ${code}`}
          />
          {order.pinned && !photos.some((p) => p.confirmed) && (
            <Button size="small" onClick={() => onRemove(code)}>
              Bỏ khỏi danh sách
            </Button>
          )}
        </Flex>
      }
    >
      <div className="artwork-comparison">
        <Flex vertical gap={8} className="artwork-reference">
          <Typography.Text strong>Artwork</Typography.Text>
          {artwork.length === 0 && (
            <Typography.Text type="secondary">
              Đơn chưa có artwork đọc được
            </Typography.Text>
          )}
          <Image.PreviewGroup>
            {artwork.map((src, i) => <Image key={i} src={src} alt={`Artwork ${code} ${i + 1}`} />)}
          </Image.PreviewGroup>
        </Flex>
        <Flex vertical gap={8} className="artwork-candidates">
          <Flex gap={12} align="center">
            <Typography.Text strong>
              Ảnh/video gợi ý
            </Typography.Text>
            <Button
              size="small"
              type="primary"
              disabled={saving || unanswered.length === 0}
              onClick={answerAll}
            >
              Khớp hết ({unanswered.length})
            </Button>
          </Flex>
          {textMissed && photos.length > 0 && (
            <Typography.Text type="warning">
              <Tag color="warning">Chưa khớp chữ</Tag>
            </Typography.Text>
          )}
          {artwork.length > 0 && photos.length === 0 && (
            <Typography.Text type="secondary">
              {reading
                ? "Đang quét, chưa có ảnh gợi ý cho đơn này"
                : "Chưa có ảnh khớp chữ hoặc đủ điểm chi tiết"}
            </Typography.Text>
          )}
          {item.rejected > 0 && (
            <Flex gap={8} align="center">
              <Typography.Text type="secondary">
                Đã báo nhầm {item.rejected} ảnh
              </Typography.Text>
              <Button
                size="small"
                type="link"
                disabled={saving}
                onClick={() => onReject({ restore: order.subBarcode })}
              >
                Hoàn tác
              </Button>
            </Flex>
          )}
          <MediaGallery title={`Media gợi ý đơn ${code}`} items={photos.map((photo) => ({ ...photo, label: `${photo.mimeType.startsWith("video/") ? "Video" : "Ảnh"} đơn ${code}` }))}>
          <Flex gap={12} wrap>
            {photos.map((photo) => (
              <PhotoTile
                key={photo.mediaId}
                photo={photo}
                subBarcode={order.subBarcode}
                saving={saving}
                onReject={() =>
                  onReject({
                    mediaId: photo.mediaId,
                    subBarcode: order.subBarcode,
                  })
                }
                onToggle={() =>
                  onAnswer(
                    photo.confirmed
                      ? { mediaId: photo.mediaId }
                      : {
                          mediaId: photo.mediaId,
                          subBarcode: order.subBarcode,
                          rank: photo.rank,
                          ...(photo.similarity !== null && {
                            similarity: photo.similarity,
                          }),
                        },
                  )
                }
              />
            ))}
          </Flex>
          </MediaGallery>
        </Flex>
      </div>
      {code && <OrderMedia subBarcode={order.subBarcode} pwOrderId={code} />}
    </Card>
  );
}

function PhotoTile({
  photo,
  subBarcode,
  saving,
  onToggle,
  onReject,
}: {
  photo: ArtworkPhoto;
  subBarcode: string;
  saving: boolean;
  onToggle: () => void;
  onReject: () => void;
}) {
  const {
    mediaId,
    rank,
    words,
    picture,
    chatTitle,
    messageDate,
    mimeType,
    caption,
    confirmed,
  } = photo;
  const video = mimeType.startsWith("video/");
  const original = useLibraryThumbnail(mediaId).data;
  const evidence = words.length > 0 ? `“${words.join(" ")}”` : undefined;
  return (
    <Flex
      vertical
      gap={6}
      className={`media-tile${confirmed ? " media-tile-selected" : ""}`}
      style={{ width: TILE }}
    >
      <MediaPreview
        mediaId={mediaId}
        mimeType={mimeType}
        picture={original ?? picture}
        label={video ? `video ${rank}` : `Ảnh đã tải ${rank}`}
        width={TILE}
        height={TILE}
      />
      <Flex gap={8} align="center">
        <Typography.Text
          type="secondary"
          ellipsis
          title={`${chatTitle} ${caption}`}
          style={{ minWidth: 0 }}
        >
          #{rank} · {evidence && `${evidence} · `}
          {dayjs(messageDate).format("DD/MM HH:mm")}
        </Typography.Text>
        <Tag
          variant="solid"
          color={video ? "magenta" : "blue"}
          icon={video ? <VideoCameraOutlined /> : <PictureOutlined />}
          style={{ marginInlineEnd: 0, flexShrink: 0 }}
        >
          {video ? "Video" : "Ảnh"}
        </Tag>
      </Flex>
      {photo.aiNote != null && (
        <>
          <Tag color="purple">AI gợi ý, hãy kiểm tra trước khi chọn</Tag>
          {photo.aiNote && (
            <Typography.Paragraph type="secondary" ellipsis={{ rows: 2, tooltip: photo.aiNote }} style={{ margin: 0 }}>
              {photo.aiNote}
            </Typography.Paragraph>
          )}
        </>
      )}
      {photo.nearMiss && (
        <Typography.Text type="warning">
          Tên lệch 1 chữ: artwork <Typography.Text code>{photo.nearMiss[0].toUpperCase()}</Typography.Text>≠ sản
          phẩm <Typography.Text code>{photo.nearMiss[1].toUpperCase()}</Typography.Text>
        </Typography.Text>
      )}
      {photo.aiNote == null && photo.needsReview && <Tag color="warning">Cần kiểm tra chữ</Tag>}
      {confirmed && <Tag color="success">Đã chọn</Tag>}
      <NoteButton
        subBarcode={subBarcode}
        mediaIds={[mediaId]}
        title={`Ghi chú cho ${video ? "video" : "ảnh"} gợi ý`}
      />
      {confirmed ? (
        <Button size="small" disabled={saving} onClick={onToggle}>
          Bỏ chọn
        </Button>
      ) : (
        <Flex gap={8}>
          <Button size="small" style={{ flex: 1 }} disabled={saving} onClick={onToggle}>
            Apply
          </Button>
          {/* Marks the media as wrong for this order. */}
          <Button size="small" style={{ flex: 1 }} danger disabled={saving} onClick={onReject}>
            Cancel
          </Button>
        </Flex>
      )}
    </Flex>
  );
}
