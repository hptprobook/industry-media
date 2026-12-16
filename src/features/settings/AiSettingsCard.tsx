import { useEffect, useState } from "react";
import { Alert, App, Button, Card, Flex, Form, Input, Select, Switch, Tag } from "antd";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useUpdateConfig } from "../../hooks/queries";
import { backend, toBackendError } from "../../services/backend";
import type { AppConfig } from "../../types/api";

interface FormValues {
  aiEnabled: boolean;
  aiModel?: string | undefined;
  aiReviewModel?: string | undefined;
}

const toForm = (c: AppConfig): FormValues => ({
  aiEnabled: c.aiEnabled,
  aiModel: c.aiModel ?? undefined,
  aiReviewModel: c.aiReviewModel ?? undefined,
});

const HAS_KEY = ["ai", "hasKey"] as const;

export function AiSettingsCard({ config }: { config: AppConfig }) {
  const [form] = Form.useForm<FormValues>();
  const { message } = App.useApp();
  const client = useQueryClient();
  const update = useUpdateConfig();
  const [key, setKey] = useState("");
  const hasKey = useQuery({
    queryKey: HAS_KEY,
    queryFn: () => backend.aiHasKey(),
  });
  const models = useMutation({ mutationFn: () => backend.aiListModels() });
  const test = useMutation({
    mutationFn: (model: string) => backend.aiTest(model),
  });
  const saveKey = useMutation({
    mutationFn: (value: string) => backend.aiSetKey(value),
    onSuccess: (saved) => {
      client.setQueryData(HAS_KEY, saved);
      setKey("");
      models.reset();
      test.reset();
      void message.success(saved ? "Đã lưu API key" : "Đã xóa API key");
    },
  });
  const model = Form.useWatch("aiModel", form);

  useEffect(() => {
    form.setFieldsValue(toForm(config));
  }, [config, form]);

  const names = models.data ?? (config.aiModel ? [config.aiModel] : []);
  const failure = saveKey.error ?? update.error ?? models.error ?? test.error;

  return (
    <Card
      className="ai-settings"
      title="AI so ảnh · ViLao"
      extra={<Tag color={hasKey.data ? "success" : "default"}>{hasKey.data ? "Đã có key" : "Chưa có key"}</Tag>}
    >
      <Flex gap={8} className="ai-key-row">
        <Input.Password
          aria-label="API key ViLao"
          placeholder={hasKey.data ? "Nhập key mới để thay" : "API key (sk-...)"}
          autoComplete="off"
          value={key}
          onChange={(e) => setKey(e.target.value)}
        />
        <Button disabled={!key.trim()} loading={saveKey.isPending} onClick={() => saveKey.mutate(key)}>
          Save key
        </Button>
        {hasKey.data && (
          <Button danger disabled={saveKey.isPending} onClick={() => saveKey.mutate("")}>
            Delete key
          </Button>
        )}
      </Flex>
      <Form<FormValues>
        form={form}
        layout="vertical"
        initialValues={toForm(config)}
        className="ai-form"
        onFinish={(v) =>
          update.mutate(
            { aiEnabled: v.aiEnabled, aiModel: v.aiModel ?? "", aiReviewModel: v.aiReviewModel ?? "" },
            { onSuccess: () => void message.success("Đã lưu cài đặt AI") },
          )
        }
      >
        <Form.Item name="aiEnabled" label="Dùng AI so ảnh" valuePropName="checked" className="ai-enabled">
          <Switch />
        </Form.Item>
        <Form.Item name="aiModel" label="Model so ảnh">
          <Select
            allowClear
            showSearch
            placeholder="Chọn model"
            options={names.map((name) => ({ value: name, label: name }))}
          />
        </Form.Item>
        <Form.Item name="aiReviewModel" label="Model rà soát">
          <Select
            allowClear
            showSearch
            placeholder="Giống model so ảnh"
            options={[...new Set([...names, ...(config.aiReviewModel ? [config.aiReviewModel] : [])])].map(
              (name) => ({ value: name, label: name }),
            )}
          />
        </Form.Item>
        <Flex gap={8} wrap>
          <Button type="primary" htmlType="submit" loading={update.isPending}>
            Save
          </Button>
          <Button disabled={!hasKey.data} loading={models.isPending} onClick={() => models.mutate()}>
            Load models
          </Button>
          <Button
            loading={test.isPending}
            disabled={!model || !hasKey.data}
            onClick={() => model && test.mutate(model)}
          >
            Test model (tính phí)
          </Button>
        </Flex>
      </Form>
      {models.data?.length === 0 && <Alert type="warning" showIcon message="Key này không có model nào" />}
      {test.data && (
        <Alert
          type="success"
          showIcon
          message={`Chạy được · ${(test.data.elapsedMs / 1000).toFixed(1)} giây · đọc ra: ${test.data.text || "(trống)"}`}
        />
      )}
      {failure && <Alert type="error" showIcon message={toBackendError(failure).message} />}
    </Card>
  );
}
