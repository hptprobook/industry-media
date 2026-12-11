import { useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from "react";
import { Button, Flex, Modal, Segmented, Spin, Typography } from "antd";
import { UploadOutlined } from "@ant-design/icons";
import { useLibraryThumbnail, usePackagingReadRegion } from "../../hooks/queries";
import { QueryError } from "../../components/QueryError";
import type { PackagingPoint } from "../../types/api";

/** Corners go top-left, top-right, bottom-right, bottom-left; side i runs from corner i to the next. */
export type Quad = PackagingPoint[];
type Drag = { part: string; from: PackagingPoint; quad: Quad | null };

const within = (value: number, low = 0, high = 1) => Math.min(high, Math.max(low, value));
const percent = (value: number) => `${value * 100}%`;
const rectangle = (a: PackagingPoint, b: PackagingPoint): Quad => {
  const left = Math.min(a.x, b.x), right = Math.max(a.x, b.x), top = Math.min(a.y, b.y), bottom = Math.max(a.y, b.y);
  return [{ x: left, y: top }, { x: right, y: top }, { x: right, y: bottom }, { x: left, y: bottom }];
};
/** A new box from a drag, or the old one with a corner, a side or the whole of it moved. */
function dragged({ part, from, quad }: Drag, to: PackagingPoint): Quad {
  if (!quad || part === "new") return rectangle(from, to);
  const index = Number(part.slice(-1));
  const moving = part === "move" ? [0, 1, 2, 3] : part.startsWith("side") ? [index, (index + 1) % 4] : [index];
  // The moved corners stop together at the edge of the photo, so the shape is kept.
  const points = quad.filter((_, i) => moving.includes(i));
  const dx = within(to.x - from.x, -Math.min(...points.map((p) => p.x)), 1 - Math.max(...points.map((p) => p.x)));
  const dy = within(to.y - from.y, -Math.min(...points.map((p) => p.y)), 1 - Math.max(...points.map((p) => p.y)));
  return quad.map((point, i) => moving.includes(i) ? { x: point.x + dx, y: point.y + dy } : point);
}

const handle = (x: number, y: number, round: boolean): CSSProperties => ({
  position: "absolute", left: percent(x), top: percent(y), width: round ? 16 : 10, height: round ? 16 : 10,
  transform: "translate(-50%, -50%)", borderRadius: round ? "50%" : 2, background: "#fff", border: "2px solid #1677ff", cursor: "grab",
});

/** The photo with a box the user draws and adjusts around the order code; Enter submits it. */
export function BoxPicker({ mediaId, zoom, quad, onChange, onEnter, disabled }: {
  mediaId: string; zoom: number; quad: Quad | null; onChange: (quad: Quad) => void; onEnter: () => void; disabled: boolean;
}) {
  const picture = useLibraryThumbnail(mediaId).data;
  const drag = useRef<Drag | null>(null);
  const at = (event: PointerEvent<HTMLDivElement>): PackagingPoint => {
    const frame = event.currentTarget.getBoundingClientRect();
    return { x: within((event.clientX - frame.left) / frame.width), y: within((event.clientY - frame.top) / frame.height) };
  };
  const start = (event: PointerEvent<HTMLDivElement>) => {
    if (disabled) return;
    event.preventDefault();
    // Focus follows the box, so Enter reads it.
    event.currentTarget.focus();
    event.currentTarget.setPointerCapture?.(event.pointerId);
    const part = (event.target as Element).getAttribute("data-part");
    drag.current = { part: part ?? "new", from: at(event), quad };
  };
  const move = (event: PointerEvent<HTMLDivElement>) => {
    const current = drag.current;
    // A new box appears once the pointer has really moved, so a click keeps the old one.
    if (current && (current.part !== "new" || isBox(dragged(current, at(event))))) onChange(dragged(current, at(event)));
  };
  const finish = (event: PointerEvent<HTMLDivElement>) => {
    move(event);
    drag.current = null;
  };
  const key = (event: KeyboardEvent) => {
    if (event.key !== "Enter") return;
    event.preventDefault();
    onEnter();
  };
  // At 1× the whole photo fits the window; zoomed, it grows wider and scrolls.
  const fitted = zoom === 1;
  return <div style={{ maxHeight: "65vh", overflow: "auto" }}>
    {picture ? <div data-testid="region-frame" tabIndex={-1} onKeyDown={key} onPointerDown={start} onPointerMove={move} onPointerUp={finish}
      style={{ position: "relative", width: fitted ? "fit-content" : percent(zoom), margin: fitted ? "0 auto" : 0, cursor: "crosshair", userSelect: "none", touchAction: "none", outline: "none" }}>
      <img src={picture} alt="Ảnh cần đọc mã" draggable={false} style={fitted ? { display: "block", maxWidth: "100%", maxHeight: "65vh" } : { display: "block", width: "100%" }} />
      {quad && <>
        <svg viewBox="0 0 1 1" preserveAspectRatio="none" style={{ position: "absolute", inset: 0, width: "100%", height: "100%", pointerEvents: "none" }}>
          <polygon data-part="move" points={quad.map((p) => `${p.x},${p.y}`).join(" ")} fill="rgba(22, 119, 255, 0.15)" stroke="#1677ff" strokeWidth={2}
            vectorEffect="non-scaling-stroke" style={{ pointerEvents: "auto", cursor: "move" }} />
        </svg>
        {quad.map((point, i) => {
          const next = quad[(i + 1) % quad.length] ?? point;
          return <div key={`side${i}`} data-part={`side${i}`} style={handle((point.x + next.x) / 2, (point.y + next.y) / 2, false)} />;
        })}
        {quad.map((point, i) => <div key={`corner${i}`} data-part={`corner${i}`} data-testid={`corner${i}`} style={handle(point.x, point.y, true)} />)}
      </>}
    </div> : <Spin aria-label="Đang tải ảnh" />}
  </div>;
}

export function ZoomPicker({ zoom, onChange }: { zoom: number; onChange: (zoom: number) => void }) {
  return <Segmented aria-label="Phóng to" value={zoom} onChange={onChange} options={[1, 2, 3].map((value) => ({ value, label: `${value}×` }))} />;
}

export const BOX_HELP = "Kéo chuột quanh mã. Kéo góc tròn để chỉnh nghiêng, ô vuông để nới cạnh, kéo giữa khung để dời.";

/** The photo enlarged: box the order code, then read it into the field, or read and upload it. */
export function RegionReader({ mediaId, onRead, onReadAndUpload, onClose }: {
  mediaId: string; onRead: (text: string) => void; onReadAndUpload?: ((text: string) => void) | undefined; onClose: () => void;
}) {
  const read = usePackagingReadRegion();
  const [zoom, setZoom] = useState(1);
  const [quad, setQuad] = useState<Quad | null>(null);
  const scan = (then: (text: string) => void) => {
    if (!quad || read.isPending) return;
    read.mutate({ mediaId, corners: quad }, { onSuccess: (text) => { then(text); onClose(); } });
  };
  return <Modal open title="Khoanh mã đơn" width="90vw" style={{ top: 24 }} onCancel={onClose}
    footer={<Flex gap={8} justify="end">
      <Button type={onReadAndUpload ? "default" : "primary"} disabled={!quad} loading={read.isPending} onClick={() => scan(onRead)}>Quét (Enter)</Button>
      {onReadAndUpload && <Button type="primary" icon={<UploadOutlined />} disabled={!quad || read.isPending} onClick={() => scan(onReadAndUpload)}>Quét &amp; Upload</Button>}
    </Flex>}>
    <Flex vertical gap={8}>
      <Flex align="center" justify="space-between" gap={12} wrap>
        <Typography.Text type="secondary">{BOX_HELP} Nhấn Enter để quét.</Typography.Text>
        <ZoomPicker zoom={zoom} onChange={setZoom} />
      </Flex>
      {read.error && <QueryError error={read.error} title="Chưa đọc được mã" />}
      <Spin spinning={read.isPending}>
        <BoxPicker mediaId={mediaId} zoom={zoom} quad={quad} onChange={setQuad} onEnter={() => scan(onRead)} disabled={read.isPending} />
      </Spin>
    </Flex>
  </Modal>;
}

/** Whether a drag covered enough of the photo to be a box. */
function isBox([topLeft, , bottomRight]: Quad) {
  return !!topLeft && !!bottomRight && bottomRight.x - topLeft.x >= 0.01 && bottomRight.y - topLeft.y >= 0.005;
}
