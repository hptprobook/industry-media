import { useEffect, useState } from "react";
import { App, Button, Card, Flex, Input, Tag, Typography } from "antd";
import { useSupplementCheck, useSupplementUpload } from "../../hooks/queries";
import { QueryError } from "../../components/QueryError";
import { Notify } from "../../components/Notify";

export function SupplementUpload({ albumKey, mediaIds, disabled, compact = false, onBusyChange }: {
  albumKey: string; mediaIds: string[]; disabled: boolean; compact?: boolean;
  onBusyChange?: (busy: boolean) => void;
}) {
  const [code, setCode] = useState("");
  const check = useSupplementCheck();
  const { notification } = App.useApp();
  const upload = useSupplementUpload((result) => notification.open({
    type: result.failed.length || !result.crmSynced || result.cleanupFailed ? "warning" : "success",
    title: `Industry đã nhận ${result.uploaded.length} file (${result.alreadyPresent.length} file đã có)`,
    description: [result.crmSynced ? "Đã đồng bộ CRM, giữ nguyên trạng thái đơn." : result.syncProblem,
      ...result.failed.map((file) => file.reason), result.cleanupFailed ? `Chưa dọn được ${result.cleanupFailed} file local.` : ""].filter(Boolean).join(" "),
    duration: result.crmSynced && result.failed.length === 0 ? 4 : 8,
  }));
  const input = { albumKey, pwOrderId: code.trim(), mediaIds };
  const valid = check.data && check.variables?.pwOrderId === input.pwOrderId
    && check.variables.albumKey === albumKey
    && check.variables.mediaIds.length === mediaIds.length
    && check.variables.mediaIds.every((id) => mediaIds.includes(id));
  const plan = valid ? check.data : undefined;
  const pending = check.isPending || upload.isPending;
  const busy = disabled || pending;
  useEffect(() => { onBusyChange?.(pending); return () => onBusyChange?.(false); }, [onBusyChange, pending]);
  const content = <Flex vertical gap={8}>
      <Flex gap={8} wrap>
        <Input aria-label={`Mã đơn bổ sung ${albumKey}`} placeholder="Nhập mã đơn đã upload Media" value={code}
          style={{ width: 280 }} disabled={busy} onChange={(event) => setCode(event.target.value)} />
        <Button disabled={busy || !code.trim() || mediaIds.length === 0} loading={check.isPending}
          onClick={() => { upload.reset(); check.mutate(input); }}>Tìm đơn để bổ sung</Button>
        <Button type="primary" loading={upload.isPending} disabled={busy || !plan || !!plan.problem}
          onClick={() => { if (plan) upload.mutate({ ...input, expectedFingerprint: plan.fingerprint }); }}>Upload bổ sung ({mediaIds.length})</Button>
      </Flex>
      {plan && <>
        <Flex gap={8} wrap><Typography.Text strong>Đơn {plan.pwOrderId}</Typography.Text><Tag>{plan.status}</Tag><Tag>Đã có {plan.existing} media</Tag></Flex>
        {plan.problem && <Notify type="error" title={plan.problem} />}
        {plan.files.map((file, index) => <Typography.Text key={file.mediaId} type={file.verdict === "blocked" ? "danger" : "secondary"}>
          {file.mimeType.startsWith("video/") ? "Video" : "Ảnh"} {index + 1}: {file.verdict === "done" ? "Đã có trên đơn, không gửi lại" : file.verdict === "blocked" ? "Bị chặn" : file.verdict === "review" ? "Cần kiểm tra lại" : "Sẽ thêm file"}{file.reasons.length > 0 && ` · ${file.reasons.join("; ")}`}
        </Typography.Text>)}
      </>}
      {check.error && <QueryError error={check.error} title="Không tìm/kiểm tra được đơn" />}
      {upload.error && <QueryError error={upload.error} title="Chưa bổ sung được file" />}
    </Flex>;
  return compact ? content : <Card size="small" title="Bổ sung file còn sót">{content}</Card>;
}
