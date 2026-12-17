import { MediaGallery } from "../../components/MediaGallery";
import { useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { backend } from "../../services/backend";
import {
  Button,
  Empty,
  Flex,
  Image,
  Pagination,
  Segmented,
  Spin,
  Tag,
  Tooltip,
  Typography,
} from "antd";
import {
  CheckCircleFilled,
  CloseOutlined,
  PictureOutlined,
  UndoOutlined,
  VideoCameraOutlined,
} from "@ant-design/icons";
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
    <Flex vertical gap={20} className="media-page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">ĐƠN CHỜ MEDIA</span>
          <Typography.Title level={3}>Media</Typography.Title>
        </div>
      </div>
      <ArtworkSyncPanel />
      <OrderList />
    </Flex>
  );
}

function OrderList() {
  const [page, setPage] = useState(1);
  const [view, setView] = useState<"all" | "suggested">("all");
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
  const all = orders.data?.total ?? 0;
  const suggested = orders.data?.suggested;
  // Orders with media come first, so showing only those is a shorter list of the same pages.
  const onlySuggested = view === "suggested" && suggested !== undefined;
  const total = onlySuggested ? suggested : all;
  // While another page or version is loading the previous one stays on screen: not a new list.
  const fresh = orders.isPlaceholderData
    ? undefined
    : orders.data?.items.filter((item) => !onlySuggested || item.photos.length > 0);
  const list = useStableOrders(fresh, `${page}:${view}`);
  const top = useRef<HTMLDivElement>(null);
  const showPage = (next: number) => {
    setPage(next);
    list.refresh();
    // The pager is under 20 orders; the next page should start at its first one.
    top.current?.scrollIntoView?.();
  };
  const pager = total > PAGE_SIZE && (
    <Pagination
      size="small"
      current={page}
      pageSize={PAGE_SIZE}
      total={total}
      showSizeChanger={false}
      onChange={showPage}
    />
  );
  const saving = confirm.isPending || confirmAll.isPending || reject.isPending;
  return (
    <Flex ref={top} vertical gap={16}>
      <div className="list-toolbar">
        <div>
          <Typography.Text strong className="list-title">Đơn cần media</Typography.Text>
          <Typography.Text type="secondary">
            {suggested !== undefined
              ? `${suggested} đơn có ảnh/video gợi ý · ${all - suggested} đơn chưa có`
              : `${all} đơn`}
          </Typography.Text>
        </div>
        <Flex gap={12} align="center" wrap>
          {suggested !== undefined && (
            <Segmented<"all" | "suggested">
              size="small"
              value={view}
              onChange={(value) => {
                setView(value);
                setPage(1);
                list.refresh();
              }}
              options={[
                { value: "all", label: `Tất cả (${all})` },
                { value: "suggested", label: `Có gợi ý (${suggested})` },
              ]}
            />
          )}
          {pager}
        </Flex>
      </div>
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
        <Empty
          description={
            onlySuggested
              ? "Chưa đơn nào có ảnh/video gợi ý."
              : "Chưa có đơn. Bấm “Lấy đơn và so ảnh”."
          }
        />
      )}
      {list.shown.map(({ item, gone }) =>
        gone ? (
          <div key={item.order.subBarcode} className="order-gone" aria-disabled>
            <span className="order-gone-label">Đã upload hoặc bỏ</span>
            <OrderCard
              item={item}
              reading={false}
              saving
              onReject={() => undefined}
              onAnswer={() => undefined}
              onAnswerAll={() => undefined}
              onRemove={() => undefined}
            />
          </div>
        ) : (
          <OrderCard
            key={item.order.subBarcode}
            item={item}
            reading={reading}
            saving={saving}
            onReject={reject.mutate}
            onAnswer={confirm.mutate}
            onAnswerAll={confirmAll.mutate}
            onRemove={remove.mutate}
          />
        ),
      )}
      {pager && <Flex justify="end">{pager}</Flex>}
    </Flex>
  );
}

/**
 * Keeps the order of the cards still while the user works through them: an order that was
 * uploaded or removed stays in its place, greyed, and new orders wait. The new list is taken by
 * itself once the mouse, wheel and keyboard have been still for a moment, or at once on a change of
 * page or filter, so a card never moves under a click. Orders still in the list show their latest state.
 */
const IDLE_BEFORE_UPDATE_MS = 2500;

function useStableOrders(fresh: ArtworkOrderMatch[] | undefined, scope: string) {
  const [frozen, setFrozen] = useState<{ scope: string; items: ArtworkOrderMatch[] } | null>(null);
  const [wanted, setWanted] = useState(true);
  const codes = (items: ArtworkOrderMatch[]) => items.map((item) => item.order.subBarcode).join(",");
  const take =
    fresh && (wanted || !frozen || frozen.scope !== scope || (frozen.items.length === 0 && fresh.length > 0));
  if (take) {
    // Taking the list now: on first load, after a refresh, or when nothing was shown yet.
    if (!frozen || frozen.scope !== scope || codes(frozen.items) !== codes(fresh)) {
      setFrozen({ scope, items: fresh });
    }
    if (wanted) setWanted(false);
  }
  const current = new Map((fresh ?? []).map((item) => [item.order.subBarcode, item]));
  const kept = frozen?.items ?? [];
  const shown = kept.map((old) => {
    const now = current.get(old.order.subBarcode);
    return now ? { item: now, gone: false } : { item: old, gone: !!fresh };
  });
  const pending = !!fresh && !!frozen && codes(frozen.items) !== codes(fresh);
  useEffect(() => {
    if (!pending) return;
    let timer = window.setTimeout(() => setWanted(true), IDLE_BEFORE_UPDATE_MS);
    const busy = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => setWanted(true), IDLE_BEFORE_UPDATE_MS);
    };
    const events = ["pointermove", "pointerdown", "wheel", "keydown"] as const;
    events.forEach((name) => window.addEventListener(name, busy, { passive: true }));
    return () => {
      window.clearTimeout(timer);
      events.forEach((name) => window.removeEventListener(name, busy));
    };
  }, [pending]);
  return { shown, refresh: () => setWanted(true) };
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
  const chosen = photos.length - unanswered.length;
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
  const empty = photos.length === 0;
  const state = chosen > 0 ? "done" : empty ? "empty" : "todo";
  return (
    <section
      className={`order-card order-${state}`}
      aria-label={`Đơn ${code || order.subBarcode}`}
    >
      <div className="order-artwork-col">
        <div className="order-artwork">
          {artwork.length === 0 ? (
            <div className="order-artwork-missing">Đơn chưa có artwork đọc được</div>
          ) : (
            <ArtworkImage src={artwork[0] ?? ""} fullKey={item.artworkKeys?.[0]} alt={`Artwork ${code} 1`} />
          )}
        </div>
        {artwork.length > 1 && (
          <div className="order-artwork-more">
            {artwork.slice(1).map((src, i) => (
              <ArtworkImage
                key={item.artworkKeys?.[i + 1] ?? i}
                src={src}
                fullKey={item.artworkKeys?.[i + 1]}
                alt={`Artwork ${code} ${i + 2}`}
              />
            ))}
          </div>
        )}
      </div>
      <div className="order-main">
        <header className="order-head">
          <Flex gap={8} align="center" wrap className="order-id">
            {code ? (
              <Typography.Text strong copyable className="order-code">
                {code}
              </Typography.Text>
            ) : (
              <Typography.Text type="secondary">Không có mã đơn</Typography.Text>
            )}
            {order.productType && <Tag>{order.productType}</Tag>}
            {order.pinned && <Tag color="processing">{chosen > 0 ? "Đã gán media" : "Lấy theo mã"}</Tag>}
          </Flex>
          <Flex gap={4} align="center">
            <NoteButton
              compact
              subBarcode={order.subBarcode}
              mediaIds={photos.map((p) => p.mediaId)}
              title={`Ghi chú cho đơn ${code}`}
            />
            {order.pinned && chosen === 0 && (
              <Button size="small" type="text" onClick={() => onRemove(code)}>
                Remove
              </Button>
            )}
          </Flex>
        </header>
        {order.sku && (
          <Typography.Text type="secondary" ellipsis={{ tooltip: true }} className="order-meta">
            {order.sku}
          </Typography.Text>
        )}
        {words.length > 0 && (
          <div className="order-words" title="Chữ AI đọc được trên artwork">
            Chữ trên artwork: <strong>{words.join(" ")}</strong>
          </div>
        )}
        {!empty && <div className="order-suggestions-head">
          <Typography.Text strong>Ảnh/video gợi ý</Typography.Text>
          <span className={`order-state order-state-${state}`}>
            {state === "done"
              ? `Đã chọn ${chosen}/${photos.length}`
              : empty
                ? reading
                  ? "Đang quét"
                  : "Chưa có gợi ý"
                : `${photos.length} gợi ý chờ duyệt`}
          </span>
          {textMissed && !empty && (
            <Tooltip title="Artwork có chữ nhưng không ảnh nào đọc ra chữ đó: đây chỉ là ảnh giống về hình.">
              <Tag color="warning">Chưa khớp chữ</Tag>
            </Tooltip>
          )}
          {item.rejected > 0 && (
            <Button
              size="small"
              type="text"
              icon={<UndoOutlined />}
              disabled={saving}
              onClick={() => onReject({ restore: order.subBarcode })}
              aria-label="Undo"
            >
              Đã báo nhầm {item.rejected} · Hoàn tác
            </Button>
          )}
          <span className="spacer" />
          {unanswered.length > 0 && (
            <Button
              size="small"
              danger
              disabled={saving}
              onClick={() =>
                onReject({ subBarcode: order.subBarcode, mediaIds: unanswered.map((p) => p.mediaId) })
              }
            >
              Cancel all ({unanswered.length})
            </Button>
          )}
          {unanswered.length > 0 && (
            <Button
              size="small"
              type="primary"
              disabled={saving}
              onClick={answerAll}
            >
              Match all ({unanswered.length})
            </Button>
          )}
        </div>}
        {empty && (
          <Flex gap={8} align="center" wrap className="order-empty-note">
            <span className="order-state order-state-empty">{reading ? "Đang quét" : "Chưa có gợi ý"}</span>
            {artwork.length > 0 && (
              <Typography.Text type="secondary">
                {reading
                  ? "Đang quét, chưa có ảnh gợi ý cho đơn này"
                  : "Chưa có ảnh khớp chữ hoặc đủ điểm chi tiết"}
              </Typography.Text>
            )}
            {item.rejected > 0 && (
              <Button size="small" type="text" icon={<UndoOutlined />} disabled={saving}
                onClick={() => onReject({ restore: order.subBarcode })} aria-label="Undo">
                Đã báo nhầm {item.rejected} · Hoàn tác
              </Button>
            )}
          </Flex>
        )}
        {!empty && (
          <MediaGallery
            title={`Media gợi ý đơn ${code}`}
            items={photos.map((photo) => ({
              ...photo,
              label: `${photo.mimeType.startsWith("video/") ? "Video" : "Ảnh"} đơn ${code}`,
            }))}
          >
            <div className="photo-grid">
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
            </div>
          </MediaGallery>
        )}
        {code && <OrderMedia subBarcode={order.subBarcode} pwOrderId={code} />}
      </div>
    </section>
  );
}

/** The small artwork in the list; the full picture is read only when the preview opens. */
function ArtworkImage({ src, fullKey, alt }: {
  src: string;
  fullKey: string | undefined;
  alt: string;
}) {
  const [open, setOpen] = useState(false);
  const full = useQuery({
    queryKey: ["artwork", "full", fullKey],
    queryFn: () => backend.artworkFull(fullKey ?? ""),
    enabled: open && !!fullKey,
    staleTime: Infinity,
    gcTime: 60_000,
  });
  return (
    <Image
      src={src}
      alt={alt}
      preview={{ open, onOpenChange: setOpen, src: full.data ?? src }}
    />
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
  const warn = photo.aiNote != null || photo.needsReview || !!photo.nearMiss;
  return (
    <div className={`photo-tile${confirmed ? " is-chosen" : ""}${warn && !confirmed ? " is-warn" : ""}`}>
      <div className="photo-frame">
        <MediaPreview
          mediaId={mediaId}
          mimeType={mimeType}
          picture={original ?? picture}
          label={video ? `video ${rank}` : `Ảnh đã tải ${rank}`}
          width="100%"
          height={TILE}
        />
        <span className="photo-rank">#{rank}</span>
        <span className={`photo-kind${video ? " is-video" : ""}`}>
          {video ? <VideoCameraOutlined /> : <PictureOutlined />} {video ? "Video" : "Ảnh"}
        </span>
        {confirmed && (
          <span className="photo-chosen">
            <CheckCircleFilled /> Selected
          </span>
        )}
      </div>
      <div className="photo-info">
        {words.length > 0 ? (
          <div className="photo-words" title="Chữ của artwork đọc được trong ảnh">“{words.join(" ")}”</div>
        ) : (
          <div className="photo-words is-shape">Giống về hình</div>
        )}
        <Flex justify="space-between" align="center" gap={4}>
          <Typography.Text type="secondary" ellipsis title={`${chatTitle} ${caption}`} className="photo-when">
            {dayjs(messageDate).format("DD/MM HH:mm")} · {chatTitle}
          </Typography.Text>
          <NoteButton
            compact
            subBarcode={subBarcode}
            mediaIds={[mediaId]}
            title={`Ghi chú cho ${video ? "video" : "ảnh"} gợi ý`}
          />
        </Flex>
        {photo.aiNote != null && (
          <div className="photo-flag is-ai">
            <strong>AI gợi ý, hãy kiểm tra trước khi chọn</strong>
            {photo.aiNote && (
              <Typography.Paragraph ellipsis={{ rows: 2, tooltip: photo.aiNote }} style={{ margin: 0 }}>
                {photo.aiNote}
              </Typography.Paragraph>
            )}
          </div>
        )}
        {photo.nearMiss && (
          <div className="photo-flag">
            Tên lệch 1 chữ: artwork <Typography.Text code>{photo.nearMiss[0].toUpperCase()}</Typography.Text>≠ sản
            phẩm <Typography.Text code>{photo.nearMiss[1].toUpperCase()}</Typography.Text>
          </div>
        )}
        {photo.aiNote == null && photo.needsReview && <div className="photo-flag">Cần kiểm tra chữ</div>}
      </div>
      {confirmed ? (
        <Button size="small" block disabled={saving} onClick={onToggle}>
          Unselect
        </Button>
      ) : (
        <div className="photo-actions">
          <Button size="small" type="primary" disabled={saving} onClick={onToggle}>
            Apply
          </Button>
          {/* Marks the media as wrong for this order. */}
          <Button size="small" danger icon={<CloseOutlined />} disabled={saving} onClick={onReject}>
            Cancel
          </Button>
        </div>
      )}
    </div>
  );
}
