import { Notify } from "../../components/Notify";
import { useState } from "react";
import {
  App,
  Button,
  Card,
  Descriptions,
  Flex,
  Form,
  Input,
  InputNumber,
  Popconfirm,
  Typography,
} from "antd";
import {
  LoginOutlined,
  LogoutOutlined,
  ReloadOutlined,
} from "@ant-design/icons";
import {
  useTelegramCancelLogin,
  useTelegramClearCredentials,
  useTelegramLogout,
  useTelegramRequestCode,
  useTelegramRestore,
  useTelegramSaveCredentials,
  useTelegramStatus,
  useTelegramSubmitCode,
  useTelegramSubmitPassword,
} from "../../hooks/queries";
import { QueryError } from "../../components/QueryError";
import { StatusTag } from "../../components/StatusTag";
import { toBackendError } from "../../services/backend";
import { describeTelegram } from "./telegramView";

interface CredentialsForm {
  apiId: number | null;
  apiHash: string;
}

/**
 * Telegram API credentials + phone → OTP → 2FA login. Secret fields (API hash, OTP, 2FA password)
 * are cleared as soon as they are submitted and never stored in React Query or the browser.
 */
export function TelegramConnectionCard() {
  const { message } = App.useApp();
  const status = useTelegramStatus();
  const save = useTelegramSaveCredentials();
  const clear = useTelegramClearCredentials();
  const requestCode = useTelegramRequestCode();
  const submitCode = useTelegramSubmitCode();
  const submitPassword = useTelegramSubmitPassword();
  const cancel = useTelegramCancelLogin();
  const logout = useTelegramLogout();
  const restore = useTelegramRestore();
  const [credForm] = Form.useForm<CredentialsForm>();
  const [phoneForm] = Form.useForm<{ phone: string }>();
  const [codeForm] = Form.useForm<{ code: string }>();
  const [pwForm] = Form.useForm<{ password: string }>();
  const [stepError, setStepError] = useState<string | null>(null);

  const s = status.data;
  const state = s?.state;
  const view = describeTelegram(s);
  const busy =
    save.isPending ||
    clear.isPending ||
    requestCode.isPending ||
    submitCode.isPending ||
    submitPassword.isPending ||
    cancel.isPending ||
    logout.isPending ||
    restore.isPending;

  const fail = (e: unknown) => {
    const msg = toBackendError(e).message;
    setStepError(msg);
    void message.error(msg);
  };
  const ok = (text?: string) => () => {
    setStepError(null);
    if (text) void message.success(text);
  };

  const onSaveCredentials = (v: CredentialsForm) => {
    const apiHash = v.apiHash;
    credForm.setFieldValue("apiHash", "");
    save.mutate(
      { apiId: Number(v.apiId), apiHash },
      {
        onSuccess: () => {
          credForm.resetFields();
          ok("Đã lưu API Telegram vào kho bảo mật")();
        },
        onError: fail,
      },
    );
  };
  const onPhone = (v: { phone: string }) =>
    requestCode.mutate(v.phone, {
      onSuccess: () => {
        phoneForm.resetFields();
        ok("Telegram đã gửi mã xác nhận")();
      },
      onError: fail,
    });
  const onCode = (v: { code: string }) => {
    codeForm.setFieldValue("code", "");
    submitCode.mutate(v.code, {
      onSuccess: (r) =>
        ok(
          r.state === "authorized"
            ? "Đăng nhập Telegram thành công"
            : undefined,
        )(),
      onError: fail,
    });
  };
  const onPassword = (v: { password: string }) => {
    pwForm.setFieldValue("password", "");
    submitPassword.mutate(v.password, {
      onSuccess: ok("Đăng nhập Telegram thành công"),
      onError: fail,
    });
  };

  return (
    <Card title="Telegram" style={{ marginBottom: 16 }}>
      <Flex vertical gap={12}>
        {status.error && (
          <QueryError
            error={status.error}
            title="Không đọc được trạng thái Telegram"
          />
        )}
        <Descriptions
          column={1}
          size="small"
          items={[
            {
              key: "state",
              label: "Trạng thái",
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
            ...(s?.apiId != null
              ? [
                  {
                    key: "api",
                    label: "API ID",
                    children: <Typography.Text code>{s.apiId}</Typography.Text>,
                  },
                ]
              : []),
            ...(s?.user
              ? [
                  {
                    key: "uid",
                    label: "Telegram ID",
                    children: (
                      <Typography.Text className="selectable">
                        {s.user.id}
                      </Typography.Text>
                    ),
                  },
                ]
              : []),
          ]}
        />
        {stepError && <Notify type="error" title={stepError} />}

        {state === "notConfigured" && (
          <Form<CredentialsForm>
            form={credForm}
            layout="vertical"
            onFinish={onSaveCredentials}
            autoComplete="off"
            aria-label="API Telegram"
          >
            <Flex gap={8} wrap>
              <Form.Item
                name="apiId"
                rules={[{ required: true, message: "Nhập API ID" }]}
              >
                <InputNumber
                  placeholder="API ID"
                  controls={false}
                  min={1}
                  precision={0}
                  style={{ width: 160 }}
                />
              </Form.Item>
              <Form.Item
                name="apiHash"
                rules={[
                  { required: true, message: "Nhập API hash" },
                  {
                    pattern: /^\s*[0-9a-fA-F]{32}\s*$/,
                    message: "API hash gồm 32 ký tự hex",
                  },
                ]}
              >
                <Input.Password
                  placeholder="API hash"
                  autoComplete="off"
                  style={{ width: 320 }}
                />
              </Form.Item>
              <Button type="primary" htmlType="submit" loading={save.isPending}>
                Lưu API
              </Button>
            </Flex>
          </Form>
        )}

        {state === "loggedOut" && (
          <Form<{ phone: string }>
            form={phoneForm}
            layout="inline"
            onFinish={onPhone}
            autoComplete="off"
            aria-label="Số điện thoại Telegram"
          >
            <Form.Item
              name="phone"
              rules={[{ required: true, message: "Nhập số điện thoại" }]}
            >
              <Input
                placeholder="Số điện thoại (+84…)"
                autoComplete="off"
                style={{ width: 240 }}
              />
            </Form.Item>
            <Button
              type="primary"
              htmlType="submit"
              icon={<LoginOutlined />}
              loading={requestCode.isPending}
            >
              Gửi mã
            </Button>
          </Form>
        )}

        {state === "awaitingCode" && (
          <Form<{ code: string }>
            form={codeForm}
            layout="inline"
            onFinish={onCode}
            autoComplete="off"
            aria-label="Mã xác nhận Telegram"
          >
            <Form.Item
              name="code"
              rules={[{ required: true, message: "Nhập mã xác nhận" }]}
            >
              <Input
                placeholder="Mã xác nhận"
                autoComplete="one-time-code"
                inputMode="numeric"
                style={{ width: 180 }}
              />
            </Form.Item>
            <Button
              type="primary"
              htmlType="submit"
              loading={submitCode.isPending}
            >
              Xác nhận
            </Button>
          </Form>
        )}

        {state === "awaitingPassword" && (
          <Form<{ password: string }>
            form={pwForm}
            layout="inline"
            onFinish={onPassword}
            autoComplete="off"
            aria-label="Mật khẩu 2FA Telegram"
          >
            <Form.Item
              name="password"
              extra={s?.passwordHint ? `Gợi ý: ${s.passwordHint}` : undefined}
              rules={[{ required: true, message: "Nhập mật khẩu 2FA" }]}
            >
              <Input.Password
                placeholder="Mật khẩu 2FA"
                autoComplete="off"
                style={{ width: 240 }}
              />
            </Form.Item>
            <Button
              type="primary"
              htmlType="submit"
              loading={submitPassword.isPending}
            >
              Đăng nhập
            </Button>
          </Form>
        )}

        <Flex gap={8} wrap>
          {(state === "awaitingCode" || state === "awaitingPassword") && (
            <Button
              disabled={busy}
              onClick={() =>
                cancel.mutate(undefined, { onSuccess: ok(), onError: fail })
              }
            >
              Hủy đăng nhập
            </Button>
          )}
          {state === "offline" && (
            <Button
              icon={<ReloadOutlined />}
              loading={restore.isPending}
              onClick={() =>
                restore.mutate(undefined, { onSuccess: ok(), onError: fail })
              }
            >
              Thử kết nối lại
            </Button>
          )}
          {(state === "authorized" || state === "offline") && (
            <Popconfirm
              title="Đăng xuất Telegram?"
              description="Phiên trên máy này sẽ bị xóa và thu hồi trên Telegram."
              okText="Đăng xuất"
              cancelText="Hủy"
              onConfirm={() =>
                logout.mutate(undefined, {
                  onSuccess: ok("Đã đăng xuất Telegram"),
                  onError: fail,
                })
              }
            >
              <Button
                icon={<LogoutOutlined />}
                loading={logout.isPending}
                disabled={busy && !logout.isPending}
              >
                Đăng xuất
              </Button>
            </Popconfirm>
          )}
          {state !== undefined &&
            state !== "notConfigured" &&
            state !== "authorized" && (
              <Popconfirm
                title="Xóa API ID / API hash?"
                okText="Xóa"
                cancelText="Hủy"
                onConfirm={() =>
                  clear.mutate(undefined, {
                    onSuccess: ok("Đã xóa API Telegram"),
                    onError: fail,
                  })
                }
              >
                <Button danger disabled={busy}>
                  Xóa API
                </Button>
              </Popconfirm>
            )}
        </Flex>

        <Typography.Text type="secondary">
          API hash và phiên Telegram được mã hóa (ChaCha20-Poly1305); khóa nằm
          trong kho bảo mật của hệ điều hành. Số điện thoại, mã xác nhận và mật
          khẩu 2FA không được lưu hay ghi log.
        </Typography.Text>
      </Flex>
    </Card>
  );
}
