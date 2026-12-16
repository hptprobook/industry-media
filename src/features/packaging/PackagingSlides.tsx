import { useState } from "react";
import { Alert, Button, Empty, Flex, Input, Modal, Spin, Typography } from "antd";
import { ArrowLeftOutlined, ArrowRightOutlined, EyeInvisibleOutlined, UploadOutlined } from "@ant-design/icons";
import { usePackagingReadRegion, usePackagingSetIgnored, usePackagingUpload } from "../../hooks/queries";
import { QueryError } from "../../components/QueryError";
import { BoxPicker, ZoomPicker, type Quad } from "./RegionReader";
import type { PackagingAlbum, PackagingPhoto } from "../../types/api";

type Item = { album: PackagingAlbum; photo: PackagingPhoto };

/** One photo at a time: box the code, press Enter, and the next photo comes up once it is uploaded. */
export function PackagingSlides({ items, onClose }: { items: Item[]; onClose: () => void }) {
  // The photo on screen is kept here: the list drops it as soon as its upload starts.
  const [current, setCurrent] = useState<Item | null>(items[0] ?? null);
  const [passed, setPassed] = useState<Item[]>([]);
  const [handled, setHandled] = useState<string[]>([]);
  const [uploaded, setUploaded] = useState(0);
  const [zoom, setZoom] = useState(1);
  const id = (item: Item) => item.photo.mediaId;
  const waiting = items.filter((item) => !handled.includes(id(item)) && !passed.some((p) => id(p) === id(item))
    && (!current || id(item) !== id(current)));
  const next = waiting[0] ?? null;
  /** The photo on screen was uploaded or ignored; it does not come back. */
  const done = () => {
    if (current) setHandled([...handled, id(current)]);
    setCurrent(next);
  };
  const skip = () => {
    if (current) setPassed([...passed, current]);
    setCurrent(next);
  };
  const back = () => {
    const previous = passed.at(-1);
    if (!previous) return;
    setPassed(passed.slice(0, -1));
    setCurrent(previous);
  };
  return <Modal open title="Quét & upload liên tục" width="95vw" style={{ top: 16 }} footer={null} onCancel={onClose} maskClosable={false}>
    <Flex vertical gap={8}>
      <Flex align="center" justify="space-between" gap={12} wrap>
        <Typography.Text type="secondary">Đã upload {uploaded} · Còn {waiting.length + (current ? 1 : 0)} ảnh</Typography.Text>
        <ZoomPicker zoom={zoom} onChange={setZoom} />
      </Flex>
      {current ? <Slide key={id(current)} item={current} zoom={zoom} onUploaded={() => { setUploaded(uploaded + 1); done(); }} onIgnored={done}
        onBack={passed.length ? back : undefined} onSkip={skip} />
        : <Empty description="Đã xử lý hết ảnh trong danh sách"><Button type="primary" onClick={onClose}>Close</Button></Empty>}
    </Flex>
  </Modal>;
}

function Slide({ item: { album, photo }, zoom, onUploaded, onIgnored, onBack, onSkip }: {
  item: Item; zoom: number; onUploaded: () => void; onIgnored: () => void; onBack: (() => void) | undefined; onSkip: () => void;
}) {
  const [quad, setQuad] = useState<Quad | null>(null);
  const [code, setCode] = useState(photo.manualCode ?? photo.detectedCode ?? "");
  const read = usePackagingReadRegion();
  const upload = usePackagingUpload();
  const ignore = usePackagingSetIgnored();
  const busy = read.isPending || upload.isPending || ignore.isPending;
  const send = (orderCode: string) => upload.mutate({ albumKey: album.key, orderCode, mediaIds: [photo.mediaId] },
    { onSuccess: (result) => { if (result.uploaded.includes(photo.mediaId)) onUploaded(); } });
  const submit = () => { if (!busy && code.trim()) send(code.trim()); };
  const scan = (andUpload: boolean) => {
    if (!quad || busy) return;
    read.mutate({ mediaId: photo.mediaId, corners: quad }, { onSuccess: (text) => { setCode(text); if (andUpload) send(text); } });
  };
  const failed = upload.data?.failed.map(([, reason]) => reason).join("; ");
  return <Flex gap={16} align="start" wrap>
    <div style={{ flex: "1 1 360px", minWidth: 0 }}>
      <Spin spinning={read.isPending || upload.isPending} description={upload.isPending ? "Đang upload" : "Đang quét"}>
        <BoxPicker mediaId={photo.mediaId} zoom={zoom} quad={quad} onChange={setQuad} onEnter={() => scan(true)} disabled={busy} />
      </Spin>
    </div>
    <Flex vertical gap={8} style={{ width: 260 }}>
      <Typography.Text type="secondary">{album.chatTitle}</Typography.Text>
      <Typography.Text>Kéo khung quanh mã rồi nhấn <Typography.Text keyboard>Enter</Typography.Text> để quét và upload.</Typography.Text>
      <Button type="primary" block icon={<UploadOutlined />} disabled={!quad || busy} onClick={() => scan(true)}>Quét &amp; Upload</Button>
      <Button block disabled={!quad || busy} onClick={() => scan(false)}>Scan only</Button>
      <Input aria-label="Mã đơn đang xử lý" placeholder="Mã đơn" value={code} allowClear disabled={busy}
        onChange={(e) => setCode(e.target.value)} onPressEnter={submit} />
      <Button block icon={<UploadOutlined />} disabled={busy || !code.trim()} onClick={submit}>Upload mã này</Button>
      {read.error && <QueryError error={read.error} title="Chưa đọc được mã" />}
      {upload.error && <QueryError error={upload.error} title="Chưa upload được ảnh" />}
      {failed && <Alert type="error" title="Chưa upload được ảnh" description={failed} />}
      {ignore.error && <QueryError error={ignore.error} title="Không bỏ qua được ảnh" />}
      <Flex gap={8}>
        <Button block icon={<ArrowLeftOutlined />} disabled={busy || !onBack} onClick={onBack}>Trước</Button>
        <Button block icon={<ArrowRightOutlined />} iconPlacement="end" disabled={busy} onClick={onSkip}>Sau</Button>
      </Flex>
      <Button block icon={<EyeInvisibleOutlined />} disabled={busy}
        onClick={() => ignore.mutate({ albumKey: album.key, mediaIds: [photo.mediaId], ignored: true }, { onSuccess: onIgnored })}>Bỏ qua ảnh này</Button>
    </Flex>
  </Flex>;
}
