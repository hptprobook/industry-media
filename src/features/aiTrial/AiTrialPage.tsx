import { useState } from "react";
import { Alert, App, Button, Card, Flex, Image, Select, Table, Tag, Typography, Upload } from "antd";
import { UploadOutlined } from "@ant-design/icons";
import { useMutation, useQuery } from "@tanstack/react-query";
import { useNavigate } from "../../app/navigation";
import { useConfig } from "../../hooks/queries";
import { backend, toBackendError } from "../../services/backend";
import type { AiCost, AiPick } from "../../types/api";

interface Picture {
  id: string;
  name: string;
  /** What the table and thumbnails show; the first frame for a video. */
  url: string;
  /** What is sent to the model: the picture itself, or the frames of a video. */
  frames: string[];
}

interface Result {
  /** `null` when the model left this product out of its answer. */
  pick: AiPick | null;
  /** Which paid call answered it, counted from 1. */
  call: number;
  id: string;
  name: string;
  url: string;
  /** The design it chose, when it chose one. */
  design?: Picture | undefined;
}

const ACCEPT = "image/jpeg,image/png,image/webp";
const ACCEPT_WITH_VIDEO = `${ACCEPT},video/mp4,video/quicktime,.mov,.mp4`;
const MAX_BYTES = 15 * 1024 * 1024;
const MAX_VIDEO_BYTES = 200 * 1024 * 1024;
/** The same limits as the real run. */
const MAX_DESIGNS = 16;
const MAX_PICTURES = 30;

/** Products in the order added, at most `MAX_PICTURES` pictures per call; a video is not split. */
const toCalls = (products: Picture[]) => {
  const calls: Picture[][] = [];
  let held = MAX_PICTURES;
  for (const product of products) {
    if (held + product.frames.length > MAX_PICTURES) {
      calls.push([]);
      held = 0;
    }
    calls[calls.length - 1]?.push(product);
    held += product.frames.length;
  }
  return calls;
};

const isVideo = (file: File) => file.type.startsWith("video/") || /\.(mov|mp4)$/i.test(file.name);

const readPicture = (file: File) =>
  new Promise<Picture>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const url = String(reader.result);
      resolve({ id: crypto.randomUUID(), name: file.name, url, frames: [url] });
    };
    reader.onerror = () => reject(new Error("Không đọc được file"));
    reader.readAsDataURL(file);
  });

/** A video is cut into frames on this computer, the same way as synced videos. */
const readVideo = async (file: File): Promise<Picture> => {
  const frames = (await backend.aiVideoFrames(await file.arrayBuffer())).map((f) => `data:image/jpeg;base64,${f}`);
  return {
    id: crypto.randomUUID(),
    name: file.name,
    url: frames[0] ?? "",
    frames,
  };
};

/** The backend takes base64 without the `data:...;base64,` prefix. */
const base64 = (url: string) => url.slice(url.indexOf(",") + 1);

export function AiTrialPage() {
  const navigate = useNavigate();
  const config = useConfig().data;
  const { message } = App.useApp();
  const hasKey = useQuery({
    queryKey: ["ai", "hasKey"],
    queryFn: () => backend.aiHasKey(),
  });
  const models = useMutation({ mutationFn: () => backend.aiListModels() });
  const [picked, setPicked] = useState<string>();
  const [designs, setDesigns] = useState<Picture[]>([]);
  const [photos, setPhotos] = useState<Picture[]>([]);
  const [results, setResults] = useState<Result[]>([]);
  const [costs, setCosts] = useState<AiCost[]>([]);

  const model = picked ?? config?.aiModel ?? undefined;
  const names = models.data ?? (config?.aiModel ? [config.aiModel] : []);

  const run = useMutation({
    // One call after another, so what is already paid for stays on screen if a later one fails.
    mutationFn: async (input: { model: string; designs: Picture[]; photos: Picture[] }) => {
      setResults([]);
      setCosts([]);
      const shown = input.designs.map((d) => base64(d.url));
      for (const [index, products] of toCalls(input.photos).entries()) {
        const { picks, cost } = await backend.aiPickDesign(
          input.model,
          shown,
          products.map((p) => p.frames.map(base64)),
        );
        setCosts((done) => [...done, cost]);
        setResults((done) => [
          ...done,
          ...products.map((product, i) => {
            const pick = picks[i] ?? null;
            return {
              pick,
              call: index + 1,
              id: product.id,
              name: product.name,
              url: product.url,
              design: pick ? input.designs[pick.choice - 1] : undefined,
            };
          }),
        ]);
      }
    },
  });

  const cut = useMutation({
    mutationFn: readVideo,
    onSuccess: (video) => setPhotos((all) => [...all, video]),
    onError: (error, file) => void message.error(`${file.name}: ${toBackendError(error).message}`),
  });

  const add = (file: File, keep: (p: Picture) => void) => {
    const limit = isVideo(file) ? MAX_VIDEO_BYTES : MAX_BYTES;
    if (file.size > limit) void message.error(`${file.name} lớn hơn ${limit / 1024 / 1024} MB`);
    else if (isVideo(file)) cut.mutate(file);
    else void readPicture(file).then(keep);
    return Upload.LIST_IGNORE;
  };
  const clear = () => {
    setResults([]);
    setCosts([]);
    run.reset();
  };
  const failure = models.error ?? run.error;
  const calls = toCalls(photos).length;

  return (
    <Flex vertical gap={16}>
      <Alert
        type="info"
        showIcon
        message="Thử AI bằng ảnh bạn tự chọn. Không đụng tới đơn thật, không lưu, không upload. Mỗi lần gọi model vẫn tính tiền trên ViLao."
      />
      {hasKey.data === false && (
        <Alert
          type="warning"
          showIcon
          message="Chưa có API key ViLao"
          action={<Button onClick={() => navigate("settings")}>Mở Cài đặt</Button>}
        />
      )}
      <Card title="Model">
        <Flex gap={8} wrap>
          <Select
            showSearch
            aria-label="Model"
            placeholder="Bấm “Tải danh sách model”"
            value={model ?? null}
            onChange={setPicked}
            options={names.map((name) => ({ value: name, label: name }))}
            style={{ minWidth: 320 }}
          />
          <Button disabled={!hasKey.data} loading={models.isPending} onClick={() => models.mutate()}>
            Tải danh sách model
          </Button>
        </Flex>
      </Card>
      <Card title={`1. Ảnh artwork (thiết kế), tối đa ${MAX_DESIGNS}`}>
        <Flex vertical gap={8} align="flex-start">
          <Flex gap={8} wrap>
            <Upload
              multiple
              accept={ACCEPT}
              showUploadList={false}
              beforeUpload={(file) =>
                add(file, (p) => {
                  setDesigns((all) => [...all, p].slice(0, MAX_DESIGNS));
                  clear();
                })
              }
            >
              <Button icon={<UploadOutlined />} disabled={run.isPending || designs.length >= MAX_DESIGNS}>
                Thêm artwork
              </Button>
            </Upload>
            {designs.length > 0 && (
              <Button
                disabled={run.isPending}
                onClick={() => {
                  setDesigns([]);
                  clear();
                }}
              >
                Xóa hết artwork
              </Button>
            )}
          </Flex>
          <Flex gap={8} wrap>
            {designs.map((d, i) => (
              <Flex key={d.id} vertical align="center">
                <Image src={d.url} alt={d.name} height={120} />
                <Typography.Text type="secondary">{`Số ${i + 1}`}</Typography.Text>
              </Flex>
            ))}
          </Flex>
          <Typography.Text type="secondary">
            Nên thêm cả một mẫu gần giống nhưng khác tên, để xem model có chọn nhầm không.
          </Typography.Text>
        </Flex>
      </Card>
      <Card title="2. Ảnh hoặc video sản phẩm (chọn được nhiều file)">
        <Flex vertical gap={8} align="flex-start">
          <Flex gap={8} wrap>
            <Upload
              multiple
              accept={ACCEPT_WITH_VIDEO}
              showUploadList={false}
              beforeUpload={(file) =>
                add(file, (p) => {
                  setPhotos((all) => [...all, p]);
                })
              }
            >
              <Button icon={<UploadOutlined />} loading={cut.isPending} disabled={run.isPending}>
                Thêm ảnh / video
              </Button>
            </Upload>
            {photos.length > 0 && (
              <Button
                disabled={run.isPending}
                onClick={() => {
                  setPhotos([]);
                  clear();
                }}
              >
                Xóa hết
              </Button>
            )}
          </Flex>
          <Flex gap={8} wrap>
            {photos.flatMap((p) =>
              p.frames.map((frame, i) => (
                <Flex key={`${p.id}-${i}`} vertical align="center">
                  <Image src={frame} alt={p.name} height={120} />
                  {p.frames.length > 1 && <Typography.Text type="secondary">{`Khung ${i + 1}`}</Typography.Text>}
                </Flex>
              )),
            )}
          </Flex>
          <Typography.Text type="secondary">
            Ảnh JPG, PNG, WEBP tối đa 15 MB. Video MOV, MP4 tối đa 200 MB, được chụp 1 khung hình. Mỗi lần gọi gửi tối
            đa {MAX_PICTURES} ảnh, model trả lời riêng cho từng file.
          </Typography.Text>
        </Flex>
      </Card>
      <Flex>
        <Button
          type="primary"
          loading={run.isPending}
          disabled={!hasKey.data || !model || designs.length === 0 || photos.length === 0 || cut.isPending}
          onClick={() => model && run.mutate({ model, designs, photos })}
        >
          Tìm artwork khớp
          {photos.length > 0 ? ` (${calls} lần gọi)` : ""}
        </Button>
      </Flex>
      {failure && <Alert type="error" showIcon message={toBackendError(failure).message} />}
      {results.length > 0 && (
        <Card title="Kết quả">
          <Table<Result>
            rowKey="id"
            dataSource={results}
            pagination={false}
            columns={[
              {
                title: "Sản phẩm",
                render: (_, r) => <Image src={r.url} alt={r.name} height={64} />,
              },
              {
                title: "Artwork model chọn",
                render: (_, r) =>
                  r.design ? (
                    <Flex gap={8} align="center">
                      <Image src={r.design.url} alt={r.design.name} height={64} />
                      <Tag color="success">{`Số ${r.pick?.choice}`}</Tag>
                    </Flex>
                  ) : r.pick ? (
                    <Tag color="error">Không cái nào</Tag>
                  ) : (
                    <Tag color="warning">Model không trả lời</Tag>
                  ),
              },
              {
                title: "Độ tin",
                render: (_, r) => (r.design && r.pick ? `${Math.round(r.pick.confidence * 100)}%` : ""),
              },
              { title: "Lý do", render: (_, r) => r.pick?.reason },
              { title: "Lần gọi", render: (_, r) => r.call },
            ]}
          />
          {costs.map((cost, i) => (
            <Typography.Paragraph key={i} type="secondary">
              {`Lần gọi ${i + 1}: ${cost.inputTokens} token vào / ${cost.outputTokens} ra, ${(cost.elapsedMs / 1000).toFixed(1)} giây`}
            </Typography.Paragraph>
          ))}
        </Card>
      )}
    </Flex>
  );
}
