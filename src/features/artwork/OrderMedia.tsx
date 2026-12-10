import { MediaGallery } from "../../components/MediaGallery";
import { Button, Flex, Typography } from "antd";
import { UploadOutlined } from "@ant-design/icons";
import { QueryError } from "../../components/QueryError";
import { MediaPreview } from "../../components/MediaPreview";
import {
  useAlbumAssign,
  useLibraryThumbnail,
  useOrderMedia,
} from "../../hooks/queries";
import type { MediaRef } from "../../types/api";
import { useUploadQueue } from "../upload/UploadQueue";

const SIZE = 160;

/** What the order has been given, what else came in the same Telegram group, and the way to upload. */
export function OrderMedia({
  subBarcode,
  pwOrderId,
}: {
  subBarcode: string;
  pwOrderId: string;
}) {
  const { data, error, isFetching } = useOrderMedia(pwOrderId);
  const queue = useUploadQueue();
  const queued = queue.active(pwOrderId);
  const assign = useAlbumAssign();
  if (error)
    return <QueryError error={error} title="Không đọc được media của đơn" />;
  if (!data || data.assigned.length === 0) return null;
  const { assigned, siblings } = data;
  const add = (files: MediaRef[]) =>
    assign.mutate({ subBarcode, mediaIds: files.map((f) => f.mediaId) });
  return (
    <MediaGallery title={`Media đơn ${pwOrderId}`} items={[...assigned, ...siblings]}>
    <Flex vertical gap={12} className="order-media-strip">
      {assign.error && (
        <QueryError error={assign.error} title="Không lưu được" />
      )}
      <Flex gap={12} align="center" wrap>
        <Typography.Text strong>
          Media của đơn ({assigned.length})
        </Typography.Text>
        <Button
          type="primary"
          icon={<UploadOutlined />}
          // While the list is being read again it may miss a file just chosen.
          disabled={assign.isPending || isFetching || !!queued}
          onClick={() =>
            queue.add(
              pwOrderId,
              assigned.map((f) => f.mediaId),
            )
          }
        >
          {queued ? "Đang trong hàng đợi" : "Upload đơn này"}
        </Button>
      </Flex>
      <Flex gap={12} wrap>
        {assigned.map((file) => (
          <Thumb
            key={file.mediaId}
            file={file}
            action="Bỏ"
            disabled={assign.isPending}
            onClick={() => assign.mutate({ mediaIds: [file.mediaId] })}
          />
        ))}
      </Flex>
      {siblings.length > 0 && (
        <>
          <Flex gap={12} align="center" wrap>
            <Typography.Text type="warning">
              Cùng nhóm Telegram, chưa gán ({siblings.length})
            </Typography.Text>
            <Button
              size="small"
              disabled={assign.isPending}
              onClick={() => add(siblings)}
            >
              Thêm hết vào đơn
            </Button>
          </Flex>
          <Flex gap={12} wrap>
            {siblings.map((file) => (
              <Thumb
                key={file.mediaId}
                file={file}
                action="Thêm"
                disabled={assign.isPending}
                onClick={() => add([file])}
              />
            ))}
          </Flex>
        </>
      )}
    </Flex>
    </MediaGallery>
  );
}

function Thumb({
  file,
  action,
  disabled,
  onClick,
}: {
  file: MediaRef;
  action: string;
  disabled: boolean;
  onClick: () => void;
}) {
  const picture = useLibraryThumbnail(file.mediaId).data ?? null;
  return (
    <Flex vertical gap={4} style={{ width: SIZE }}>
      <MediaPreview
        mediaId={file.mediaId}
        mimeType={file.mimeType}
        picture={picture}
        label={`${file.mimeType.startsWith("video/") ? "video" : "ảnh"} của đơn`}
        width={SIZE}
        height={SIZE}
      />
      <Button size="small" disabled={disabled} onClick={onClick}>
        {action}
      </Button>
    </Flex>
  );
}
