import { Flex, Typography } from "antd";
import { useTelegramStatus } from "../../hooks/queries";
import { ChatsCard } from "./ChatsCard";
import { MediaCard } from "./MediaCard";
import { TelegramConnectionCard } from "./TelegramConnectionCard";

export function TelegramPage() {
  const authorized = useTelegramStatus().data?.state === "authorized";
  return (
    <Flex vertical gap={16}>
      <Typography.Title level={3} style={{ margin: 0 }}>
        Telegram
      </Typography.Title>
      <TelegramConnectionCard />
      {authorized && (
        <>
          <ChatsCard />
          <MediaCard />
        </>
      )}
    </Flex>
  );
}
