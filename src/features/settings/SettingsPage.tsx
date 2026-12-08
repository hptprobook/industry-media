import { useEffect } from "react";
import {
  App,
  Button,
  Card,
  Flex,
  Form,
  Input,
  InputNumber,
  Select,
  Skeleton,
  Switch,
  Typography,
} from "antd";
import { useConfig, useUpdateConfig } from "../../hooks/queries";
import { QueryError } from "../../components/QueryError";
import { toBackendError } from "../../services/backend";
import type { AppConfig, ConfigUpdate, LogLevel } from "../../types/api";
import { validateIndustryUrl } from "../../utils/format";
import { IndustryConnectionCard } from "../industry/IndustryConnectionCard";

interface FormValues {
  industryBaseUrl: string;
  dryRun: boolean;
  recognitionConcurrency: number;
  videoConcurrency: number;
  diskQuotaGb: number;
  retentionDays: number;
  logLevel: LogLevel;
}

const toForm = (c: AppConfig): FormValues => ({
  industryBaseUrl: c.industryBaseUrl ?? "",
  dryRun: c.dryRun,
  recognitionConcurrency: c.recognitionConcurrency,
  videoConcurrency: c.videoConcurrency,
  diskQuotaGb: Math.round(c.diskQuotaMb / 1024),
  retentionDays: c.retentionDays,
  logLevel: c.logLevel,
});

export const toUpdate = (v: FormValues): ConfigUpdate => ({
  industryBaseUrl: v.industryBaseUrl.trim(),
  dryRun: v.dryRun,
  recognitionConcurrency: v.recognitionConcurrency,
  videoConcurrency: v.videoConcurrency,
  diskQuotaMb: v.diskQuotaGb * 1024,
  retentionDays: v.retentionDays,
  logLevel: v.logLevel,
});

export function SettingsPage() {
  const { data, error, isLoading } = useConfig();
  const update = useUpdateConfig();
  const [form] = Form.useForm<FormValues>();
  const { message } = App.useApp();

  useEffect(() => {
    if (data) form.setFieldsValue(toForm(data));
  }, [data, form]);

  const onFinish = (values: FormValues) =>
    update.mutate(toUpdate(values), {
      onSuccess: () => void message.success("Đã lưu cấu hình"),
      onError: (e) => void message.error(toBackendError(e).message),
    });

  return (
    <Flex vertical gap={16} style={{ maxWidth: 760 }}>
      <Typography.Title level={3} style={{ margin: 0 }}>
        Cài đặt
      </Typography.Title>
      {error && <QueryError error={error} title="Không đọc được cấu hình" />}
      {isLoading && <Skeleton active />}
      {data && (
        <Form<FormValues>
          form={form}
          layout="vertical"
          onFinish={onFinish}
          initialValues={toForm(data)}
        >
          <Card title="Industry" style={{ marginBottom: 16 }}>
            <Form.Item
              name="industryBaseUrl"
              label="Địa chỉ Industry"
              rules={[
                {
                  validator: async (_, value: string) => {
                    const err = validateIndustryUrl(value ?? "");
                    if (err) throw new Error(err);
                  },
                },
              ]}
            >
              <Input
                placeholder="https://industry.example.com/api/v1"
                allowClear
              />
            </Form.Item>
          </Card>

          <Card title="An toàn upload" style={{ marginBottom: 16 }}>
            <Form.Item
              name="dryRun"
              label="Chế độ dry-run (không upload thật)"
              valuePropName="checked"
            >
              <Switch />
            </Form.Item>
          </Card>

          <Card title="Tài nguyên & lưu trữ" style={{ marginBottom: 16 }}>
            <Flex gap={16} wrap>
              <Form.Item
                name="recognitionConcurrency"
                label="Số luồng nhận diện"
                tooltip="Áp dụng sau khi mở lại app"
                rules={[{ required: true }]}
              >
                <InputNumber min={1} max={8} precision={0} />
              </Form.Item>
              <Form.Item
                name="videoConcurrency"
                label="Số video xử lý song song"
                rules={[{ required: true }]}
              >
                <InputNumber min={1} max={4} precision={0} />
              </Form.Item>
              <Form.Item
                name="diskQuotaGb"
                label="Giới hạn dung lượng (GB)"
                rules={[{ required: true }]}
              >
                <InputNumber min={1} max={1024} precision={0} />
              </Form.Item>
              <Form.Item
                name="retentionDays"
                label="Giữ media gốc (ngày)"
                rules={[{ required: true }]}
              >
                <InputNumber min={1} max={3650} precision={0} />
              </Form.Item>
              <Form.Item
                name="logLevel"
                label="Mức log"
                rules={[{ required: true }]}
              >
                <Select
                  style={{ width: 140 }}
                  options={(
                    ["error", "warn", "info", "debug", "trace"] as const
                  ).map((v) => ({
                    value: v,
                    label: v,
                  }))}
                />
              </Form.Item>
            </Flex>
          </Card>

          <Flex gap={8}>
            <Button type="primary" htmlType="submit" loading={update.isPending}>
              Lưu cấu hình
            </Button>
            <Button onClick={() => form.setFieldsValue(toForm(data))}>
              Hoàn tác
            </Button>
          </Flex>
        </Form>
      )}
      {data && <IndustryConnectionCard baseUrl={data.industryBaseUrl} />}
    </Flex>
  );
}
