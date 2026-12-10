import { MediaGallery } from "../../components/MediaGallery";
import { useState } from "react";
import { Button, Card, Checkbox, Empty, Flex, Input, Pagination, Progress, Segmented, Switch, Tag, Tooltip, Typography } from "antd";
import { EyeInvisibleOutlined, ReloadOutlined, SettingOutlined, UndoOutlined, UploadOutlined } from "@ant-design/icons";
import { useConfig, useUpdateConfig, usePackagingAlbums, usePackagingScan, usePackagingUpload, usePackagingSetIgnored, useLibraryThumbnail, useTelegramMonitorStatus } from "../../hooks/queries";
import { MediaPreview } from "../../components/MediaPreview";
import { Notify } from "../../components/Notify";
import { QueryError } from "../../components/QueryError";
import { useNavigate } from "../../app/navigation";
import type { PackagingAlbum, PackagingOverview, PackagingPhoto, PackagingQueued } from "../../types/api";

const phases: Record<string, string> = { scanning: "Đang đọc mã đơn", uploading: "Đang upload", waiting: "Chờ tải ảnh", stopped: "Đã dừng", done: "Xong lượt", error: "Có lỗi" };

export function PackagingPage() {
  const [filter, setFilter] = useState("review");
  const [page, setPage] = useState(1);
  const config = useConfig();
  const update = useUpdateConfig();
  const scan = usePackagingScan();
  const list = usePackagingAlbums(filter, page);
  const monitor = useTelegramMonitorStatus();
  const navigate = useNavigate();
  const status = list.data?.status;
  const queue = list.data?.queue ?? [];
  const automatic = config.data?.packagingAutoUploadEnabled ?? false;
  const groups = monitor.data?.chats.filter((c) => c.workflow === "packaging").length ?? 0;
  return <Flex vertical gap={16}>
    <Flex align="center" justify="space-between" gap={12} wrap>
      <Typography.Title level={3} style={{ margin: 0 }}>Ảnh đóng gói</Typography.Title>
      <Flex align="center" gap={12} wrap>
        <Flex align="center" gap={8}>
          <Switch aria-label="Tự động upload ảnh đóng gói" checked={automatic} loading={update.isPending}
            disabled={!config.data || (!automatic && groups === 0)}
            onChange={(checked) => update.mutate({ packagingAutoUploadEnabled: checked, ...(checked && { dryRun: false }) })} />
          <Typography.Text strong>Tự động upload</Typography.Text>
        </Flex>
        <Button icon={<ReloadOutlined />} loading={scan.isPending} disabled={status?.running ?? false} onClick={() => scan.mutate()}>Quét lại</Button>
        <Button icon={<SettingOutlined />} type={monitor.data && groups === 0 ? "primary" : "default"} onClick={() => navigate("telegram")}>Chọn group</Button>
      </Flex>
    </Flex>
    <Flex align="center" justify="space-between" gap={12} wrap>
      <Segmented value={filter} options={[{ value: "review", label: "Cần xử lý" }, { value: "ignored", label: "Đã bỏ qua" }]}
        onChange={(value) => { setFilter(value); setPage(1); }} />
      <Flex align="center" gap={4} wrap>
        {status?.phase && <Tag color={status.running ? "processing" : status.phase === "error" ? "error" : "default"}>{phases[status.phase] ?? status.phase}</Tag>}
        {!!status?.uploaded && <Tag color="success">Đã upload {status.uploaded}</Tag>}
        {!!status?.held && <Tag color="warning">Giữ lại {status.held}</Tag>}
      </Flex>
    </Flex>
    {status && status.total > 0 && <PassProgress status={status} automatic={automatic} />}
    {status?.message && <Typography.Text type="warning">{status.message}</Typography.Text>}
    {list.error && <QueryError error={list.error} title="Không đọc được album đóng gói" />}
    {config.error && <QueryError error={config.error} title="Không đọc được cấu hình" />}
    {update.error && <QueryError error={update.error} title="Không đổi được chế độ tự động" />}
    {scan.error && <QueryError error={scan.error} title="Không xếp được lượt quét" />}
    {queue.length > 0 && <ManualQueue items={queue} />}
    {list.data?.albums.items.map((album) => <AlbumCard key={album.key} album={album} queue={queue} onChanged={() => setPage(1)} />)}
    {list.data?.albums.items.length === 0 && <Empty description={monitor.data && groups === 0 ? "Chưa chọn group đóng gói" : "Không có ảnh"} />}
    {(list.data?.albums.total ?? 0) > 10 && <Pagination current={page} pageSize={10} total={list.data?.albums.total ?? 0} showSizeChanger={false} onChange={setPage} />}
  </Flex>;
}

/** Reading and uploading of the current (or last) pass, which run side by side. */
function PassProgress({ status, automatic }: { status: PackagingOverview["status"]; automatic: boolean }) {
  return <Card size="small" role="region" aria-label="Tiến độ">
    <Flex vertical gap={4}>
      <ProgressRow label="Quét mã" done={status.scanned} total={status.total} running={status.running} />
      {(automatic || status.ready > 0) && <ProgressRow label="Upload" done={status.uploaded} failed={status.failed} total={status.ready} running={status.running} />}
    </Flex>
  </Card>;
}

function ProgressRow({ label, done, failed = 0, total, running }: { label: string; done: number; failed?: number; total: number; running: boolean }) {
  const finished = done + failed;
  const percent = total ? Math.floor((finished * 100) / total) : 0;
  return <Flex align="center" gap={12}>
    <Typography.Text strong style={{ width: 72 }}>{label}</Typography.Text>
    <Progress aria-label={label} style={{ flex: 1, margin: 0 }} percent={percent}
      status={failed ? "exception" : percent === 100 ? "success" : running ? "active" : "normal"} />
    <Typography.Text style={{ minWidth: 130, textAlign: "right" }}>{finished}/{total} ảnh{failed ? ` · lỗi ${failed}` : ""}</Typography.Text>
  </Flex>;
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

function AlbumCard({ album, queue, onChanged }: { album: PackagingAlbum; queue: PackagingQueued[]; onChanged: () => void }) {
  const [typed, setTyped] = useState<string | null>(null);
  const [selected, setSelected] = useState<Set<string> | null>(null);
  const upload = usePackagingUpload();
  const ignore = usePackagingSetIgnored();
  // Automatic running does not lock anything here.
  const working = upload.isPending || ignore.isPending;
  const queued = (mediaId: string) => queue.find((q) => q.mediaId === mediaId);
  const setIgnored = (mediaIds: string[], ignored: boolean) => ignore.mutate({ albumKey: album.key, mediaIds, ignored }, { onSuccess: () => { setSelected(new Set(ids.filter((id) => !mediaIds.includes(id)))); onChanged(); } });
  const eligible = album.photos.filter((p) => p.downloadStatus === "completed" && p.state !== "uploaded" && !p.ignored && !queued(p.mediaId));
  const codes = [...new Set(eligible.flatMap((p) => p.manualCode ?? p.detectedCode ?? []))];
  const code = typed ?? (codes.length === 1 ? (codes[0] ?? "") : "");
  const ids = eligible.filter((p) => selected === null || selected.has(p.mediaId)).map((p) => p.mediaId);
  const canUpload = !working && album.monitored && !!code.trim() && ids.length > 0;
  const submit = () => { if (canUpload) upload.mutate({ albumKey: album.key, orderCode: code.trim(), mediaIds: ids }); };
  const change = (id: string, checked: boolean) => {
    const next = new Set(selected ?? eligible.map((p) => p.mediaId));
    if (checked) next.add(id); else next.delete(id);
    setSelected(next);
  };
  return <MediaGallery title={`Album đóng gói ${album.chatTitle}`} items={album.photos}><Card size="small" title={<Flex gap={8} align="center" wrap><span>{album.chatTitle}</span><Typography.Text type="secondary">{album.messageDate}</Typography.Text>{!album.monitored && <Tag>Group đã dừng theo dõi</Tag>}</Flex>}>
    <Flex vertical gap={12}>
      <Flex gap={12} wrap>{album.photos.map((photo) => <Photo key={photo.mediaId} photo={photo}
        checked={ids.includes(photo.mediaId)} disabled={working || !eligible.includes(photo)}
        actionDisabled={ignore.isPending || photo.state === "uploaded" || !!queued(photo.mediaId)?.sending}
        onIgnore={() => setIgnored([photo.mediaId], !photo.ignored)}
        onChange={(checked) => change(photo.mediaId, checked)} />)}</Flex>
      {eligible.length > 0 && <Flex align="center" gap={8} wrap>
        <Input size="large" aria-label={`Mã đơn album ${album.key}`} placeholder="Mã đơn" value={code} allowClear
          style={{ flex: 1, minWidth: 220, maxWidth: 420 }} disabled={working} onChange={(e) => setTyped(e.target.value)} onPressEnter={submit} />
        <Button size="large" type="primary" icon={<UploadOutlined />} loading={upload.isPending} disabled={!canUpload} onClick={submit}>Upload ({ids.length})</Button>
        <Button size="large" disabled={working || ids.length === 0} loading={ignore.isPending}
          onClick={() => setIgnored(ids, true)}>Bỏ qua ({ids.length})</Button>
      </Flex>}
      {ignore.error && <QueryError error={ignore.error} title="Không đổi được trạng thái bỏ qua" />}
      {upload.error && <QueryError error={upload.error} title="Chưa upload được album" />}
      {upload.data && <Notify type={upload.data.failed.length ? "warning" : "success"} title={`Đã upload ${upload.data.uploaded.length} ảnh`}
        description={upload.data.failed.map(([, reason]) => reason).join("; ")} eventKey={upload.submittedAt} />}
    </Flex>
  </Card></MediaGallery>;
}

function Photo({ photo, checked, disabled, actionDisabled, onIgnore, onChange }: { photo: PackagingPhoto; checked: boolean; disabled: boolean; actionDisabled: boolean; onIgnore: () => void; onChange: (checked: boolean) => void }) {
  const picture = useLibraryThumbnail(photo.mediaId).data ?? null;
  const code = photo.manualCode ?? photo.detectedCode;
  return <Flex vertical gap={6} style={{ width: 180 }}>
    <MediaPreview mediaId={photo.mediaId} mimeType={photo.mimeType} picture={picture} label="Ảnh đóng gói" width={180} height={180} fit="contain" />
    <Flex align="center" justify="space-between" gap={4}>
      <Checkbox aria-label="Chọn ảnh" checked={checked} disabled={disabled} onChange={(e) => onChange(e.target.checked)}>
        {code ? <Typography.Text code>{code}</Typography.Text> : <Typography.Text type="secondary">Chưa có mã</Typography.Text>}
      </Checkbox>
      {photo.state !== "uploaded" && <Tooltip title={photo.ignored ? "Khôi phục ảnh" : "Bỏ qua ảnh"}>
        <Button size="small" type="text" aria-label={photo.ignored ? "Khôi phục ảnh" : "Bỏ qua ảnh"}
          icon={photo.ignored ? <UndoOutlined /> : <EyeInvisibleOutlined />} disabled={actionDisabled} onClick={onIgnore} />
      </Tooltip>}
    </Flex>
    {photo.downloadStatus !== "completed" && <Tag>Đang chờ tải ảnh</Tag>}
    {photo.reason && <Typography.Text type="warning" ellipsis={{ tooltip: photo.reason }} style={{ fontSize: 12 }}>{photo.reason}</Typography.Text>}
  </Flex>;
}
