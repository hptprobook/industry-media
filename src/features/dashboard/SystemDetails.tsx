import {
  App,
  Button,
  Card,
  Descriptions,
  Flex,
  Skeleton,
  Typography,
} from "antd";
import { SafetyCertificateOutlined } from "@ant-design/icons";
import {
  useAppPaths,
  useCheckSecureStorage,
  useHealth,
} from "../../hooks/queries";
import { QueryError } from "../../components/QueryError";
import { StatusTag } from "../../components/StatusTag";
import { toBackendError } from "../../services/backend";
import { formatDuration } from "../../utils/format";

export function SystemDetails() {
  return (
    <div className="system-details">
      <HealthCard />
      <PathsCard />
    </div>
  );
}

function HealthCard() {
  const { data, error, isLoading } = useHealth();
  const { message } = App.useApp();
  const probe = useCheckSecureStorage();

  const runProbe = () =>
    probe.mutate(undefined, {
      onSuccess: (r) =>
        r.ok
          ? void message.success(
              `Kho bảo mật (${r.backend}) hoạt động bình thường`,
            )
          : void message.error(`Kho bảo mật lỗi: ${r.message ?? "không rõ"}`),
      onError: (e) => void message.error(toBackendError(e).message),
    });

  return (
    <Card title="Trạng thái ứng dụng" style={{ height: "100%" }}>
      {isLoading && <Skeleton active />}
      {error && (
        <QueryError error={error} title="Không kiểm tra được trạng thái" />
      )}
      {data && (
        <Descriptions
          column={1}
          size="small"
          items={[
            {
              key: "overall",
              label: "Tổng thể",
              children: (
                <StatusTag status={data.ok ? "ok" : "error"}>
                  {data.ok ? "Hoạt động" : "Có lỗi"}
                </StatusTag>
              ),
            },
            {
              key: "db",
              label: "Cơ sở dữ liệu",
              children: data.database ? (
                <span>
                  <StatusTag status="ok">
                    SQLite {data.database.journalMode.toUpperCase()}
                  </StatusTag>
                  <Typography.Text type="secondary">
                    migration {data.database.migrationsApplied}/
                    {data.database.migrationsKnown}
                    {data.database.foreignKeys
                      ? " · foreign keys bật"
                      : " · foreign keys TẮT"}
                  </Typography.Text>
                </span>
              ) : (
                <StatusTag status="error">
                  {data.databaseCheck.message ?? "Lỗi"}
                </StatusTag>
              ),
            },
            {
              key: "storage",
              label: "Thư mục dữ liệu",
              children: (
                <StatusTag status={data.storageCheck.ok ? "ok" : "error"}>
                  {data.storageCheck.ok
                    ? "Ghi được"
                    : (data.storageCheck.message ?? "Lỗi")}
                </StatusTag>
              ),
            },
            {
              key: "config",
              label: "Cấu hình",
              children: (
                <StatusTag status={data.configCheck.ok ? "ok" : "error"}>
                  {data.configCheck.ok
                    ? "Hợp lệ"
                    : (data.configCheck.message ?? "Lỗi")}
                </StatusTag>
              ),
            },
            {
              key: "secure",
              label: "Kho bảo mật",
              children: (
                <Flex gap={8} align="center" wrap>
                  <span>{data.secureStorageBackend}</span>
                  <Button
                    size="small"
                    icon={<SafetyCertificateOutlined />}
                    loading={probe.isPending}
                    onClick={runProbe}
                  >
                    Kiểm tra
                  </Button>
                </Flex>
              ),
            },
            {
              key: "ver",
              label: "Phiên bản",
              children: `${data.appVersion} · chạy ${formatDuration(data.uptimeSeconds)}`,
            },
          ]}
        />
      )}
    </Card>
  );
}

function PathsCard() {
  const { data, error } = useAppPaths();
  return (
    <Card title="Thư mục dữ liệu cục bộ">
      {error && <QueryError error={error} title="Không đọc được đường dẫn" />}
      {data && (
        <Descriptions
          column={1}
          size="small"
          items={(
            [
              ["Dữ liệu", data.dataDir],
              ["Cơ sở dữ liệu", data.databaseFile],
              ["Cấu hình", data.configFile],
              ["Media gốc", data.mediaOriginalDir],
              ["Media đã xử lý", data.mediaProcessedDir],
              ["Cache", data.cacheDir],
              ["Log", data.logsDir],
            ] as const
          ).map(([label, value]) => ({
            key: label,
            label,
            children: (
              <Typography.Text className="selectable" code>
                {value}
              </Typography.Text>
            ),
          }))}
        />
      )}
    </Card>
  );
}
