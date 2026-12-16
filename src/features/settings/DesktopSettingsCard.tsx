import { useEffect } from "react";
import { App, Button, Card, Flex, Form, Skeleton, Switch } from "antd";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { backend, toBackendError } from "../../services/backend";
import { QueryError } from "../../components/QueryError";
import type { DesktopSettings } from "../../types/api";

const queryKey = ["desktop", "settings"];

export function DesktopSettingsCard() {
  const client = useQueryClient();
  const { message } = App.useApp();
  const [form] = Form.useForm<DesktopSettings>();
  const query = useQuery({ queryKey, queryFn: backend.desktopGetSettings });
  const update = useMutation({
    mutationFn: backend.desktopUpdateSettings,
    onSuccess: (settings) => {
      client.setQueryData(queryKey, settings);
      void message.success("Đã lưu cài đặt chạy nền");
    },
  });
  useEffect(() => {
    if (query.data) form.setFieldsValue(query.data);
  }, [query.data, form]);

  return <Card title="Khởi động & chạy ngầm">
    {query.isLoading && <Skeleton active paragraph={{ rows: 2 }} />}
    {query.error && <Flex vertical gap={8}>
      <QueryError error={query.error} title="Không đọc được cài đặt chạy nền" />
      <Button onClick={() => void query.refetch()}>Retry</Button>
    </Flex>}
    {query.data && <Form<DesktopSettings> form={form} layout="vertical" initialValues={query.data}
      disabled={update.isPending} onFinish={(settings) => update.mutate(settings)}>
      <Form.Item name="runInBackground" label="Tiếp tục chạy khi đóng cửa sổ" valuePropName="checked">
        <Switch />
      </Form.Item>
      <Form.Item name="launchAtLogin" label="Khởi động cùng Windows/macOS" valuePropName="checked">
        <Switch />
      </Form.Item>
      {update.error && <QueryError error={toBackendError(update.error)} title="Chưa lưu được cài đặt chạy nền" />}
      <Button type="primary" htmlType="submit" loading={update.isPending}>Save</Button>
    </Form>}
  </Card>;
}
