import { Image } from "antd";
import { FileImageOutlined } from "@ant-design/icons";
import { useMediaGallery } from "./MediaGallery";
import { VideoThumb } from "./VideoThumb";

/** Same preview, video controls and empty frame in matching, review and the library. */
export function MediaPreview({
  mediaId,
  mimeType,
  picture,
  label,
  width,
  height,
  fit = "cover",
}: {
  mediaId: string;
  mimeType: string;
  picture: string | null;
  label: string;
  width: number | string;
  height: number;
  fit?: "cover" | "contain";
}) {
  const gallery = useMediaGallery();
  if (mimeType.startsWith("video/"))
    return (
      <VideoThumb
        mediaId={mediaId}
        mimeType={mimeType}
        picture={picture}
        label={label}
        width={width}
        height={height}
        {...(gallery && { onOpen: () => gallery(mediaId) })}
      />
    );
  if (gallery) return <button type="button" aria-label={`Xem ${label}`} onClick={() => gallery(mediaId)}
    style={{ width, height, border: 0, padding: 0, borderRadius: 5, overflow: "hidden", background: "#f5f5f5", cursor: "zoom-in" }}>
    {picture ? <img src={picture} alt={label} style={{ width: "100%", height: "100%", objectFit: fit }} /> : <FileImageOutlined />}
  </button>;
  if (picture)
    return (
      <Image
        width={width}
        height={height}
        src={picture}
        alt={label}
        style={{ objectFit: fit, borderRadius: 5 }}
      />
    );
  return (
    <div
      className="media-placeholder"
      style={{ width, height }}
      aria-label="Không có ảnh xem trước"
    >
      <FileImageOutlined />
    </div>
  );
}
