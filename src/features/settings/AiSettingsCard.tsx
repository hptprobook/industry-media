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
      title="AI so ảnh (ViLao)"
      extra={<Tag color={hasKey.data ? "success" : "default"}>{hasKey.data ? "Đã có API key" : "Chưa có API key"}</Tag>}
    >
      <Alert
        type="warning"
        showIcon
        style={{ marginBottom: 12 }}
        message="Khi bật, ảnh sản phẩm và artwork (gồm cả tên khách in trên đó) được gửi qua ViLao. Ảnh đóng gói cũng được gửi để đọc mã đơn (nhãn có thể có tên, địa chỉ khách). Mỗi lần gọi model đều trừ tiền."
      />
      <Flex gap={8} wrap style={{ marginBottom: 12 }}>
        <Input.Password
          aria-label="API key ViLao"
          placeholder={hasKey.data ? "Nhập key mới để thay" : "sk-..."}
          autoComplete="off"
          value={key}
          onChange={(e) => setKey(e.target.value)}
          style={{ maxWidth: 360 }}
        />
        <Button disabled={!key.trim()} loading={saveKey.isPending} onClick={() => saveKey.mutate(key)}>
          Lưu API key
        </Button>
        {hasKey.data && (
          <Button danger disabled={saveKey.isPending} onClick={() => saveKey.mutate("")}>
            Xóa key
          </Button>
        )}
      </Flex>
      <Form<FormValues>
        form={form}
        layout="vertical"
        initialValues={toForm(config)}
        onFinish={(v) =>
          update.mutate(
            { aiEnabled: v.aiEnabled, aiModel: v.aiModel ?? "", aiReviewModel: v.aiReviewModel ?? "" },
            { onSuccess: () => void message.success("Đã lưu cài đặt AI") },
          )
        }
      >
        <Form.Item
          name="aiEnabled"
          label="Dùng AI để so ảnh với artwork"
          valuePropName="checked"
          extra="Máy này không tự nhận diện ảnh, chỉ AI làm việc đó; tắt đi thì không có gợi ý và không tự động upload. Khi bật tự động upload, file mà AI trả lời chắc chắn (và đúng chữ, nếu artwork có chữ) được gán và gửi lên đơn không cần bạn bấm, nên vẫn có thể nhầm nếu AI đoán sai."
        >
          <Switch />
        </Form.Item>
        <Form.Item name="aiModel" label="Model (cần loại đọc được ảnh)">
          <Select
            allowClear
            showSearch
            placeholder="Bấm “Tải danh sách model”"
            options={names.map((name) => ({ value: name, label: name }))}
          />
        </Form.Item>
        <Form.Item
          name="aiReviewModel"
          label="Model rà soát file còn sót"
          extra="Dùng cho nút “Rà soát file còn sót” ở trang Album. Để trống thì dùng model ở trên."
        >
          <Select
            allowClear
            showSearch
            placeholder="Giống model so ảnh"
            options={[...new Set([...names, ...(config.aiReviewModel ? [config.aiReviewModel] : [])])].map(
              (name) => ({ value: name, label: name }),
            )}
          />
        </Form.Item>
        <Flex gap={8} wrap style={{ marginBottom: 12 }}>
          <Button disabled={!hasKey.data} loading={models.isPending} onClick={() => models.mutate()}>
            Tải danh sách model
          </Button>
          <Button
            loading={test.isPending}
            disabled={!model || !hasKey.data}
            onClick={() => model && test.mutate(model)}
          >
            Thử model (có tính phí)
          </Button>
          <Button type="primary" htmlType="submit" loading={update.isPending}>
            Lưu cài đặt AI
          </Button>
        </Flex>
      </Form>
      {models.data?.length === 0 && (
        <Alert type="warning" showIcon message="ViLao không trả về model nào cho key này" />
      )}
      {test.data && (
        <Alert
          type="success"
          showIcon
          message={`Thử xong sau ${(test.data.elapsedMs / 1000).toFixed(1)} giây (một lần đọc chữ và một lần chọn artwork)`}
          description={`Chữ model đọc được trong artwork mẫu: ${test.data.text || "(không có)"}`}
        />
      )}
      {failure && <Alert type="error" showIcon message={toBackendError(failure).message} />}
    </Card>
  );
}
