import { Notify } from "./Notify";
import { toBackendError } from "../services/backend";

export function QueryError({
  error,
  title,
}: {
  error: unknown;
  title: string;
}) {
  const e = toBackendError(error);
  return (
    <Notify
      type={e.code === "NOT_IN_DESKTOP" ? "warning" : "error"}
      title={title}
      description={`${e.message} (${e.code})`}
    />
  );
}
