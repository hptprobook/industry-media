import { MediaGallery } from "../../components/MediaGallery";
import { SupplementUpload } from "./SupplementUpload";
import { useRef, useState } from "react";
import {
  App,
  Button,
  Collapse,
  Tooltip,
  Checkbox,
  Empty,
  Flex,
  Pagination,
  Select,
  Spin,
  Tag,
  Typography,
} from "antd";
import { CheckCircleFilled, DeleteOutlined, UploadOutlined } from "@ant-design/icons";
import { useUploadQueue } from "../upload/UploadQueue";
import { toBackendError } from "../../services/backend";
import dayjs from "dayjs";
import { NoteButton } from "../../components/NoteButton";
import { QueryError } from "../../components/QueryError";
import { MediaPreview } from "../../components/MediaPreview";
import {
  useAlbumAssign,
  useConfig,
  useReviewLeftovers,
  useAlbums,
  useLibraryThumbnail,
  useLibraryDelete,
} from "../../hooks/queries";
import type {
  Album,
  AlbumFile,
  AlbumOrderChoice,
  AlbumSuggestion,
  ReviewSummary,
} from "../../types/api";

const PAGE_SIZE = 10;
const SIZE = 280;

export function AlbumsPage() {
  const [page, setPage] = useState(1);
  const albums = useAlbums(PAGE_SIZE, (page - 1) * PAGE_SIZE);
  const top = useRef<HTMLDivElement>(null);
  const total = albums.data?.total ?? 0;
  const showPage = (next: number) => {
    setPage(next);
    top.current?.scrollIntoView?.();
  };
  return (
    <Flex ref={top} vertical gap={16}>
      <div className="page-heading">
        <div>
          <span className="eyebrow">ẢNH/VIDEO TỪ TELEGRAM, GOM THEO TIN NHẮN</span>
          <Typography.Title level={3}>Album</Typography.Title>
        </div>
        <ReviewButton />
      </div>

      {albums.error && (
        <QueryError
          error={albums.error}
          title="Không đọc được danh sách album"
        />
      )}
      {albums.isLoading && (
        <Flex gap={8} align="center">
          <Spin /> Đang gom album…
        </Flex>
      )}
      {albums.data && total === 0 && (
        <Empty description="Chưa có ảnh hay video nào được tải." />
      )}
      {albums.data?.items.filter((album) => album.files.length > 0).map((album) => (
        <AlbumCard key={album.key} album={album} orders={albums.data.orders} />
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

function ReviewReport({ summary: r }: { summary: ReviewSummary }) {
  return (
    <div style={{ maxHeight: "60vh", overflow: "auto" }}>
      <Typography.Paragraph strong>
        Đã rà soát {r.files} file với {r.designs} artwork: {r.matched} file tìm được mẫu,{" "}
        {r.files - r.matched - r.failed} file không có mẫu khớp
        {r.failed > 0 && `, ${r.failed} file chưa trả lời đủ`}.
      </Typography.Paragraph>
      {r.items.map((item) => (
        <div key={item.mediaId} style={{ marginBottom: 12 }}>
          <Tag color={item.matched ? "success" : "default"}>
            {item.matched ? "Tìm được mẫu" : "Chưa tìm được"}
          </Tag>
          <Typography.Text>{item.name}</Typography.Text>
          {item.details.map((line) => (
            <Typography.Paragraph key={line} type="secondary" style={{ margin: 0 }}>
              {line}
            </Typography.Paragraph>
          ))}
        </div>
      ))}
    </div>
  );
}

function ReviewButton() {
  const { data: config } = useConfig();
  const review = useReviewLeftovers();
  const { modal, message } = App.useApp();
  const model = config?.aiReviewModel ?? config?.aiModel;
  if (!config?.aiEnabled || !model) return null;
  const start = () =>
    modal.confirm({
      title: "Rà soát file còn sót?",
      content: `Model ${model} so lại mọi file chưa gán với toàn bộ artwork đang chờ (model khác model so ảnh thì đọc lại cả chữ trên artwork và file). Có tính phí, có thể mất vài phút. File khớp chắc chắn được xử lý như lần so thường (kể cả tự động upload nếu đang bật). Đổi model trong Cài đặt.`,
      okText: "Review",
      cancelText: "Cancel",
      onOk: () =>
        review.mutate(undefined, {
          onSuccess: (r) =>
            void modal.info({
              title: "Kết quả rà soát",
              width: 720,
              content: <ReviewReport summary={r} />,
            }),
          onError: (e) => void message.error(toBackendError(e).message, 8),
        }),
    });
  return (
    <Button loading={review.isPending} onClick={start}>
      Review leftovers
    </Button>
  );
}

function Status({ album }: { album: Album }) {
  const given = album.files.filter((f) => f.assigned);
  const orders = new Set(given.map((f) => f.assigned?.subBarcode)).size;
  return (
    <>
      {album.downloading > 0 && (
        <Tag color="processing">Đang tải {album.downloading}</Tag>
      )}
      {album.failed > 0 && <Tag color="error">Tải lỗi {album.failed}</Tag>}
      {album.files.length > 0 &&
        (orders > 1 ? (
          <Tag color="warning">Nhiều đơn ({orders})</Tag>
        ) : orders === 0 ? (
          <Tag>Chưa gán</Tag>
        ) : given.length < album.files.length ? (
          <Tag color="gold">
            Gán một phần {given.length}/{album.files.length}
          </Tag>
        ) : (
          <Tag color="success">Đã gán 1 đơn</Tag>
        ))}
    </>
  );
}

function AlbumCard({
  album,
  orders,
}: {
  album: Album;
  orders: AlbumOrderChoice[];
}) {
  const [selected, setSelected] = useState<string[]>([]);
  const [order, setOrder] = useState<string>();
  const assign = useAlbumAssign();
  const remove = useLibraryDelete();
  const queue = useUploadQueue();
  const { modal, message } = App.useApp();
  const [supplementBusy, setSupplementBusy] = useState(false);
  const queued = album.files.some((file) => file.assigned?.pwOrderId && queue.active(file.assigned.pwOrderId));
  const busy = assign.isPending || remove.isPending || supplementBusy || queued;
  // A file can disappear (deleted, liked) while it is selected.
  const picked = album.files.filter((f) => selected.includes(f.mediaId));
  const mediaIds = picked.map((f) => f.mediaId);
  const codeOf = (subBarcode: string) =>
    orders.find((o) => o.subBarcode === subBarcode)?.pwOrderId ?? "không mã";
  const save = (subBarcode: string | undefined, ids: string[]) =>
    assign.mutate(
      { ...(subBarcode !== undefined && { subBarcode }), mediaIds: ids },
      { onSuccess: () => setSelected([]) },
    );

  const selectedOrder = orders.find((item) => item.subBarcode === order);
  const assignedCode = picked[0]?.assigned?.pwOrderId;
  const uploadCode = order ? selectedOrder?.pwOrderId : assignedCode;
  const sameOrder = !!order || (!!assignedCode && picked.every((file) => file.assigned?.pwOrderId === assignedCode));
  const photos = picked.filter((file) => file.mimeType.startsWith("image/")).length;
  const videos = picked.filter((file) => file.mimeType.startsWith("video/")).length;
  const hasSupplement = picked.some((file) => !!file.supplement);
  const uploadProblem = picked.length === 0 ? "Chọn ảnh và video để upload"
    : uploadCode && queue.active(uploadCode) ? "Đơn đang trong hàng đợi upload"
    : hasSupplement ? "File bổ sung dùng mục Bổ sung ảnh/video"
    : !sameOrder || !uploadCode ? "Chọn một đơn hoặc chọn file đã gán cùng đơn"
    : photos > 5 || videos > 2 ? "Tối đa 5 ảnh và 2 video mỗi lần upload"
    : photos + videos !== picked.length ? "Chỉ upload ảnh và video"
    : undefined;
  const send = async () => {
    if (busy || uploadProblem || !uploadCode) return;
    const ids = [...mediaIds];
    try {
      if (order) await assign.mutateAsync({ subBarcode: order, mediaIds: ids });
      queue.add(uploadCode, ids);
      setSelected([]);
    } catch (error) {
      void message.error(toBackendError(error).message);
    }
  };
  const confirmDelete = () => {
    const ids = [...mediaIds];
    if (busy || ids.length === 0 || hasSupplement) return;
    modal.confirm({
      title: `Xoá ${ids.length} file khỏi máy này?`,
      content: "File và kết quả gán local sẽ bị xoá hẳn, không tải lại. Media trên Industry và tin nhắn Telegram vẫn giữ nguyên.",
      okText: "Delete file", cancelText: "Cancel", okButtonProps: { danger: true },
      onOk: async () => {
        const result = await remove.mutateAsync(ids);
        if (!result.failed) setSelected((current) => current.filter((id) => !ids.includes(id)));
        if (result.failed) void message.warning(`Đã xoá ${result.deleted}, lỗi ${result.failed} file`);
        else void message.success(`Đã xoá ${result.deleted} file`);
      },
    });
  };

  // Unassigned files by their first suggestion, to accept in one go.
  const proposed = new Map<string, string[]>();
  for (const file of album.files) {
    const first = file.suggestions.find((s) => !s.needsReview);
    if (first && !file.assigned && !file.supplement)
      proposed.set(first.subBarcode, [
        ...(proposed.get(first.subBarcode) ?? []),
        file.mediaId,
      ]);
  }

  const orderOptions = orders.map((o) => ({
    value: o.subBarcode,
    code: o.pwOrderId ?? "",
    label: (
      <Flex gap={8} align="center">
        {o.picture && (
          <img src={o.picture} alt="" width={40} height={40} style={{ objectFit: "contain" }} />
        )}
        {o.pwOrderId ?? "không mã"}
      </Flex>
    ),
  }));
  return (
    <MediaGallery title={`Album ${album.chatTitle}`} items={album.files.map((file, index) => ({ ...file, label: `File ${index + 1}` }))}>
    <section className="album-card" aria-label={`Album ${dayjs(album.messageDate).format("DD/MM HH:mm")}`}>
      <header className="album-head">
        <Flex gap={10} align="center" wrap>
          <strong className="album-time">{dayjs(album.messageDate).format("DD/MM HH:mm")}</strong>
          <Typography.Text type="secondary">{album.chatTitle}</Typography.Text>
          <Tag>{album.files.length} file</Tag>
          <Status album={album} />
        </Flex>
        {album.caption && (
          <Typography.Paragraph type="secondary" ellipsis={{ rows: 1, tooltip: album.caption }} className="album-caption">
            Tin nhắn: {album.caption}
          </Typography.Paragraph>
        )}
      </header>
      {remove.error && <QueryError error={remove.error} title="Không xoá được file" />}
      {assign.error && <QueryError error={assign.error} title="Không lưu được" />}
      {album.files.length === 0 && (
        <Typography.Text type="secondary">Chưa có file nào tải xong.</Typography.Text>
      )}
      {album.files.length > 0 && (
        <div className={`album-bar${picked.length > 0 ? " has-pick" : ""}`}>
          <Flex gap={10} align="center" wrap>
            <Checkbox
              disabled={busy}
              title="Tích ô dưới mỗi ảnh để chọn từng file"
              checked={picked.length === album.files.length}
              indeterminate={picked.length > 0 && picked.length < album.files.length}
              onChange={(e) => setSelected(e.target.checked ? album.files.map((f) => f.mediaId) : [])}
            >
              Chọn hết ({picked.length}/{album.files.length})
            </Checkbox>
            <Select
              aria-label="Đơn để gán"
              disabled={busy}
              allowClear
              placeholder="Chọn đơn theo mã"
              style={{ width: 220 }}
              showSearch={{ optionFilterProp: "code" }}
              value={order}
              onChange={setOrder}
              listItemHeight={56}
              options={orderOptions}
            />
            <Button
              disabled={busy || !order || picked.length === 0 || hasSupplement}
              loading={assign.isPending}
              onClick={() => save(order, mediaIds)}
            >
              Assign
            </Button>
            <Tooltip title={uploadProblem ?? `Upload ${picked.length} file cho ${uploadCode}`}>
              <span><Button type="primary" icon={<UploadOutlined />} disabled={busy || !!uploadProblem}
                loading={assign.isPending} onClick={() => void send()}>
                {order ? "Assign & upload" : "Upload"} ({picked.length})
              </Button></span>
            </Tooltip>
          </Flex>
          <Flex gap={8} align="center" wrap>
            <Button
              disabled={busy || hasSupplement || !picked.some((f) => f.assigned)}
              onClick={() => save(undefined, mediaIds)}
            >
              Bỏ gán
            </Button>
            <Tooltip title={hasSupplement ? "File đang bổ sung cần hoàn tất đồng bộ trước khi xoá" : "Xoá các file đang chọn khỏi máy"}>
              <span><Button danger icon={<DeleteOutlined />} disabled={busy || picked.length === 0 || hasSupplement}
                loading={remove.isPending} onClick={confirmDelete}>Xoá ({picked.length})</Button></span>
            </Tooltip>
          </Flex>
        </div>
      )}
      {proposed.size > 0 && (
        <div className="album-proposed">
          <Typography.Text strong>AI đã khớp chắc</Typography.Text>
          {[...proposed].map(([subBarcode, ids]) => (
            <Button key={subBarcode} size="small" disabled={busy} onClick={() => save(subBarcode, ids)}>
              Gán {ids.length} file gợi ý cho {codeOf(subBarcode)}
            </Button>
          ))}
        </div>
      )}
      <div className="album-grid">
        {album.files.map((file, i) => (
          <FileTile
            key={file.mediaId}
            file={file}
            number={i + 1}
            checked={selected.includes(file.mediaId)}
            disabled={busy}
            codeOf={codeOf}
            onAssign={(subBarcode) => save(subBarcode, [file.mediaId])}
            onCheck={(on) =>
              setSelected((now) =>
                on ? [...now, file.mediaId] : now.filter((id) => id !== file.mediaId),
              )
            }
          />
        ))}
      </div>
      <Collapse size="small" ghost className="album-supplement" items={[{ key: "supplement", label: "Bổ sung ảnh/video vào đơn đã upload",
        children: <SupplementUpload albumKey={album.key} mediaIds={mediaIds}
          disabled={assign.isPending || remove.isPending || queued} compact onBusyChange={setSupplementBusy} /> }]} />
    </section>
    </MediaGallery>
  );
}

function FileTile({
  file,
  number,
  checked,
  disabled,
  codeOf,
  onAssign,
  onCheck,
}: {
  file: AlbumFile;
  number: number;
  checked: boolean;
  disabled: boolean;
  codeOf: (subBarcode: string) => string;
  onAssign: (subBarcode: string) => void;
  onCheck: (checked: boolean) => void;
}) {
  const picture = useLibraryThumbnail(file.mediaId).data ?? null;
  const video = file.mimeType.startsWith("video/");
  const evidence = ({ words }: AlbumSuggestion) =>
    words.length > 0 ? `“${words.join(" ")}”` : undefined;
  const details = file.details ?? [];
  return (
    <div className={`file-tile${checked ? " file-tile-checked" : ""}${file.assigned ? " is-assigned" : ""}`}>
      <div className="file-frame">
        <MediaPreview mediaId={file.mediaId} mimeType={file.mimeType} picture={picture}
          label={`${video ? "video" : "ảnh"} ${number}`} width="100%" height={SIZE} />
        <span className={`photo-kind${video ? " is-video" : ""}`}>{video ? "Video" : "Ảnh"}</span>
        {file.assigned && (
          <span className="file-order"><CheckCircleFilled /> Đơn {file.assigned.pwOrderId ?? "không mã"}</span>
        )}
      </div>
      <Flex justify="space-between" align="center">
        <Checkbox disabled={disabled} checked={checked} onChange={(e) => onCheck(e.target.checked)}>
          File {number}
          {video && " · video"}
        </Checkbox>
        <NoteButton
          compact
          subBarcode={file.assigned?.subBarcode}
          mediaIds={[file.mediaId]}
          title={`Ghi chú cho file ${number}`}
        />
      </Flex>
      {file.supplement && (
        <>
          <Tag color="gold">Bổ sung cho {file.supplement.pwOrderId} · {file.supplement.state === "uploaded" ? "Chờ đồng bộ CRM" : file.supplement.state === "synced" ? "Đã đồng bộ" : "Chưa gửi xong"}</Tag>
          {file.supplement.error && <Typography.Text type="warning">{file.supplement.error}</Typography.Text>}
        </>
      )}
      {file.suggestions.map((s) => (
        <div key={s.subBarcode} className={`file-suggestion${s.needsReview ? " is-review" : ""}`}>
          <Typography.Text title={evidence(s) ?? ""} className="file-suggestion-text">
            {!s.needsReview ? "Gợi ý" : "AI gợi ý, cần kiểm tra"} {codeOf(s.subBarcode)}{evidence(s) && ` · ${evidence(s)}`}
            {s.nearMiss && ` · tên lệch 1 chữ: ${s.nearMiss.join(" ≠ ").toUpperCase()}`}
          </Typography.Text>
          {!file.assigned && !file.supplement && (
            <Button size="small" disabled={disabled} aria-label={`Gán file ${number} vào ${codeOf(s.subBarcode)}`}
              onClick={() => onAssign(s.subBarcode)}>
              Assign
            </Button>
          )}
        </div>
      ))}
      {details.length > 0 && (
        <Typography.Paragraph type="secondary" className="file-details"
          ellipsis={{ rows: 2, expandable: "collapsible", symbol: (open) => (open ? "Thu gọn" : "Xem lý do") }}>
          {details.join(" ")}
        </Typography.Paragraph>
      )}
    </div>
  );
}
