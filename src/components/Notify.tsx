import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  type ReactNode,
} from "react";
import { App } from "antd";

type NoticeType = "success" | "info" | "warning" | "error";
type Notice = {
  type?: NoticeType;
  title: string;
  description?: ReactNode;
  eventKey?: string | number | undefined;
  placement?: "topRight" | "bottomRight" | undefined;
  /** Seconds on screen. */
  duration?: number | undefined;
};
const Context = createContext<((notice: Notice) => void) | null>(null);

export function NotificationsProvider({ children }: { children: ReactNode }) {
  const { notification } = App.useApp();
  const seen = useRef(new Map<string, number>());
  const emit = useCallback(
    ({
      type = "info",
      title,
      description,
      eventKey,
      placement = "topRight",
      duration,
    }: Notice) => {
      const key = `${type}:${title}:${typeof description === "string" ? description : ""}:${eventKey ?? "state"}`;
      const now = Date.now();
      if (now - (seen.current.get(key) ?? 0) < 60_000) return;
      // Polling errors are deduplicated, but new user actions have their own event key.
      seen.current.set(key, now);
      if (seen.current.size > 200) {
        for (const [entry, time] of seen.current)
          if (now - time > 60_000) seen.current.delete(entry);
      }
      notification.open({
        type,
        title,
        description,
        key,
        duration: duration ?? (type === "error" ? 8 : 5),
        placement,
      });
    },
    [notification],
  );
  return <Context.Provider value={emit}>{children}</Context.Provider>;
}

/** Declarative feedback: emits once for a state/action, leaves no block in the page layout. */
export function Notify({
  type = "info",
  title,
  description,
  eventKey,
  placement,
  duration,
}: Notice) {
  const emit = useContext(Context);
  useEffect(() => {
    emit?.({ type, title, description, eventKey, placement, duration });
  }, [emit, type, title, description, eventKey, placement, duration]);
  return null;
}
