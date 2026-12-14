import { useEffect } from "react";
import { Alert, App, Button, Card, Flex, Form, Input, Select, Switch } from "antd";
import { useMutation } from "@tanstack/react-query";
import { useUpdateConfig } from "../../hooks/queries";
import { backend, toBackendError } from "../../services/backend";
import type { AppConfig } from "../../types/api";

interface FormValues {
  aiEnabled: boolean;
  aiUrl: string;
  aiModel?: string | undefined;
}

const toForm = (c: AppConfig): FormValues => ({
  aiEnabled: c.aiEnabled,
  aiUrl: c.aiUrl,
  aiModel: c.aiModel ?? undefined,
});

export function AiSettingsCard({ config }: { config: AppConfig }) {
  const [form] = Form.useForm<FormValues>();
  const { message } = App.useApp();
  const update = useUpdateConfig();
  const models = useMutation({ mutationFn: backend.aiListModels });
  const test = useMutation({
    mutationFn: ({ url, model }: { url: string; model: string }) => backend.aiTest(url, model),
  });
  const url = Form.useWatch("aiUrl", form) ?? config.aiUrl;
  const model = Form.useWatch("aiModel", form);

  useEffect(() => {
    form.setFieldsValue(toForm(config));
  }, [config, form]);

  const names = models.data ?? (config.aiModel ? [config.aiModel] : []);
  const failure = update.error ?? models.error ?? test.error;

  return (
    <Card title="AI chạy trên máy này (Ollama)">
      <Form<FormValues>
        form={form}
        layout="vertical"
        initialValues={toForm(config)}
        onFinish={(v) =>
          update.mutate(
            { aiEnabled: v.aiEnabled, aiUrl: v.aiUrl.trim(), aiModel: v.aiModel ?? "" },
            { onSuccess: () => void message.success("Đã lưu cài đặt AI") },
          )
        }
      >
        <Form.Item
          name="aiEnabled"
          label="Dùng AI để so ảnh với artwork"
          valuePropName="checked"
          extra="Khi bật, AI chỉ gợi ý: bạn bấm chọn từng ảnh rồi mới upload, và tự động upload ảnh sản phẩm tạm dừng. Tắt đi để dùng lại cách so ảnh cũ."
        >
          <Switch />
        </Form.Item>
        <Form.Item name="aiUrl" label="Địa chỉ Ollama" rules={[{ required: true }]}>
          <Input placeholder="http://127.0.0.1:11434" />
        </Form.Item>
        <Form.Item name="aiModel" label="Model (cần loại đọc được ảnh)">
          <Select
            allowClear
            placeholder="Bấm “Tải danh sách model”"
            options={names.map((name) => ({ value: name, label: name }))}
          />
        </Form.Item>
        <Flex gap={8} wrap style={{ marginBottom: 12 }}>
          <Button loading={models.isPending} onClick={() => models.mutate(url)}>
            Tải danh sách model
          </Button>
          <Button
            loading={test.isPending}
            disabled={!model}
            onClick={() => model && test.mutate({ url, model })}
          >
            Thử model
          </Button>
          <Button type="primary" htmlType="submit" loading={update.isPending}>
            Lưu cài đặt AI
          </Button>
        </Flex>
      </Form>
      {models.data?.length === 0 && (
        <Alert type="warning" showIcon message="Ollama chưa tải model nào" />
      )}
      {test.data && (
        <Alert
          type="success"
          showIcon
          message={`Thử xong sau ${(test.data.elapsedMs / 1000).toFixed(1)} giây (một lần đọc chữ và một lần so ảnh)`}
          description={`Chữ model đọc được trong artwork mẫu: ${test.data.text || "(không có)"}`}
        />
      )}
      {failure && <Alert type="error" showIcon message={toBackendError(failure).message} />}
    </Card>
  );
}
