import {
  App,
  Button,
  Card,
  Descriptions,
  Flex,
  Form,
  Input,
  Tag,
  Typography,
} from "antd";
import { ApiOutlined, LoginOutlined, LogoutOutlined } from "@ant-design/icons";
import {
  useIndustryLogin,
  useIndustryLogout,
  useIndustrySession,
  useIndustryTestConnection,
} from "../../hooks/queries";
import { QueryError } from "../../components/QueryError";
import { StatusTag } from "../../components/StatusTag";
import { toBackendError } from "../../services/backend";
import type { IndustryLoginInput } from "../../types/api";
import { describeSession } from "./sessionView";

/**
 * Industry connection test + login/logout. The password field is cleared right after submit
 * and is never stored in React Query cache, localStorage or logs.
 */
export function IndustryConnectionCard({
  baseUrl,
}: {
  baseUrl: string | null;
}) {
  const { message } = App.useApp();
  const session = useIndustrySession(true);
  const test = useIndustryTestConnection();
  const login = useIndustryLogin();
  const logout = useIndustryLogout();
  const [form] = Form.useForm<IndustryLoginInput>();
  const view = describeSession(session.data);
  const state = session.data?.state;

  const runTest = () =>
    test.mutate(undefined, {
      onSuccess: (r) =>
        r.health.status === "ok"
          ? void message.success(`Kết nối Industry OK (${r.latencyMs} ms)`)
          : void message.warning(
              `Industry phản hồi trạng thái "${r.health.status}"`,
            ),
      onError: (e) => void message.error(toBackendError(e).message),
    });

  const onLogin = (values: IndustryLoginInput) => {
    form.setFieldValue("password", "");
    login.mutate(
      { email: values.email.trim(), password: values.password },
      {
        onSuccess: () => {
          form.resetFields();
          void message.success("Đăng nhập Industry thành công");
        },
        onError: (e) => void message.error(toBackendError(e).message),
      },
    );
  };

  const onLogout = () =>
    logout.mutate(undefined, {
      onSuccess: () =>
        void message.success("Đã xóa phiên Industry trên máy này"),
      onError: (e) => void message.error(toBackendError(e).message),
    });

  return (
    <Card title="Kết nối Industry" style={{ marginBottom: 16 }}>
      {!baseUrl ? (
        <Tag>Chưa có địa chỉ Industry</Tag>
      ) : (
        <Flex vertical gap={12}>
          {session.error && (
            <QueryError
              error={session.error}
              title="Không đọc được phiên Industry"
            />
          )}
          <Descriptions
            column={1}
            size="small"
            items={[
              {
                key: "url",
                label: "Base URL",
                children: (
                  <Typography.Text className="selectable" code>
                    {baseUrl}
                  </Typography.Text>
                ),
              },
              {
                key: "session",
                label: "Phiên",
                children: (
                  <span>
                    <StatusTag status={view.status}>{view.label}</StatusTag>
                    {view.detail && (
                      <Typography.Text type="secondary">
                        {view.detail}
                      </Typography.Text>
                    )}
                  </span>
                ),
              },
              ...(session.data?.state === "active"
                ? [
                    {
                      key: "perm",
                      label: "Quyền",
                      children: (
                        <span>
                          <Tag
                            color={session.data.canReadOrders ? "green" : "red"}
                          >
                            {session.data.canReadOrders
                              ? "Đọc hàng đợi Media"
                              : "Thiếu PWM-ORDERS-READ"}
                          </Tag>
                          <Tag
                            color={
                              session.data.canUploadMedia ? "green" : "default"
                            }
                          >
                            {session.data.canUploadMedia
                              ? "Có quyền upload media"
                              : "Không có quyền upload"}
                          </Tag>
                        </span>
                      ),
                    },
                  ]
                : []),
            ]}
          />
          <Flex gap={8} wrap>
            <Button
              icon={<ApiOutlined />}
              loading={test.isPending}
              onClick={runTest}
            >
              Kiểm tra kết nối
            </Button>
            {(state === "active" || state === "unverified") && (
              <Button
                icon={<LogoutOutlined />}
                loading={logout.isPending}
                onClick={onLogout}
              >
                Đăng xuất
              </Button>
            )}
          </Flex>
          {(state === "loggedOut" || state === "expired") && (
            <Form<IndustryLoginInput>
              form={form}
              layout="inline"
              onFinish={onLogin}
              autoComplete="off"
              aria-label="Đăng nhập Industry"
            >
              <Form.Item
                name="email"
                rules={[
                  {
                    required: true,
                    type: "email",
                    transform: (v?: string) => v?.trim(),
                    message: "Email không hợp lệ",
                  },
                ]}
              >
                <Input
                  placeholder="Email Industry"
                  autoComplete="username"
                  style={{ width: 240 }}
                />
              </Form.Item>
              <Form.Item
                name="password"
                rules={[{ required: true, message: "Nhập mật khẩu" }]}
              >
                <Input.Password
                  placeholder="Mật khẩu"
                  autoComplete="current-password"
                  style={{ width: 200 }}
                />
              </Form.Item>
              <Button
                type="primary"
                htmlType="submit"
                icon={<LoginOutlined />}
                loading={login.isPending}
              >
                Đăng nhập
              </Button>
            </Form>
          )}
        </Flex>
      )}
    </Card>
  );
}
