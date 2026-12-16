import { MediaGallery } from "../../components/MediaGallery";
import { MediaPreview } from "../../components/MediaPreview";
import { Notify } from "../../components/Notify";
import {
  App,
  Button,
  Card,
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
          {cancel.isSuccess ? "Đang cancel…" : "Cancel upload"}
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
    <MediaGallery title={`Media đơn ${code ?? "không mã"}`} items={order.files}>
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
                okText="Send"
                cancelText="Cancel"
                onConfirm={() => onApprove(code)}
              >
                <Button
                  size="small"
                  disabled={busy || !!order.problem}
                  loading={!!approval?.isPending}
                >
                  Resend Pending Approval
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
                cancelText="Cancel"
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
                  Upload ({sendable.length})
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
    </MediaGallery>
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
        label={`${file.mimeType.startsWith("video/") ? "video" : "ảnh"} đã gán`}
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
