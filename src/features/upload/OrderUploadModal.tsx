import { ProgressPanel } from "../../components/ProgressPanel";
import { Flex, Modal, Spin, Typography } from "antd";
import { QueryError } from "../../components/QueryError";
import {
  useResendApproval,
  useUploadCheck,
  useUploadOrder,
} from "../../hooks/queries";
import { CancelUpload, OrderCard, UploadResult } from "./OrderUploadReview";

/** Checks one order on Industry, then uploads it on the user's click. */
export function OrderUploadModal({
  pwOrderId,
  onClose,
}: {
  pwOrderId: string;
  onClose: () => void;
}) {
  const check = useUploadCheck(pwOrderId);
  const upload = useUploadOrder();
  const approval = useResendApproval();
  const busy = upload.isPending || approval.isPending;
  const order = check.data?.orders[0];
  return (
    // Closing while sending would hide what happened.
    <Modal
      open
      width={760}
      title="Upload lên Industry"
      footer={null}
      closable={!busy}
      mask={{ closable: false }}
      keyboard={!busy}
      onCancel={() => !busy && onClose()}
    >
      {check.isLoading && (
        <Flex gap={8} align="center">
          <Spin /> Đang kiểm tra đơn trên Industry…
        </Flex>
      )}
      <Flex vertical gap={12}>
        {busy && (
          <ProgressPanel
            title={
              upload.isPending
                ? `Đang upload đơn ${pwOrderId}`
                : "Đang gửi Pending Approval"
            }
            active
          />
        )}
        {upload.isPending && (
          <CancelUpload key={upload.submittedAt} pwOrderId={pwOrderId} />
        )}
        {check.error && (
          <QueryError error={check.error} title="Không kiểm tra được đơn" />
        )}
        <UploadResult upload={upload} approval={approval} />
        {check.data && !order && (
          <Typography.Text>Đơn này không còn file chờ upload.</Typography.Text>
        )}
        {order && (
          <OrderCard
            order={order}
            busy={busy || check.isFetching}
            upload={upload.variables ? upload : undefined}
            approval={approval.variables ? approval : undefined}
            onApprove={(code) => {
              upload.reset();
              approval.mutate(code, { onSettled: () => void check.refetch() });
            }}
            onUpload={(code, mediaIds) => {
              approval.reset();
              upload.mutate(
                { pwOrderId: code, mediaIds },
                { onSettled: () => void check.refetch() },
              );
            }}
          />
        )}
      </Flex>
    </Modal>
  );
}
