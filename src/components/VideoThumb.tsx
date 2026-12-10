import { useEffect, useState } from "react";
import { Alert, Flex, Modal, Spin } from "antd";
import { PlayCircleFilled } from "@ant-design/icons";
import { backend, toBackendError } from "../services/backend";

interface Props {
  mediaId: string;
  mimeType: string;
  /** Still frame; null when none could be made. */
  picture: string | null;
  /** Names the video for screen readers. */
  label: string;
  width: number | string;
  height: number;
  onOpen?: () => void;
}

/** A video's still frame with a play button over it, so it is told apart from a photo; opens the player. */
export function VideoThumb({
  mediaId,
  mimeType,
  picture,
  label,
  width,
  height,
  onOpen,
}: Props) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button
        type="button"
        aria-label={`Phát ${label}`}
        onClick={() => onOpen ? onOpen() : setOpen(true)}
        style={{
          position: "relative",
          width,
          height,
          padding: 0,
          border: 0,
          background: "#222",
          cursor: "pointer",
        }}
      >
        {picture && (
          <img
            src={picture}
            alt=""
            style={{ width: "100%", height: "100%", objectFit: "cover" }}
          />
        )}
        <PlayCircleFilled
          style={{
            position: "absolute",
            top: "50%",
            left: "50%",
            transform: "translate(-50%, -50%)",
            fontSize: 24,
            opacity: 0.3,
            color: "#fff",
            filter: "drop-shadow(0 0 6px rgba(0, 0, 0, 0.6))",
          }}
        />
      </button>
      {!onOpen && <Modal
        open={open}
        onCancel={() => setOpen(false)}
        footer={null}
        destroyOnHidden
        title={label}
        width={960}
      >
        <VideoPlayer key={mediaId} mediaId={mediaId} mimeType={mimeType} label={label} />
      </Modal>}
    </>
  );
}

/** Loads the file only while the player is open, and frees it when closed. */
export function VideoPlayer({ mediaId, mimeType, label }: { mediaId: string; mimeType: string; label: string }) {
  const [url, setUrl] = useState<string>();
  const [failed, setFailed] = useState<string>();
  useEffect(() => {
    let created: string | undefined;
    let closed = false;
    backend.libraryVideo(mediaId).then(
      (bytes) => {
        if (closed) return;
        created = URL.createObjectURL(new Blob([bytes], { type: mimeType }));
        setUrl(created);
      },
      (error: unknown) => !closed && setFailed(toBackendError(error).message),
    );
    return () => {
      closed = true;
      if (created) URL.revokeObjectURL(created);
    };
  }, [mediaId, mimeType]);

  if (failed)
    return (
      <Alert type="error" title="Không mở được video" description={failed} />
    );
  if (!url) {
    return (
      <Flex justify="center" style={{ padding: 48 }}>
        <Spin />
      </Flex>
    );
  }
  return (
    <video
      src={url}
      aria-label={label}
      controls
      autoPlay
      style={{ width: "100%", maxHeight: "80vh", background: "#000" }}
      onError={() => setFailed("Máy không phát được định dạng này")}
    />
  );
}
