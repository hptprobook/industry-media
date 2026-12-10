import { MediaPreview } from "../../components/MediaPreview";
import { MetricGrid } from "../../components/MetricGrid";
import { Notify } from "../../components/Notify";
import { ProgressPanel } from "../../components/ProgressPanel";
import {
  App,
  Button,
  Card,
  Empty,
  Flex,
  Popconfirm,
  Tag,
  Typography,
} from "antd";
import { QueryError } from "../../components/QueryError";
import {
  useLibraryThumbnail,
  useResendApproval,
  useUploadCancel,
  useUploadDryRun,
  useUploadOrder,
} from "../../hooks/queries";
import type {
  UploadApproval,
  UploadFilePlan,
  UploadOrderPlan,
  UploadVerdict,
} from "../../types/api";
import { replaced } from "./replaced";

const SIZE = 180;
const VERDICTS: Record<UploadVerdict, { label: string; color: string }> = {
  upload: { label: "Sẽ upload", color: "success" },
  review: { label: "Cần xem lại", color: "warning" },
  blocked: { label: "Bị chặn", color: "error" },
  done: { label: "Đã upload", color: "blue" },
};

export function UploadPage() {
  const run = useUploadDryRun();
  const upload = useUploadOrder();
  const approval = useResendApproval();
  const orders = run.data?.orders;
  const files = orders?.flatMap((o) => o.files) ?? [];
  const count = (verdict: UploadVerdict) =>
    files.filter((f) => f.verdict === verdict).length;
  const ready =
    orders?.filter((o) => o.files.some((f) => f.verdict === "upload")).length ??
    0;
  return (
    <Flex vertical gap={16}>
      <Typography.Title level={3} style={{ margin: 0 }}>
        Upload
      </Typography.Title>

      <div>
        <Button
          type="primary"
          loading={run.isFetching}
          disabled={upload.isPending || approval.isPending}
          onClick={() => void run.refetch()}
        >
          Kiểm tra và dọn file đã upload
        </Button>
      </div>
      {run.error && (
        <QueryError error={run.error} title="Không chạy thử được" />
      )}
      <UploadResult upload={upload} approval={approval} />
      {orders && orders.length === 0 && (
        <Empty description="Không còn file được gán đơn đang chờ upload." />
      )}
      {run.isFetching && (
        <ProgressPanel title="Kiểm tra đơn trên Industry" active />
      )}
      {(upload.isPending || approval.isPending) && (
        <ProgressPanel
          title={
            upload.isPending ? "Đang upload media" : "Đang gửi Pending Approval"
          }
          active
        />
      )}
      {upload.isPending && upload.variables && (
        <CancelUpload key={upload.submittedAt} pwOrderId={upload.variables.pwOrderId} />
      )}
      {orders && files.length > 0 && (
        <MetricGrid
          items={[
            { label: "Đơn sẵn sàng", value: ready, tone: "accent" },
            { label: "File chờ upload", value: count("upload") },
            {
              label: "Cần xem lại",
              value: count("review"),
              tone: count("review") ? "warning" : "default",
            },
            {
              label: "Bị chặn",
              value: count("blocked"),
              tone: count("blocked") ? "danger" : "default",
            },
          ]}
        />
      )}
      {orders?.map((order) => (
        <OrderCard
          key={order.key}
          order={order}
          // While anything is uploading or being checked, nothing else can be sent.
          busy={upload.isPending || approval.isPending || run.isFetching}
          upload={
            upload.variables?.pwOrderId === order.pwOrderId ? upload : undefined
          }
          approval={
            approval.variables === order.pwOrderId ? approval : undefined
          }
          onApprove={(pwOrderId) => {
            upload.reset();
            approval.mutate(pwOrderId, { onSettled: () => void run.refetch() });
          }}
          onUpload={(pwOrderId, mediaIds) => {
            approval.reset();
            upload.mutate(
              { pwOrderId, mediaIds },
              { onSettled: () => void run.refetch() },
            );
          }}
        />
      ))}
    </Flex>
  );
}

/** Stops the rest of an order being sent; the file already on its way still finishes. */
export function CancelUpload({ pwOrderId }: { pwOrderId: string }) {
  const cancel = useUploadCancel();
  return (
    <>
      <div>
        <Button
          danger
          loading={cancel.isPending}
          disabled={cancel.isSuccess}
          onClick={() => cancel.mutate(pwOrderId)}
        >
          {cancel.isSuccess ? "Đang huỷ…" : "Hủy upload"}
        </Button>
      </div>
      {cancel.error && <QueryError error={cancel.error} title="Chưa huỷ được" />}
    </>
  );
}

/**
 * What the last upload or resend did, as one notice. Shown apart from the order, which leaves once
 * it is done. A clean result goes away quickly; one that needs reading stays longer.
 */
export function UploadResult({
  upload,
  approval,
}: {
  upload: ReturnType<typeof useUploadOrder>;
  approval: ReturnType<typeof useResendApproval>;
}) {
  const sent = upload.data;
  const outcome = approval.data ?? sent?.approval;
  const like = outcome?.like;
  const problems = [
    ...new Set(sent?.failed.map((f) => f.reason)),
    ...(like?.notes ?? []),
  ];
  const [title, ...rest] = [
    sent?.uploaded.length
      ? `Industry đã nhận ${sent.uploaded.length} file.`
      : "",
    sent ? replaced(sent) : "",
    outcome ? approvalText(outcome) : "",
    like?.liked ? `Đã 👍 ${like.liked} bài trên Telegram.` : "",
    ...problems,
  ].filter(Boolean);
  const attention =
    problems.length > 0 || (!!outcome && outcome.state !== "confirmed");
  return (
    <>
      {upload.error && (
        <QueryError error={upload.error} title="Upload không được" />
      )}
      {approval.error && (
        <QueryError
          error={approval.error}
          title="Chưa chuyển được Pending Approval"
        />
      )}
      {title && (
        <Notify
          type={attention ? "warning" : "success"}
          title={title}
          description={rest.join(" ") || undefined}
          eventKey={approval.submittedAt || upload.submittedAt}
          placement="bottomRight"
          duration={attention ? 8 : 1.5}
        />
      )}
    </>
  );
}

export function OrderCard({
  order,
  busy,
  upload,
  onUpload,
  approval,
  onApprove,
}: {
  order: UploadOrderPlan;
  busy: boolean;
  upload?: ReturnType<typeof useUploadOrder> | undefined;
  onUpload: (pwOrderId: string, mediaIds: string[]) => void;
  approval?: ReturnType<typeof useResendApproval> | undefined;
  onApprove: (pwOrderId: string) => void;
}) {
  const sendable = order.files.filter(
    (f) => f.verdict === "upload" || f.verdict === "review",
  );
  const review = sendable.filter((f) => f.verdict === "review").length;
  const code = order.pwOrderId;
  const sent =
    order.files.length === 0 || order.files.some((f) => f.verdict === "done");
  return (
    <Card
      size="small"
      title={
        <Flex gap={8} align="center" wrap>
          <Typography.Text>Đơn {code ?? "không mã"}</Typography.Text>
          {order.status && <Tag>{order.status}</Tag>}
          {order.qcError && <Tag color="red">QC Lỗi → Hoàn Thiện</Tag>}
          {order.toRemove > 0 && (
            <Tag color="red">Sẽ xoá {order.toRemove} media cũ</Tag>
          )}
          {!!order.existing && (
            <Tag color="gold">Đã có {order.existing} media trên Industry</Tag>
          )}
        </Flex>
      }
      extra={
        code && (
          <Flex gap={8}>
            {sent && (
              <Popconfirm
                title={`Gửi lại đơn ${code} sang Pending Approval?`}
                okText="Gửi"
                cancelText="Hủy"
                onConfirm={() => onApprove(code)}
              >
                <Button
                  size="small"
                  disabled={busy || !!order.problem}
                  loading={!!approval?.isPending}
                >
                  Gửi lại Pending Approval
                </Button>
              </Popconfirm>
            )}
            {sendable.length > 0 && (
              <Popconfirm
                title={`Upload ${sendable.length} file vào đơn ${code} chuyển Pending Approval và 👍 trên Telegram?`}
                description={[
                  order.qcError ? "Chuyển đơn về Hoàn Thiện trước." : "",
                  order.toRemove > 0
                    ? `Xoá ${order.toRemove} media cũ trên Industry.`
                    : "",
                  review > 0
                    ? `Trong đó ${review} file cần xem lại.`
                    : "Gửi lên Industry và CRM thật, không hoàn tác được.",
                ]
                  .filter(Boolean)
                  .join(" ")}
                okText="Upload"
                cancelText="Hủy"
                onConfirm={() =>
                  onUpload(
                    code,
                    sendable.map((f) => f.mediaId),
                  )
                }
              >
                <Button
                  type="primary"
                  size="small"
                  disabled={busy || !!order.problem}
                  loading={!!upload?.isPending}
                >
                  Upload đơn này ({sendable.length})
                </Button>
              </Popconfirm>
            )}
          </Flex>
        )
      }
    >
      <Flex vertical gap={12}>
        {order.files.length === 0 && (
          <Typography.Text type="secondary">
            Chờ Pending Approval
          </Typography.Text>
        )}
        {order.problem && <Notify type="error" title={order.problem} />}
        <Flex gap={12} wrap>
          {order.files.map((file) => (
            // The order's problem is already shown once above its files.
            <FileTile key={file.mediaId} file={file} hidden={order.problem} />
          ))}
        </Flex>
      </Flex>
    </Card>
  );
}

function approvalText({ state, reason }: UploadApproval): string {
  if (state === "confirmed") return "Đơn đã sang Pending Approval trên CRM.";
  if (state === "statusSkipped") {
    return "Ảnh đã lưu. Đơn còn sản phẩm chưa hoàn thiện nên không chuyển Pending Approval.";
  }
  return `Ảnh đã lưu nhưng chưa xác nhận được Pending Approval. Có thể bấm “Gửi lại Pending Approval”.${reason ? ` (${reason})` : ""}`;
}

function FileTile({
  file,
  hidden,
}: {
  file: UploadFilePlan;
  hidden: string | null;
}) {
  const { notification } = App.useApp();
  const picture = useLibraryThumbnail(file.mediaId).data ?? null;
  const verdict = VERDICTS[file.verdict];
  return (
    <Flex vertical gap={4} style={{ width: SIZE }}>
      <MediaPreview
        mediaId={file.mediaId}
        mimeType={file.mimeType}
        picture={picture}
        label="video đã gán"
        width={SIZE}
        height={SIZE}
      />
      <div>
        <Tag color={verdict.color}>{verdict.label}</Tag>
        {file.mimeType.startsWith("video/") && <Tag>video</Tag>}
      </div>
      {file.reasons.filter((reason) => reason !== hidden).length > 0 && (
        <Button
          type="link"
          size="small"
          onClick={() =>
            notification.open({
              type: file.verdict === "blocked" ? "error" : "info",
              title: "Chi tiết file",
              description: file.reasons
                .filter((reason) => reason !== hidden)
                .join("; "),
            })
          }
        >
          Chi tiết file
        </Button>
      )}
    </Flex>
  );
}
