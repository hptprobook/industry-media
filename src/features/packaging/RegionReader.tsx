import { useRef, useState, type PointerEvent } from "react";
import { Flex, Modal, Segmented, Spin, Typography } from "antd";
import { useLibraryThumbnail, usePackagingReadRegion } from "../../hooks/queries";
import { QueryError } from "../../components/QueryError";
import type { PackagingRegion } from "../../types/api";

type Point = { x: number; y: number };

const between = (a: Point, b: Point): PackagingRegion => ({
  x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), width: Math.abs(a.x - b.x), height: Math.abs(a.y - b.y),
});
const percent = (value: number) => `${value * 100}%`;

/** The photo enlarged: drag a box around the order code and the text in it is read. */
export function RegionReader({ mediaId, onRead, onClose }: { mediaId: string; onRead: (text: string) => void; onClose: () => void }) {
  const picture = useLibraryThumbnail(mediaId).data;
  const read = usePackagingReadRegion();
  const [zoom, setZoom] = useState(1);
  const [box, setBox] = useState<PackagingRegion | null>(null);
  const start = useRef<Point | null>(null);
  const at = (event: PointerEvent<HTMLDivElement>): Point => {
    const frame = event.currentTarget.getBoundingClientRect();
    const within = (value: number) => Math.min(1, Math.max(0, value));
    return { x: within((event.clientX - frame.left) / frame.width), y: within((event.clientY - frame.top) / frame.height) };
  };
  const finish = (event: PointerEvent<HTMLDivElement>) => {
    if (!start.current) return;
    const region = between(start.current, at(event));
    start.current = null;
    // A plain click is not a box.
    if (region.width < 0.01 || region.height < 0.005) { setBox(null); return; }
    setBox(region);
    read.mutate({ mediaId, region }, { onSuccess: (text) => { onRead(text); onClose(); } });
  };
  return <Modal open title="Khoanh mã đơn" footer={null} width="90vw" style={{ top: 24 }} onCancel={onClose}>
    <Flex vertical gap={8}>
      <Flex align="center" justify="space-between" gap={12} wrap>
        <Typography.Text type="secondary">Kéo chuột thành khung quanh mã đơn, thả ra để đọc.</Typography.Text>
        <Segmented aria-label="Phóng to" value={zoom} onChange={setZoom} options={[1, 2, 3].map((value) => ({ value, label: `${value}×` }))} />
      </Flex>
      {read.error && <QueryError error={read.error} title="Chưa đọc được mã" />}
      <Spin spinning={read.isPending}>
        <div style={{ maxHeight: "70vh", overflow: "auto" }}>
          {picture ? <div data-testid="region-frame" style={{ position: "relative", width: percent(zoom), cursor: "crosshair", userSelect: "none", touchAction: "none" }}
            onPointerDown={(event) => {
              if (read.isPending) return;
              event.preventDefault();
              event.currentTarget.setPointerCapture?.(event.pointerId);
              start.current = at(event);
              setBox(null);
            }}
            onPointerMove={(event) => { if (start.current) setBox(between(start.current, at(event))); }}
            onPointerUp={finish}>
            <img src={picture} alt="Ảnh cần đọc mã" draggable={false} style={{ display: "block", width: "100%" }} />
            {box && <div style={{ position: "absolute", left: percent(box.x), top: percent(box.y), width: percent(box.width), height: percent(box.height),
              border: "2px solid #1677ff", background: "rgba(22, 119, 255, 0.15)", pointerEvents: "none" }} />}
          </div> : <Spin aria-label="Đang tải ảnh" />}
        </div>
      </Spin>
    </Flex>
  </Modal>;
}
