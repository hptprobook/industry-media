import { createContext, useContext, useEffect, useRef, useState, type ReactNode } from "react";
import { Alert, Flex, Image, Spin } from "antd";
import { CloseOutlined } from "@ant-design/icons";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { backend, toBackendError } from "../services/backend";
import { VideoPlayer } from "./VideoThumb";

export interface GalleryItem {
  mediaId: string;
  mimeType: string;
  label?: string;
  picture?: string | null;
}

const Context = createContext<((mediaId: string) => void) | null>(null);
export const useMediaGallery = () => useContext(Context);
const PLACEHOLDER = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='960' height='640'/%3E";

/** A mixed photo/video viewer. IDs keep the current file stable when the list is expanded. */
export function MediaGallery({ items, title, loadItems, children }: {
  items: GalleryItem[];
  title: string;
  loadItems?: () => Promise<GalleryItem[]>;
  children: ReactNode;
}) {
  const [activeId, setActiveId] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<GalleryItem[] | null>(null);
  const [loadingList, setLoadingList] = useState(false);
  const [listError, setListError] = useState<string>();
  const request = useRef(0);
  useEffect(() => () => { request.current += 1; }, []);
  const client = useQueryClient();
  const files = [...new Map((expanded ?? items).map((item) => [item.mediaId, item])).values()];
  const current = files.findIndex((item) => item.mediaId === activeId);
  const active = files[current];
  const open = !!active;
  const thumbnail = useQuery({
    queryKey: ["library", "thumbnail", active?.mediaId ?? ""],
    queryFn: () => backend.libraryThumbnail(active?.mediaId ?? ""),
    enabled: open && !active?.picture && !active?.mimeType.startsWith("video/"),
    staleTime: Infinity,
  });
  const close = () => {
    request.current += 1;
    setActiveId(null);
    setExpanded(null);
    setLoadingList(false);
  };
  const show = (mediaId: string) => {
    if (!items.some((item) => item.mediaId === mediaId)) return;
    const id = ++request.current;
    setExpanded(null);
    setListError(undefined);
    setActiveId(mediaId);
    setLoadingList(!!loadItems);
    if (loadItems) {
      void loadItems().then((loaded) => {
        if (request.current !== id) return;
        if (loaded.some((item) => item.mediaId === mediaId)) setExpanded(loaded);
        else setListError("File đang xem không còn trong thư viện");
      }, (error: unknown) => {
        if (request.current === id) setListError(toBackendError(error).message);
      }).finally(() => { if (request.current === id) setLoadingList(false); });
    }
  };
  const source = (item: GalleryItem) => item.picture || (item.mediaId === active?.mediaId ? thumbnail.data : null) || client.getQueryData<string | null>(["library", "thumbnail", item.mediaId]) || PLACEHOLDER;
  return <Context.Provider value={show}>
    {children}
    <Image.PreviewGroup
      items={files.map((item, index) => ({ src: source(item), alt: item.label ?? `${title} · File ${index + 1}` }))}
      preview={{
        open,
        current: Math.max(0, current),
        onOpenChange: (value) => { if (!value) close(); },
        onChange: (index) => setActiveId(files[index]?.mediaId ?? null),
        closeIcon: <CloseOutlined aria-label="Đóng xem media" />,
        imageRender: (node) => {
          if (!open || !active) return null;
          if (active.mimeType.startsWith("video/")) return <div style={{ width: "min(960px, 80vw)", pointerEvents: "auto" }}>
            <VideoPlayer key={active.mediaId} mediaId={active.mediaId} mimeType={active.mimeType} label={active.label ?? title} />
          </div>;
          if (thumbnail.isFetching && source(active) === PLACEHOLDER) return <Spin aria-label="Đang tải ảnh" />;
          if (source(active) === PLACEHOLDER) return <Alert type="error" title="Không mở được ảnh" description={thumbnail.error ? toBackendError(thumbnail.error).message : "Không có ảnh xem trước"} />;
          return node;
        },
        actionsRender: (node, info) => <GalleryActions open={open} onActive={info.actions.onActive}
          label={`${title} · ${current + 1}/${files.length}`} loadingList={loadingList} error={listError}>
          {active?.mimeType.startsWith("video/") ? null : node}
        </GalleryActions>,
      }}
    />
  </Context.Provider>;
}

function GalleryActions({ open, onActive, label, loadingList, error, children }: {
  open: boolean; onActive: (offset: number) => void; label: string; loadingList: boolean;
  error: string | undefined; children: ReactNode;
}) {
  useEffect(() => {
    if (!open) return;
    const navigate = (event: KeyboardEvent) => {
      if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
      // One handler controls navigation, including when the video has focus. Prevent native seek
      // and the image viewer's second key handler from also consuming the same key.
      event.stopImmediatePropagation();
      const target = event.target;
      if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey ||
        (target instanceof HTMLElement && (target.matches("input,textarea,select") || target.isContentEditable))) return;
      event.preventDefault();
      onActive(event.key === "ArrowLeft" ? -1 : 1);
    };
    window.addEventListener("keydown", navigate, true);
    return () => window.removeEventListener("keydown", navigate, true);
  }, [open, onActive]);
  if (!open) return null;
  return <Flex vertical gap={4} align="center" style={{ color: "#fff" }}>
    <span aria-live="polite">{label}</span>
    {loadingList && <span>Đang tải danh sách…</span>}
    {error && <span role="alert">{error}</span>}
    <span>← →: trước/sau · Esc: đóng</span>
    {children}
  </Flex>;
}
