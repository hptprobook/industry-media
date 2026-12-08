import { Component, type ErrorInfo, type ReactNode } from "react";
import { Button, Result, Typography } from "antd";

interface Props {
  children: ReactNode;
}

interface State {
  error: Error | null;
}

/** Chặn lỗi render để không còn cửa sổ trắng; hiển thị thông báo và cho tải lại. */
export class ErrorBoundary extends Component<Props, State> {
  override state: State = { error: null };

  static getDerivedStateFromError(error: Error): State {
    return { error };
  }

  override componentDidCatch(error: Error, info: ErrorInfo) {
    console.error("UI render error", error, info.componentStack);
  }

  override render() {
    const { error } = this.state;
    if (!error) return this.props.children;
    return (
      <Result
        status="error"
        title="Giao diện gặp lỗi"
        subTitle={<Typography.Text code>{error.message}</Typography.Text>}
        extra={
          <Button type="primary" onClick={() => window.location.reload()}>
            Tải lại
          </Button>
        }
      />
    );
  }
}
