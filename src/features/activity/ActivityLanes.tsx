import { Button, Progress } from "antd";
import { RightOutlined } from "@ant-design/icons";
import {
  useArtworkOverview,
  useConfig,
  useJobs,
  useJobsOverview,
  useTelegramMonitorStatus,
} from "../../hooks/queries";
import { useNavigate } from "../../app/navigation";
import { activityLanes, type Lane, type LaneState } from "./activity";

const RUNNING = { category: null, state: "running" as const, limit: 10, offset: 0 };
const FAILED = { category: null, state: "failed" as const, limit: 1, offset: 0 };

/** Everything the app does on its own, gathered from the queries the pages already poll. */
export function useActivity(): Lane[] {
  const monitor = useTelegramMonitorStatus();
  const artwork = useArtworkOverview();
  const config = useConfig();
  const queues = useJobsOverview();
  const running = useJobs(RUNNING);
  const failed = useJobs(FAILED);
  return activityLanes({
    monitor: monitor.data,
    artwork: artwork.data,
    config: config.data,
    queues: queues.data,
    running: running.data?.items,
    failed: failed.data?.items,
  });
}

const STATE_LABELS: Record<LaneState, string> = {
  running: "Đang chạy",
  waiting: "Đang chờ",
  idle: "Nghỉ",
  warning: "Cần chú ý",
  error: "Lỗi",
};

export function LaneDot({ state }: { state: LaneState }) {
  return <span className={`lane-dot lane-${state}`} aria-label={STATE_LABELS[state]} />;
}

/** One row per line of work: state, what it does now, and where to look at it. */
export function ActivityLanes({ onOpen, only }: { onOpen?: () => void; only?: string[] }) {
  const lanes = useActivity().filter((lane) => !only || only.includes(lane.key));
  const navigate = useNavigate();
  return (
    <div className={only ? "lanes lanes-inline" : "lanes"}>
      {lanes.map((lane) => (
        <div key={lane.key} className={`lane lane-row-${lane.state}`}>
          <LaneDot state={lane.state} />
          <div className="lane-body">
            <div className="lane-head">
              <span className="lane-title">{lane.title}</span>
              <span className={`lane-state lane-state-${lane.state}`}>{STATE_LABELS[lane.state]}</span>
            </div>
            <div className="lane-headline">{lane.headline}</div>
            {lane.percent !== undefined && (
              <Progress percent={lane.percent} size="small" status="active" />
            )}
            {lane.detail && <div className="lane-detail">{lane.detail}</div>}
          </div>
          {!only && <Button
            type="text"
            size="small"
            aria-label={`Mở ${lane.title}`}
            icon={<RightOutlined />}
            onClick={() => {
              navigate(lane.page);
              onOpen?.();
            }}
          />}
        </div>
      ))}
    </div>
  );
}
