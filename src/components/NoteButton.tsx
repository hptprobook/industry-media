import { useState } from "react";
import { App, Button, Input, Modal, Tooltip } from "antd";
import { EditOutlined } from "@ant-design/icons";
import { useMutation } from "@tanstack/react-query";
import { backend, toBackendError } from "../services/backend";

/** A note on an order or a file, saved to the training notes file with what the app knows of it. */
export function NoteButton({
  subBarcode,
  mediaIds,
  title,
  compact = false,
}: {
  subBarcode?: string | undefined;
  mediaIds: string[];
  title: string;
  /** Icon only, for tight places such as media tiles. */
  compact?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [note, setNote] = useState("");
  const { message } = App.useApp();
  const save = useMutation({
    mutationFn: () => backend.artworkNoteAdd(subBarcode, mediaIds, note),
    onSuccess: (path) => {
      setOpen(false);
      setNote("");
      void message.success(`Đã ghi vào ${path}`, 8);
    },
    onError: (error) => void message.error(toBackendError(error).message, 8),
  });
  return (
    <>
      {compact ? (
        <Tooltip title="Ghi chú cho AI">
          <Button size="small" type="text" aria-label="Ghi chú" icon={<EditOutlined />} onClick={() => setOpen(true)} />
        </Tooltip>
      ) : (
        <Button size="small" icon={<EditOutlined />} onClick={() => setOpen(true)}>
          Ghi chú
        </Button>
      )}
      <Modal
        title={title}
        open={open}
        okText="Save"
        cancelText="Cancel"
        confirmLoading={save.isPending}
        okButtonProps={{ disabled: !note.trim() }}
        onOk={() => save.mutate()}
        onCancel={() => setOpen(false)}
      >
        <Input.TextArea
          autoFocus
          rows={5}
          maxLength={1000}
          value={note}
          onChange={(e) => setNote(e.target.value)}
          placeholder="Sai ở đâu, đúng phải thế nào (ví dụ: 2 cọc là phụ kiện, không so)"
        />
      </Modal>
    </>
  );
}
