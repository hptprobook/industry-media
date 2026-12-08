import { Image } from "antd";
import { FileImageOutlined } from "@ant-design/icons";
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
  if (mimeType.startsWith("video/"))
    return (
      <VideoThumb
        mediaId={mediaId}
        mimeType={mimeType}
        picture={picture}
        label={label}
        width={width}
        height={height}
      />
    );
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
