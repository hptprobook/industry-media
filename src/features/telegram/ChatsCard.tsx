import { useState } from "react";
import { App, Button, Card, Flex, Input, InputNumber, Modal, Select, Switch, Table, Tag, Typography } from "antd";
import { HistoryOutlined, ReloadOutlined } from "@ant-design/icons";
import { QueryError } from "../../components/QueryError";
import { useSetChatMonitored, useSetChatWorkflow, useSyncHistory, useTelegramChats, useTelegramMonitorStatus } from "../../hooks/queries";
import { toBackendError } from "../../services/backend";
import type { TelegramChat } from "../../types/api";
import { mediaError } from "./mediaLabels";

const KINDS: Record<TelegramChat["kind"], string> = {
  group: "Group",
  supergroup: "Supergroup",
  channel: "Channel",
};

/** Choose which groups/channels are monitored and request older messages. */
export function ChatsCard() {
  const { message, modal } = App.useApp();
  const chats = useTelegramChats(true);
  const monitor = useTelegramMonitorStatus();
  const setMonitored = useSetChatMonitored();
  const syncHistory = useSyncHistory();
  const workflow = useSetChatWorkflow();
  const [search, setSearch] = useState("");
  const [historyOf, setHistoryOf] = useState<TelegramChat | null>(null);
  const [count, setCount] = useState(100);

  const fail = (e: unknown) => void message.error(toBackendError(e).message);
  const states = new Map(monitor.data?.chats.map((c) => [c.chatId, c]));
  const needle = search.trim().toLowerCase();
  const rows = (chats.data ?? []).filter((c) => c.title.toLowerCase().includes(needle));

  const toggle = (chat: TelegramChat, monitored: boolean) => {
    const apply = () =>
      setMonitored.mutateAsync({ chatId: chat.chatId, monitored, rightsConfirmed: monitored }).catch(fail);
    if (!monitored) return void apply();
    modal.confirm({
      title: `Theo dõi "${chat.title}"?`,
      content:
        "Ứng dụng sẽ tải ảnh/video/tài liệu mới của chat này về máy. Chỉ bật khi bạn có quyền sử dụng media trong chat.",
      okText: "Tôi có quyền, bật theo dõi",
      cancelText: "Hủy",
      onOk: apply,
    });
  };

  return (
    <Card
      title="Group / channel theo dõi"
      extra={
        <Button icon={<ReloadOutlined />} loading={chats.isFetching} onClick={() => void chats.refetch()}>
          Tải lại danh sách
        </Button>
      }
    >
      <Flex vertical gap={12}>
        {chats.error && <QueryError error={chats.error} title="Không lấy được danh sách chat" />}
        <Input.Search
          allowClear
          placeholder="Tìm theo tên"
          aria-label="Tìm chat"
          onChange={(e) => setSearch(e.target.value)}
        />
        <Table<TelegramChat>
          rowKey="chatId"
          size="small"
          loading={chats.isLoading}
          dataSource={rows}
          pagination={{ pageSize: 10, hideOnSinglePage: true, showSizeChanger: false }}
          columns={[
            {
              title: "Tên",
              dataIndex: "title",
              render: (title: string, c) => {
                const state = states.get(c.chatId);
                return (
                  <Flex vertical>
                    <span>{title}</span>
                    {state?.lastErrorCode && (
                      <Typography.Text type="danger">{mediaError(state.lastErrorCode)}</Typography.Text>
                    )}
                    {!!state?.backfillRemaining && (
                      <Typography.Text type="secondary">Còn {state.backfillRemaining} tin lịch sử</Typography.Text>
                    )}
                  </Flex>
                );
              },
            },
            { title: "Loại", dataIndex: "kind", render: (k: TelegramChat["kind"]) => KINDS[k] },
            {
              title: "Theo dõi",
              render: (_, c) =>
                c.protected ? (
                  <Tag>Chặn lưu nội dung</Tag>
                ) : (
                  <Switch
                    aria-label={`Theo dõi ${c.title}`}
                    checked={c.monitored}
                    disabled={setMonitored.isPending}
                    onChange={(v) => toggle(c, v)}
                  />
                ),
            },
            {
              title: "Xử lý ảnh",
              render: (_, c) => <Select
                aria-label={`Xử lý ảnh ${c.title}`}
                value={c.workflow ?? "media"}
                style={{ width: 160 }}
                disabled={!c.monitored || workflow.isPending}
                options={[{ value: "media", label: "Media / artwork" }, { value: "packaging", label: "Ảnh đóng gói" }]}
                onChange={(value: "media" | "packaging") => workflow.mutateAsync({ chatId: c.chatId, workflow: value }).catch(fail)}
              />,
            },
            {
              title: "Lịch sử",
              render: (_, c) => (
                <Button
                  size="small"
                  icon={<HistoryOutlined />}
                  disabled={!c.monitored}
                  onClick={() => setHistoryOf(c)}
                >
                  Đồng bộ
                </Button>
              ),
            },
          ]}
        />
      </Flex>
      <Modal
        title={`Đồng bộ lịch sử: ${historyOf?.title ?? ""}`}
        open={historyOf !== null}
        okText="Đồng bộ"
        cancelText="Hủy"
        confirmLoading={syncHistory.isPending}
        onCancel={() => setHistoryOf(null)}
        onOk={() =>
          historyOf &&
          syncHistory
            .mutateAsync({ chatId: historyOf.chatId, count })
            .then(() => {
              setHistoryOf(null);
              void message.success("Đã xếp lịch đồng bộ");
            })
            .catch(fail)
        }
      >
        <Typography.Paragraph>Số tin nhắn cũ cần quét (tối đa 2000 mỗi lần):</Typography.Paragraph>
        <InputNumber
          aria-label="Số tin nhắn"
          min={1}
          max={2000}
          precision={0}
          value={count}
          onChange={(v) => setCount(v ?? 100)}
        />
      </Modal>
    </Card>
  );
}
