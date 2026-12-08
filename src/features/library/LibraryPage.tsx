import { useState } from "react";
import {
  App,
  Button,
  Card,
  Checkbox,
  Empty,
  Flex,
  Pagination,
  Segmented,
  Spin,
  Tag,
  Typography,
} from "antd";
import { DeleteOutlined } from "@ant-design/icons";
import { QueryError } from "../../components/QueryError";
import { MediaPreview } from "../../components/MediaPreview";
import {
  useLibrary,
  useLibraryDelete,
  useLibraryThumbnail,
} from "../../hooks/queries";
import { backend, toBackendError } from "../../services/backend";
import type { LibraryItem, LibraryKind } from "../../types/api";
import { formatBytes } from "../telegram/mediaLabels";

const KINDS: { value: LibraryKind; label: string }[] = [
  { value: "all", label: "Tất cả" },
  { value: "image", label: "Ảnh" },
  { value: "video", label: "Video" },
];

/** Downloaded photos and videos, with deleting one or many from this machine. */
export function LibraryPage() {
  const { message, modal } = App.useApp();
  const [kind, setKind] = useState<LibraryKind>("all");
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(24);
  const [selected, setSelected] = useState<ReadonlySet<string>>(new Set());
  const library = useLibrary({
    kind,
    limit: pageSize,
    offset: (page - 1) * pageSize,
  });
  const remove = useLibraryDelete();
  const items = library.data?.items ?? [];
  const total = library.data?.total ?? 0;

  const toggle = (ids: string[], on: boolean) =>
    setSelected((current) => {
      const next = new Set(current);
      for (const id of ids) {
        if (on) next.add(id);
        else next.delete(id);
      }
      return next;
    });

  const selectAll = () =>
    backend
      .libraryIds(kind)
      .then((ids) => setSelected(new Set(ids)))
      .catch((e) => void message.error(toBackendError(e).message));

  const confirmDelete = (ids: string[]) =>
    modal.confirm({
      title: `Xoá ${ids.length} ảnh/video khỏi máy này?`,
      content:
        "File bị xoá hẳn, không vào Thùng rác, và không được tải lại. Kết quả nhận diện và đơn đã gán cho các file này cũng mất. Tin nhắn trên Telegram vẫn còn.",
      okText: "Xoá",
      okButtonProps: { danger: true },
      cancelText: "Huỷ",
      onOk: async () => {
        try {
          const result = await remove.mutateAsync(ids);
          toggle(ids, false);
          // The page may now be past the end.
          setPage((p) =>
            Math.min(
              p,
              Math.max(1, Math.ceil((total - result.deleted) / pageSize)),
            ),
          );
          if (result.failed)
            void message.warning(
              `Đã xoá ${result.deleted}, không xoá được ${result.failed} file`,
            );
          else void message.success(`Đã xoá ${result.deleted} file`);
        } catch (e) {
          void message.error(toBackendError(e).message);
        }
      },
    });

  const pageIds = items.map((i) => i.id);
  const pageSelected = pageIds.filter((id) => selected.has(id)).length;

  return (
    <Flex vertical gap={16}>
      <Typography.Title level={3} style={{ margin: 0 }}>
        Ảnh & video
      </Typography.Title>
      <Card className="library-toolbar">
        <Flex vertical gap={12}>
          <Flex gap={12} wrap align="center">
            <Segmented<LibraryKind>
              options={KINDS}
              value={kind}
              onChange={(value) => {
                setKind(value);
                setPage(1);
                setSelected(new Set());
              }}
            />
            <Typography.Text type="secondary">
              {total} file · {formatBytes(library.data?.totalBytes ?? 0)}
            </Typography.Text>
          </Flex>
          <Flex gap={12} wrap align="center">
            <Checkbox
              checked={pageIds.length > 0 && pageSelected === pageIds.length}
              indeterminate={pageSelected > 0 && pageSelected < pageIds.length}
              disabled={pageIds.length === 0}
              onChange={(e) => toggle(pageIds, e.target.checked)}
            >
              Chọn cả trang
            </Checkbox>
            <Button disabled={total === 0} onClick={() => void selectAll()}>
              Chọn tất cả ({total})
            </Button>
            <Button
              disabled={selected.size === 0}
              onClick={() => setSelected(new Set())}
            >
              Bỏ chọn
            </Button>
            <Button
              danger
              type="primary"
              icon={<DeleteOutlined />}
              disabled={selected.size === 0}
              loading={remove.isPending}
              onClick={() => confirmDelete([...selected])}
            >
              Xoá đã chọn ({selected.size})
            </Button>
          </Flex>
        </Flex>
      </Card>
      {library.error && (
        <QueryError
          error={library.error}
          title="Không đọc được danh sách ảnh/video"
        />
      )}
      {library.isLoading && <Spin />}
      {library.data && total === 0 && (
        <Empty description="Chưa có ảnh/video nào" />
      )}
      <div
        style={{
          display: "grid",
          gridTemplateColumns: "repeat(auto-fill, minmax(200px, 1fr))",
          gap: 12,
        }}
      >
        {items.map((item) => (
          <Tile
            key={item.id}
            item={item}
            checked={selected.has(item.id)}
            onCheck={(on) => toggle([item.id], on)}
            onDelete={() => confirmDelete([item.id])}
          />
        ))}
      </div>
      {total > 0 && (
        <Pagination
          align="end"
          current={page}
          pageSize={pageSize}
          total={total}
          showSizeChanger
          pageSizeOptions={[24, 48, 96]}
          onChange={(next, size) => {
            setPage(size === pageSize ? next : 1);
            setPageSize(size);
          }}
        />
      )}
    </Flex>
  );
}

interface TileProps {
  item: LibraryItem;
  checked: boolean;
  onCheck: (checked: boolean) => void;
  onDelete: () => void;
}

function Tile({ item, checked, onCheck, onDelete }: TileProps) {
  const thumbnail = useLibraryThumbnail(item.id);
  const video = item.mimeType.startsWith("video/");
  const date = new Date(item.messageDate).toLocaleString("vi-VN");
  return (
    <Card size="small" style={checked ? { borderColor: "#1677ff" } : {}}>
      <Flex vertical gap={6}>
        <Flex
          justify="center"
          align="center"
          style={{ height: 180, background: "#fafafa" }}
        >
          {thumbnail.isLoading ? (
            <Spin />
          ) : (
            <MediaPreview
              mediaId={item.id}
              mimeType={item.mimeType}
              picture={thumbnail.data ?? null}
              label={`${video ? "video" : "Ảnh"} ${date}`}
              width="100%"
              height={180}
              fit="contain"
            />
          )}
        </Flex>
        <Flex justify="space-between" align="center">
          <Checkbox
            checked={checked}
            onChange={(e) => onCheck(e.target.checked)}
            aria-label={`Chọn ${date}`}
          >
            {date}
          </Checkbox>
          <Button
            type="text"
            danger
            size="small"
            icon={<DeleteOutlined />}
            aria-label={`Xoá ${date}`}
            onClick={onDelete}
          />
        </Flex>
        <Typography.Text
          type="secondary"
          ellipsis={{ tooltip: item.caption || item.chatTitle }}
        >
          {item.chatTitle} · {formatBytes(item.fileSize)}
          {item.caption && ` · ${item.caption}`}
        </Typography.Text>
        {(video || item.confirmed) && (
          <Flex>
            {video && <Tag>Video</Tag>}
            {item.confirmed && <Tag color="green">Đã gán đơn</Tag>}
          </Flex>
        )}
      </Flex>
    </Card>
  );
}
