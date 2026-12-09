import { useState } from "react";
import { Button, Card, Checkbox, Empty, Flex, Input, Pagination, Segmented, Switch, Tag, Typography } from "antd";
import { ReloadOutlined, UploadOutlined } from "@ant-design/icons";
import { useConfig, useUpdateConfig, usePackagingAlbums, usePackagingScan, usePackagingUpload, usePackagingSetIgnored, useLibraryThumbnail, useTelegramMonitorStatus } from "../../hooks/queries";
import { MediaPreview } from "../../components/MediaPreview";
import { Notify } from "../../components/Notify";
import { QueryError } from "../../components/QueryError";
import { useNavigate } from "../../app/navigation";
import type { PackagingAlbum, PackagingPhoto } from "../../types/api";

const phases: Record<string, string> = { scanning: "Đang đọc OrderID", uploading: "Đang upload", waiting: "Chờ tải ảnh", stopped: "Đã dừng", done: "Xong lượt", error: "Có lỗi" };
const states = { pending: "Chưa quét", ready: "Đã đọc mã", review: "Cần xử lý", uploaded: "Đã upload" };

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
  const automatic = config.data?.packagingAutoUploadEnabled ?? false;
  const groups = monitor.data?.chats.filter((c) => c.workflow === "packaging").length ?? 0;
  return <Flex vertical gap={16}>
    <Typography.Title level={3} style={{ margin: 0 }}>Ảnh đóng gói</Typography.Title>
    <Card>
      <Flex vertical gap={12}>
        <Flex align="center" gap={8} wrap>
          <Switch aria-label="Tự động upload ảnh đóng gói" checked={automatic} loading={update.isPending}
            disabled={!config.data || (!automatic && groups === 0)}
            onChange={(checked) => update.mutate({ packagingAutoUploadEnabled: checked, ...(checked && { dryRun: false }) })} />
          <Typography.Text strong>Tự động đọc OrderID và upload</Typography.Text>
          {status?.phase && <Tag color={status.running ? "processing" : status.phase === "error" ? "error" : "default"}>{phases[status.phase] ?? status.phase}</Tag>}
          <Button icon={<ReloadOutlined />} loading={scan.isPending} disabled={status?.running ?? false} onClick={() => scan.mutate()}>Quét lại</Button>
          <Button onClick={() => navigate("telegram")}>Chọn group Telegram</Button>
        </Flex>
        <Typography.Text type="secondary">Chọn “Ảnh đóng gói” cho group tại Telegram và bật theo dõi. App đọc mã ở dòng OrderID, tìm đúng đơn trong Đóng gói/Vận chuyển rồi upload ảnh; giữ nguyên trạng thái, không yêu cầu video.</Typography.Text>
        <Typography.Text type="secondary">Không đọc ra mã, không tìm thấy đơn hoặc upload lỗi: giữ lại theo album bên dưới. Tắt công tắc dừng trước ảnh tiếp theo; ảnh đã gửi không bị gửi lại.</Typography.Text>
        {groups === 0 && <Typography.Text>Chưa có group đóng gói đang theo dõi.</Typography.Text>}
        {status && <Typography.Text>Đã quét {status.scanned} ảnh · Upload {status.uploaded} · Giữ lại {status.held}</Typography.Text>}
        {status?.message && <Typography.Text type="warning">{status.message}</Typography.Text>}
      </Flex>
    </Card>
    {list.error && <QueryError error={list.error} title="Không đọc được album đóng gói" />}
    {config.error && <QueryError error={config.error} title="Không đọc được cấu hình" />}
    {update.error && <QueryError error={update.error} title="Không đổi được chế độ tự động" />}
    {scan.error && <QueryError error={scan.error} title="Không xếp được lượt quét" />}
    <Segmented value={filter} options={[{ value: "review", label: "Cần xử lý" }, { value: "uploaded", label: "Đã upload" }, { value: "ignored", label: "Đã bỏ qua" }, { value: "all", label: "Tất cả" }]}
      onChange={(value) => { setFilter(value); setPage(1); }} />
    {list.data?.albums.items.map((album) => <AlbumCard key={album.key} album={album} busy={status?.running ?? false} onChanged={() => setPage(1)} />)}
    {list.data?.albums.items.length === 0 && <Empty description="Không có album trong mục này." />}
    {(list.data?.albums.total ?? 0) > 10 && <Pagination current={page} pageSize={10} total={list.data?.albums.total ?? 0} showSizeChanger={false} onChange={setPage} />}
  </Flex>;
}

function AlbumCard({ album, busy, onChanged }: { album: PackagingAlbum; busy: boolean; onChanged: () => void }) {
  const [typed, setTyped] = useState<string | null>(null);
  const [selected, setSelected] = useState<Set<string> | null>(null);
  const upload = usePackagingUpload();
  const ignore = usePackagingSetIgnored();
  const working = busy || upload.isPending || ignore.isPending;
  const setIgnored = (mediaIds: string[], ignored: boolean) => ignore.mutate({ albumKey: album.key, mediaIds, ignored }, { onSuccess: () => { setSelected(new Set(ids.filter((id) => !mediaIds.includes(id)))); onChanged(); } });
  const eligible = album.photos.filter((p) => p.downloadStatus === "completed" && p.state !== "uploaded" && !p.ignored);
  const codes = [...new Set(eligible.flatMap((p) => p.manualCode ?? p.detectedCode ?? []))];
  const code = typed ?? (codes.length === 1 ? (codes[0] ?? "") : "");
  const ids = eligible.filter((p) => selected === null || selected.has(p.mediaId)).map((p) => p.mediaId);
  const change = (id: string, checked: boolean) => {
    const next = new Set(selected ?? eligible.map((p) => p.mediaId));
    if (checked) next.add(id); else next.delete(id);
    setSelected(next);
  };
  return <Card title={<Flex gap={8} align="center" wrap><span>{album.chatTitle}</span><Typography.Text type="secondary">{album.messageDate}</Typography.Text>{!album.monitored && <Tag>Group đã dừng theo dõi</Tag>}</Flex>}>
    <Flex vertical gap={12}>
      <Flex gap={12} wrap>{album.photos.map((photo) => <Photo key={photo.mediaId} photo={photo}
        checked={ids.includes(photo.mediaId)} disabled={working || !eligible.includes(photo)}
        actionDisabled={working || photo.state === "uploaded"}
        onIgnore={() => setIgnored([photo.mediaId], !photo.ignored)}
        onChange={(checked) => change(photo.mediaId, checked)} />)}</Flex>
      {eligible.length > 0 && <Flex align="center" gap={8} wrap>
        <Input aria-label={`Mã đơn album ${album.key}`} placeholder="Nhập mã đơn để upload thủ công" value={code}
          style={{ width: 300 }} disabled={working} onChange={(e) => setTyped(e.target.value)} />
        <Button type="primary" icon={<UploadOutlined />} loading={upload.isPending}
          disabled={working || !album.monitored || !code.trim() || ids.length === 0}
          onClick={() => upload.mutate({ albumKey: album.key, orderCode: code.trim(), mediaIds: ids })}>Upload ảnh đã chọn ({ids.length})</Button>
        <Button disabled={working || ids.length === 0} loading={ignore.isPending}
          onClick={() => setIgnored(ids, true)}>Bỏ qua đã chọn ({ids.length})</Button>
      </Flex>}
      {ignore.error && <QueryError error={ignore.error} title="Không đổi được trạng thái bỏ qua" />}
      {upload.error && <QueryError error={upload.error} title="Chưa upload được album" />}
      {upload.data && <Notify type={upload.data.failed.length ? "warning" : "success"} title={`Đã nhận ${upload.data.uploaded.length} ảnh đóng gói`}
        description={upload.data.failed.map(([, reason]) => reason).join("; ")} eventKey={upload.submittedAt} />}
    </Flex>
  </Card>;
}

function Photo({ photo, checked, disabled, actionDisabled, onIgnore, onChange }: { photo: PackagingPhoto; checked: boolean; disabled: boolean; actionDisabled: boolean; onIgnore: () => void; onChange: (checked: boolean) => void }) {
  const picture = useLibraryThumbnail(photo.mediaId).data ?? null;
  return <Flex vertical gap={6} style={{ width: 200 }}>
    <MediaPreview mediaId={photo.mediaId} mimeType={photo.mimeType} picture={picture} label="Ảnh đóng gói" width={200} height={180} fit="contain" />
    <Checkbox checked={checked} disabled={disabled} onChange={(e) => onChange(e.target.checked)}>Chọn ảnh</Checkbox>
    {photo.state !== "uploaded" && <Button size="small" disabled={actionDisabled} onClick={onIgnore}>{photo.ignored ? "Khôi phục ảnh" : "Bỏ qua ảnh"}</Button>}
    <Tag color={photo.state === "uploaded" ? "success" : photo.state === "review" ? "warning" : "default"}>{photo.ignored ? "Đã bỏ qua" : states[photo.state]}</Tag>
    <Typography.Text code>{photo.manualCode ?? photo.detectedCode ?? "Chưa đọc được mã"}</Typography.Text>
    {photo.downloadStatus !== "completed" && <Typography.Text type="secondary">Tải ảnh: {photo.downloadStatus}</Typography.Text>}
    {photo.reason && <Typography.Text type="warning">{photo.reason}</Typography.Text>}
  </Flex>;
}
