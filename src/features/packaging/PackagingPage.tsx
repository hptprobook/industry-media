import { MediaGallery } from "../../components/MediaGallery";
import { useState, type ReactNode } from "react";
import { Alert, Button, Card, Empty, Flex, Input, Pagination, Progress, Segmented, Tag, Tooltip, Typography } from "antd";
import { CaretRightOutlined, EyeInvisibleOutlined, PauseOutlined, ScanOutlined, ReloadOutlined, SettingOutlined, UndoOutlined, UploadOutlined } from "@ant-design/icons";
import { useConfig, useUpdateConfig, usePackagingAlbums, usePackagingScan, usePackagingSetStep, usePackagingUpload, usePackagingSetIgnored, useLibraryThumbnail, useTelegramMonitorStatus } from "../../hooks/queries";
import { MediaPreview } from "../../components/MediaPreview";
import { Notify } from "../../components/Notify";
import { QueryError } from "../../components/QueryError";
import { RegionReader } from "./RegionReader";
import { PackagingSlides } from "./PackagingSlides";
import { useNavigate } from "../../app/navigation";
import type { PackagingAlbum, PackagingOverview, PackagingPhoto, PackagingQueued, PackagingStep } from "../../types/api";

// An icon button is as wide as it is tall and is not squeezed by the field beside it.
const iconButton = { width: 36, height: 36, flex: "none", borderRadius: 0 };

const phases: Record<string, string> = { scanning: "Đang đọc mã đơn", uploading: "Đang upload", waiting: "Chờ tải ảnh", stopped: "Đã dừng", done: "Xong lượt", error: "Có lỗi" };

export function PackagingPage() {
  const [filter, setFilter] = useState("review");
  const [page, setPage] = useState(1);
  const [sliding, setSliding] = useState(false);
  const config = useConfig();
  const update = useUpdateConfig();
  const scan = usePackagingScan();
  const step = usePackagingSetStep();
  const list = usePackagingAlbums(filter, page);
  const monitor = useTelegramMonitorStatus();
  const navigate = useNavigate();
  const status = list.data?.status;
  const queue = list.data?.queue ?? [];
  const automatic = config.data?.packagingAutoUploadEnabled ?? false;
  const groups = monitor.data?.chats.filter((c) => c.workflow === "packaging").length ?? 0;
  // One photo is one order, so every photo gets its own card, whatever album it came in.
  const photos = list.data?.albums.items.flatMap((album) => album.photos.filter((p) => p.state !== "uploaded").map((photo) => ({ album, photo }))) ?? [];
  const uploadable = photos.filter(({ album, photo }) => album.monitored && !photo.ignored && photo.downloadStatus === "completed"
    && !queue.some((q) => q.mediaId === photo.mediaId));
  return <Flex vertical gap={16}>
    <Flex align="center" justify="space-between" gap={12} wrap>
      <Typography.Title level={3} style={{ margin: 0 }}>Ảnh đóng gói</Typography.Title>
      <Button icon={<SettingOutlined />} type={monitor.data && groups === 0 ? "primary" : "default"} onClick={() => navigate("telegram")}>Chọn group</Button>
    </Flex>
    {config.data && !config.data.aiEnabled && <Alert type="warning" showIcon
      title="Chưa bật AI: ảnh mới sẽ không được đọc mã. Bật AI trong Cài đặt." />}
    {list.data && <Controls overview={list.data} uploading={automatic} ready={!!config.data && groups > 0}
      busy={step.isPending || update.isPending} rescanning={scan.isPending}
      onStep={(name, running) => step.mutate({ step: name, running })}
      onUpload={(running) => update.mutate({ packagingAutoUploadEnabled: running, ...(running && { dryRun: false }) })}
      onRescan={() => scan.mutate()} />}
    <Flex align="center" justify="space-between" gap={12} wrap>
      <Segmented value={filter} options={[{ value: "review", label: "Cần xử lý" }, { value: "ignored", label: "Đã bỏ qua" }]}
        onChange={(value) => { setFilter(value); setPage(1); }} />
      {filter === "review" && <Button type="primary" icon={<ScanOutlined />} disabled={uploadable.length === 0} onClick={() => setSliding(true)}>Quét &amp; upload liên tục</Button>}
      <Flex align="center" gap={4} wrap>
        {status?.phase && <Tag color={status.running ? "processing" : status.phase === "error" ? "error" : "default"}>{phases[status.phase] ?? status.phase}</Tag>}
        {!!status?.uploaded && <Tag color="success">Đã upload {status.uploaded}</Tag>}
        {!!status?.held && <Tag color="warning">Giữ lại {status.held}</Tag>}
      </Flex>
    </Flex>
    {status?.message && <Typography.Text type="warning">{status.message}</Typography.Text>}
    {list.error && <QueryError error={list.error} title="Không đọc được album đóng gói" />}
    {config.error && <QueryError error={config.error} title="Không đọc được cấu hình" />}
    {update.error && <QueryError error={update.error} title="Không bật/dừng được upload" />}
    {step.error && <QueryError error={step.error} title="Không bắt đầu/dừng được" />}
    {scan.error && <QueryError error={scan.error} title="Không xếp được lượt quét" />}
    {queue.length > 0 && <ManualQueue items={queue} />}
    {sliding && <PackagingSlides items={uploadable} onClose={() => setSliding(false)} />}
    {photos.length > 0 && <MediaGallery title="Ảnh đóng gói" items={photos.map(({ photo }) => photo)}>
      <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(220px, 1fr))", gap: 12, alignItems: "start" }}>
      {photos.map(({ album, photo }) => <PhotoCard key={photo.mediaId} album={album} photo={photo}
        queued={queue.find((q) => q.mediaId === photo.mediaId)} onChanged={() => setPage(1)} />)}
    </div></MediaGallery>}
    {list.data?.albums.items.length === 0 && <Empty description={monitor.data && groups === 0 ? "Chưa chọn group đóng gói" : "Không có ảnh"} />}
    {(list.data?.albums.total ?? 0) > 10 && <Pagination current={page} pageSize={10} total={list.data?.albums.total ?? 0} showSizeChanger={false} onChange={setPage} />}
  </Flex>;
}

/** Download, scan and upload, each started and stopped on its own. */
function Controls({ overview, uploading, ready, busy, rescanning, onStep, onUpload, onRescan }: {
  overview: PackagingOverview; uploading: boolean; ready: boolean; busy: boolean; rescanning: boolean;
  onStep: (step: PackagingStep, running: boolean) => void; onUpload: (running: boolean) => void; onRescan: () => void;
}) {
  const { status, counts, downloading, scanning } = overview;
  const all = (running: boolean) => { onStep("download", running); onStep("scan", running); onUpload(running); };
  return <Card size="small" role="region" aria-label="Điều khiển" title="Điều khiển" styles={{ header: { paddingBlock: 10 } }} extra={<Flex gap={8}>
    <Button type="primary" icon={<CaretRightOutlined />} disabled={busy || !ready || (downloading && scanning && uploading)} onClick={() => all(true)}>Chạy tất cả</Button>
    <Button danger icon={<PauseOutlined />} disabled={busy || (!downloading && !scanning && !uploading)} onClick={() => all(false)}>Dừng tất cả</Button>
  </Flex>}>
    <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(220px, 1fr))", gap: 12 }}>
      <Step title="1. Tải ảnh Telegram" action="tải ảnh" running={downloading} disabled={busy} waiting={`Chờ tải: ${counts.toDownload} ảnh`}
        onToggle={(running) => onStep("download", running)} />
      <Step title="2. Quét mã" action="quét mã" running={scanning} disabled={busy} waiting={`Chờ quét: ${counts.toScan} ảnh`}
        onToggle={(running) => onStep("scan", running)}
        extra={<Button size="small" type="link" style={{ padding: 0 }} icon={<ReloadOutlined />} loading={rescanning} disabled={status.running} onClick={onRescan}>Quét lại</Button>}>
        {status.total > 0 && <ProgressRow label="Quét mã" done={status.scanned} total={status.total} running={status.running && scanning} />}
      </Step>
      <Step title="3. Upload" action="upload" running={uploading} disabled={busy || (!uploading && !ready)} waiting={`Chờ upload: ${counts.toUpload} ảnh`}
        onToggle={onUpload}>
        {status.ready > 0 && <ProgressRow label="Upload" done={status.uploaded} failed={status.failed} total={status.ready} running={status.running && uploading} />}
      </Step>
    </div>
  </Card>;
}

/** One step in its own box: what is waiting, how far it got, and its start button at the bottom. */
function Step({ title, action, running, disabled, waiting, onToggle, extra, children }: {
  title: string; action: string; running: boolean; disabled: boolean; waiting: string;
  onToggle: (running: boolean) => void; extra?: ReactNode; children?: ReactNode;
}) {
  return <Flex vertical gap={8} style={{ padding: 12, border: "1px solid #f0f0f0", borderRadius: 10 }}>
    <Flex align="center" justify="space-between" gap={8}>
      <Typography.Text strong>{title}</Typography.Text>
      <Tag color={running ? "processing" : "default"} style={{ margin: 0 }}>{running ? "Đang bật" : "Đã dừng"}</Tag>
    </Flex>
    <Flex align="center" justify="space-between" gap={8} style={{ minHeight: 24 }}>
      <Typography.Text type="secondary">{waiting}</Typography.Text>
      {extra}
    </Flex>
    {children}
    <Flex style={{ marginTop: "auto" }}>
      <Button block type={running ? "default" : "primary"} danger={running} disabled={disabled}
        icon={running ? <PauseOutlined /> : <CaretRightOutlined />} aria-label={`${running ? "Dừng" : "Bắt đầu"} ${action}`}
        onClick={() => onToggle(!running)}>{running ? "Dừng" : "Bắt đầu"}</Button>
    </Flex>
  </Flex>;
}

function ProgressRow({ label, done, failed = 0, total, running }: { label: string; done: number; failed?: number; total: number; running: boolean }) {
  const finished = done + failed;
  const percent = total ? Math.floor((finished * 100) / total) : 0;
  return <div>
    <Progress aria-label={label} style={{ margin: 0 }} percent={percent}
      status={failed ? "exception" : percent === 100 ? "success" : running ? "active" : "normal"} />
    <Typography.Text type="secondary" style={{ fontSize: 12 }}>{finished}/{total} ảnh{failed ? ` · lỗi ${failed}` : ""}</Typography.Text>
  </div>;
}

/** Photos being uploaded by hand. Cancelling one moves it to "Đã bỏ qua". */
function ManualQueue({ items }: { items: PackagingQueued[] }) {
  const cancel = usePackagingSetIgnored();
  return <MediaGallery title="Ảnh chờ upload" items={items.map((item) => ({ mediaId: item.mediaId, mimeType: "image/jpeg" }))}><Card size="small" title={`Đang upload thủ công (${items.length})`} role="region" aria-label="Đang upload thủ công">
    <Flex vertical gap={8}>
      {items.map((item) => <QueuedPhoto key={item.mediaId} item={item} disabled={cancel.isPending}
        onCancel={() => cancel.mutate({ albumKey: item.albumKey, mediaIds: [item.mediaId], ignored: true })} />)}
      {cancel.error && <QueryError error={cancel.error} title="Không huỷ được" />}
    </Flex>
  </Card></MediaGallery>;
}

function QueuedPhoto({ item, disabled, onCancel }: { item: PackagingQueued; disabled: boolean; onCancel: () => void }) {
  const picture = useLibraryThumbnail(item.mediaId).data ?? null;
  return <Flex align="center" gap={12}>
    <MediaPreview mediaId={item.mediaId} mimeType="image/jpeg" picture={picture} label="Ảnh đang upload" width={56} height={56} fit="contain" />
    <Typography.Text code>{item.orderCode}</Typography.Text>
    <Tag color={item.sending ? "processing" : "default"}>{item.sending ? "Đang gửi" : "Đang chờ"}</Tag>
    <Button danger style={{ marginLeft: "auto" }} aria-label={`Huỷ upload ảnh đơn ${item.orderCode}`}
      disabled={disabled || item.sending} onClick={onCancel}>Huỷ</Button>
  </Flex>;
}

function PhotoCard({ album, photo, queued, onChanged }: { album: PackagingAlbum; photo: PackagingPhoto; queued: PackagingQueued | undefined; onChanged: () => void }) {
  const [typed, setTyped] = useState<string | null>(null);
  const [boxing, setBoxing] = useState(false);
  const upload = usePackagingUpload();
  const ignore = usePackagingSetIgnored();
  const picture = useLibraryThumbnail(photo.mediaId, photo.downloadStatus === "completed").data ?? null;
  // Automatic running does not lock anything here.
  const working = upload.isPending || ignore.isPending;
  const eligible = photo.downloadStatus === "completed" && !photo.ignored && !queued;
  const code = typed ?? photo.manualCode ?? photo.detectedCode ?? "";
  const canUpload = !working && eligible && album.monitored && !!code.trim();
  const send = (orderCode: string) => upload.mutate({ albumKey: album.key, orderCode, mediaIds: [photo.mediaId] });
  const submit = () => { if (canUpload) send(code.trim()); };
  const ignoreLabel = photo.ignored ? "Khôi phục ảnh" : "Bỏ qua ảnh";
  const received = new Date(album.messageDate).toLocaleString("vi-VN", { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" });
  return <Card size="small">
    <Flex vertical gap={8}>
      <MediaPreview mediaId={photo.mediaId} mimeType={photo.mimeType} picture={picture} label="Ảnh đóng gói" width="100%" height={320} fit="contain" />
      <Typography.Text type="secondary" ellipsis style={{ fontSize: 12 }}>{album.chatTitle} · {received}</Typography.Text>
      {!album.monitored && <Tag>Group đã dừng theo dõi</Tag>}
      {photo.downloadStatus !== "completed" && <Tag>Đang chờ tải ảnh</Tag>}
      {queued && <Tag color="processing">{queued.sending ? "Đang gửi" : "Đang chờ upload"}</Tag>}
      <Flex gap={8}>
        <Input aria-label={`Mã đơn ảnh ${photo.mediaId}`} placeholder="Mã đơn" value={code} allowClear
          disabled={working || !eligible} onChange={(e) => setTyped(e.target.value)} onPressEnter={submit} />
        <Tooltip title="Khoanh mã trên ảnh">
          <Button aria-label="Khoanh mã trên ảnh" style={iconButton} icon={<ScanOutlined />} disabled={working || !eligible} onClick={() => setBoxing(true)} />
        </Tooltip>
      </Flex>
      {boxing && <RegionReader mediaId={photo.mediaId} onRead={setTyped} onClose={() => setBoxing(false)}
        onReadAndUpload={album.monitored ? (text) => { setTyped(text); send(text); } : undefined} />}
      <Flex gap={8}>
        <Button block type="primary" icon={<UploadOutlined />} loading={upload.isPending} disabled={!canUpload} onClick={submit}>Upload</Button>
        <Tooltip title={ignoreLabel}>
          <Button aria-label={ignoreLabel} style={iconButton} icon={photo.ignored ? <UndoOutlined /> : <EyeInvisibleOutlined />}
            loading={ignore.isPending} disabled={ignore.isPending || !!queued?.sending}
            onClick={() => ignore.mutate({ albumKey: album.key, mediaIds: [photo.mediaId], ignored: !photo.ignored }, { onSuccess: onChanged })} />
        </Tooltip>
      </Flex>
      {photo.reason && <Typography.Text type="warning" ellipsis={{ tooltip: photo.reason }} style={{ fontSize: 12 }}>{photo.reason}</Typography.Text>}
      {ignore.error && <QueryError error={ignore.error} title="Không đổi được trạng thái bỏ qua" />}
      {upload.error && <QueryError error={upload.error} title="Chưa upload được ảnh" />}
      {upload.data && <Notify type={upload.data.failed.length ? "warning" : "success"} title={`Đã upload ${upload.data.uploaded.length} ảnh`}
        description={upload.data.failed.map(([, reason]) => reason).join("; ")} eventKey={upload.submittedAt} />}
    </Flex>
  </Card>;
}
