import {
  useMutation,
  useQuery,
  useQueryClient,
  type QueryClient,
} from "@tanstack/react-query";
import { backend, BackendError, toBackendError } from "../services/backend";
import type {
  ConfigUpdate,
  SupplementInput,
  SupplementOutcome,
  PackagingManualInput,
  PackagingRegionInput,
  PackagingIgnoreInput,
  PackagingStep,
  IndustryLoginInput,
  PendingMediaQuery,
  TelegramCredentialsInput,
  TelegramStatus,
  MediaListQuery,
  JobCategory,
  JobListQuery,
  ArtworkConfirmAllInput,
  ArtworkConfirmInput,
  ArtworkRejectInput,
  LibraryQuery,
} from "../types/api";

export const queryKeys = {
  health: ["health"] as const,
  systemInfo: ["systemInfo"] as const,
  paths: ["paths"] as const,
  config: ["config"] as const,
  audit: (limit: number, offset: number) => ["audit", limit, offset] as const,
  industrySession: (verify: boolean) =>
    ["industry", "session", verify] as const,
  telegram: ["telegram", "status"] as const,
  industryPending: (q: PendingMediaQuery) =>
    ["industry", "pending", q] as const,
};

export const useHealth = () =>
  useQuery({
    queryKey: queryKeys.health,
    queryFn: backend.healthCheck,
    refetchInterval: 30_000,
  });

export const useSystemInfo = () =>
  useQuery({
    queryKey: queryKeys.systemInfo,
    queryFn: backend.getSystemInfo,
    refetchInterval: 15_000,
  });

export const useAppPaths = () =>
  useQuery({
    queryKey: queryKeys.paths,
    queryFn: backend.getAppPaths,
    staleTime: Infinity,
  });

export const useConfig = () =>
  useQuery({ queryKey: queryKeys.config, queryFn: backend.getConfig });

export const useAuditEvents = (limit: number, offset: number) =>
  useQuery({
    queryKey: queryKeys.audit(limit, offset),
    queryFn: () => backend.listAuditEvents(limit, offset),
  });

export function useUpdateConfig() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (update: ConfigUpdate) => backend.updateConfig(update),
    onSuccess: (config) => {
      qc.setQueryData(queryKeys.config, config);
      void qc.invalidateQueries({ queryKey: ["audit"] });
      void qc.invalidateQueries({ queryKey: ["industry"] });
      void qc.invalidateQueries({ queryKey: queryKeys.health });
    },
  });
}

export function useCheckSecureStorage() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: backend.checkSecureStorage,
    onSettled: () => void qc.invalidateQueries({ queryKey: ["audit"] }),
  });
}

// ---------- Industry ----------

/** `verify=true` calls `GET /auth/me`; keep it off for frequently rendered places. */
export const useIndustrySession = (verify: boolean) =>
  useQuery({
    queryKey: queryKeys.industrySession(verify),
    queryFn: () => backend.industryGetSession(verify),
    staleTime: verify ? 60_000 : 10_000,
  });

export const useIndustryPendingMedia = (
  query: PendingMediaQuery,
  enabled: boolean,
) =>
  useQuery({
    queryKey: queryKeys.industryPending(query),
    queryFn: () => backend.industryListPendingMedia(query),
    enabled,
  });

export function useIndustryTestConnection() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: backend.industryTestConnection,
    onSettled: () => void qc.invalidateQueries({ queryKey: ["audit"] }),
  });
}

function useSessionMutation<TVars = undefined>(
  fn: (v: TVars) => ReturnType<typeof backend.industryLogout>,
) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: fn,
    onSuccess: (session) => {
      qc.setQueryData(queryKeys.industrySession(true), session);
      qc.setQueryData(queryKeys.industrySession(false), session);
    },
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: ["audit"] });
      void qc.invalidateQueries({ queryKey: ["industry", "pending"] });
    },
  });
}

export const useIndustryLogin = () =>
  useSessionMutation((input: IndustryLoginInput) =>
    backend.industryLogin(input),
  );

export const useIndustryLogout = () =>
  useSessionMutation(() => backend.industryLogout());

// ---------- Telegram ----------

export const useTelegramStatus = () =>
  useQuery({
    queryKey: queryKeys.telegram,
    queryFn: backend.telegramGetStatus,
    staleTime: 5_000,
    // Poll only while a restore may still be running in the background.
    refetchInterval: (q) =>
      q.state.data?.state === "offline" ? 15_000 : false,
  });

/** Every Telegram command returns the new status, which replaces the cached one. Secret variables
 * (API hash, OTP, 2FA password) live only in memory for the life of the mutation: `gcTime: 0` drops
 * them from the mutation cache as soon as the observer unmounts; nothing is persisted. */
function useTelegramMutation<TVars = void>(
  fn: (v: TVars) => Promise<TelegramStatus>,
) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: fn,
    gcTime: 0,
    onSuccess: (status) => qc.setQueryData(queryKeys.telegram, status),
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: ["audit"] });
      // A failed step may still have changed state (e.g. session revoked): resync.
      void qc.invalidateQueries({ queryKey: queryKeys.telegram });
    },
  });
}

export const useTelegramSaveCredentials = () =>
  useTelegramMutation((input: TelegramCredentialsInput) =>
    backend.telegramSaveCredentials(input),
  );
export const useTelegramClearCredentials = () =>
  useTelegramMutation(() => backend.telegramClearCredentials());
export const useTelegramRequestCode = () =>
  useTelegramMutation((phone: string) => backend.telegramRequestCode(phone));
export const useTelegramSubmitCode = () =>
  useTelegramMutation((code: string) => backend.telegramSubmitCode(code));
export const useTelegramSubmitPassword = () =>
  useTelegramMutation((password: string) =>
    backend.telegramSubmitPassword(password),
  );
export const useTelegramCancelLogin = () =>
  useTelegramMutation(() => backend.telegramCancelLogin());
export const useTelegramLogout = () =>
  useTelegramMutation(() => backend.telegramLogout());
export const useTelegramRestore = () =>
  useTelegramMutation(() => backend.telegramRestore());

// ---------- Telegram monitoring ----------

export const useTelegramChats = (enabled: boolean) =>
  useQuery({
    queryKey: ["telegram", "chats"],
    queryFn: backend.telegramListChats,
    enabled,
    // Listing dialogs costs Telegram requests: only refresh when asked.
    staleTime: Infinity,
  });

export const useTelegramMonitorStatus = () =>
  useQuery({
    queryKey: ["telegram", "monitor"],
    queryFn: backend.telegramMonitorStatus,
    refetchInterval: 3_000,
  });

export const useTelegramMedia = (query: MediaListQuery) =>
  useQuery({
    queryKey: ["telegram", "media", query],
    queryFn: () => backend.telegramListMedia(query),
    refetchInterval: 5_000,
    placeholderData: (previous) => previous,
  });

function useMonitorMutation<TVars, TResult>(
  fn: (v: TVars) => Promise<TResult>,
) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: fn,
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: ["telegram"] });
      void qc.invalidateQueries({ queryKey: ["audit"] });
    },
  });
}

export const useSetChatMonitored = () =>
  useMonitorMutation(backend.telegramSetChatMonitored);
export const useSetChatWorkflow = () =>
  useMonitorMutation(backend.telegramSetChatWorkflow);
export const useSyncHistory = () =>
  useMonitorMutation(backend.telegramSyncHistory);
export const useRetryFailedMedia = () =>
  useMonitorMutation<undefined, number>(() =>
    backend.telegramRetryFailedMedia(),
  );

// ---------- Job queue ----------

export const useJobsOverview = () =>
  useQuery({
    queryKey: ["jobs", "overview"],
    queryFn: backend.jobsOverview,
    refetchInterval: 3_000,
  });

export const useJobs = (query: JobListQuery) =>
  useQuery({
    queryKey: ["jobs", "list", query],
    queryFn: () => backend.jobsList(query),
    refetchInterval: 3_000,
    placeholderData: (previous) => previous,
  });

function useJobMutation<TVars, TResult>(fn: (v: TVars) => Promise<TResult>) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: fn,
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: ["jobs"] });
      // Download jobs mirror their state onto media rows.
      void qc.invalidateQueries({ queryKey: ["telegram", "media"] });
      void qc.invalidateQueries({ queryKey: ["audit"] });
    },
  });
}

export const useCancelJob = () =>
  useJobMutation((id: string) => backend.jobsCancel(id));
export const useRetryJob = () =>
  useJobMutation((id: string) => backend.jobsRetry(id));
export const useRetryFailedJobs = () =>
  useJobMutation((category: JobCategory | null) =>
    backend.jobsRetryFailed(category),
  );
export const useSetQueuePaused = () => useJobMutation(backend.jobsSetPaused);

// ---------- Artwork matching ----------

export const useArtworkOverview = () =>
  useQuery({
    queryKey: ["artwork", "overview"],
    queryFn: backend.artworkOverview,
    refetchInterval: 3_000,
  });

/** Refresh partial matches while indexing; keep one query per page during a sync. */
export const useArtworkOrders = (limit: number, offset: number) => {
  const overview = useArtworkOverview().data;
  const counts = overview?.counts;
  // Read the page again only when what it shows can have changed. The queue is read every minute
  // (`lastSyncedAt`), and polling during a sync re-sent the whole page every 3 seconds.
  const version = counts
    ? [
        overview.syncing,
        counts.orders,
        counts.mediaReady,
        counts.mediaTotal,
        counts.confirmed,
      ].join(":")
    : "";
  return useQuery({
    queryKey: ["artwork", "orders", limit, offset, version],
    queryFn: () => backend.artworkOrders(limit, offset),
    placeholderData: (previous) => previous,
    // Thumbnails are large; discard pages from previous syncs instead of retaining their data URLs.
    gcTime: 0,
    staleTime: Infinity,
  });
};

export function useArtworkSync() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => backend.artworkSync(),
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: ["artwork", "overview"] });
      void qc.invalidateQueries({ queryKey: ["jobs"] });
    },
  });
}

/** Both throw AI work away, so every screen that shows it is read again. */
function useArtworkReset<T>(run: () => Promise<T>) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: run,
    onSettled: () =>
      Promise.all(
        ["artwork", "albums", "jobs"].map((key) =>
          qc.invalidateQueries({ queryKey: [key] }),
        ),
      ),
  });
}

export const useArtworkClean = () =>
  useArtworkReset(() => backend.artworkClean());
export const useArtworkRescan = () =>
  useArtworkReset(() => backend.artworkRescan());

export function useArtworkAskAiNow() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => backend.artworkAskAiNow(),
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: ["artwork", "overview"] });
      void qc.invalidateQueries({ queryKey: ["jobs"] });
    },
  });
}

export function useArtworkAddOrder() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (code: string) => backend.artworkAddOrder(code),
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: ["artwork"] });
      void qc.invalidateQueries({ queryKey: ["jobs"] });
    },
  });
}

export function useArtworkRemoveOrder() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (code: string) => backend.artworkRemoveOrder(code),
    onSettled: () => void qc.invalidateQueries({ queryKey: ["artwork"] }),
  });
}

export function useArtworkConfirmAll() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (input: ArtworkConfirmAllInput) =>
      backend.artworkConfirmAll(input),
    // Stays pending until the lists are redrawn, so nothing is chosen from an outdated one.
    onSuccess: () =>
      Promise.all([
        qc.invalidateQueries({ queryKey: ["artwork", "overview"] }),
        qc.invalidateQueries({ queryKey: ["artwork", "orders"] }),
        qc.invalidateQueries({ queryKey: ["orderMedia"] }),
      ]),
  });
}

export function useArtworkConfirm() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (input: ArtworkConfirmInput) => backend.artworkConfirm(input),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["artwork", "overview"] });
      void qc.invalidateQueries({ queryKey: ["artwork", "orders"] });
      void qc.invalidateQueries({ queryKey: ["orderMedia"] });
    },
  });
}

/** Marks one media as wrong for an order, or takes back every such answer of an order. */
export function useArtworkReject() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (
      input: ArtworkRejectInput | { restore: string } | { subBarcode: string; mediaIds: string[] },
    ) =>
      "restore" in input
        ? backend.artworkRestoreRejected(input.restore)
        : "mediaIds" in input
          ? backend.artworkRejectAll(input.subBarcode, input.mediaIds)
          : backend.artworkReject(input),
    // Stays pending until the lists are redrawn, so nothing is clicked on an outdated one.
    onSuccess: () =>
      Promise.all(
        ["artwork", "albums"].map((key) =>
          qc.invalidateQueries({ queryKey: [key] }),
        ),
      ),
  });
}

// ---------- Upload ----------

export function refreshAfterUpload(qc: QueryClient) {
  return Promise.all(
    ["library", "albums", "artwork", "orderMedia", "telegram"].map((key) =>
      qc.invalidateQueries({ queryKey: [key] }),
    ),
  );
}

export const useOrderMedia = (pwOrderId: string) =>
  useQuery({
    queryKey: ["orderMedia", pwOrderId],
    queryFn: () => backend.orderMedia(pwOrderId),
  });

/** The dry run of one order, asked when its dialog is opened from the upload queue. */
export const useUploadCheck = (pwOrderId: string) =>
  useQuery({
    queryKey: ["upload", "check", pwOrderId],
    queryFn: () => backend.uploadCheck(pwOrderId),
    retry: false,
    gcTime: 0,
    staleTime: Infinity,
    refetchOnWindowFocus: false,
  });

/** Sends one order's files to Industry. Never retried by itself. */
export function useUploadOrder() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({
      pwOrderId,
      mediaIds,
    }: {
      pwOrderId: string;
      mediaIds: string[];
    }) => backend.uploadOrder(pwOrderId, mediaIds),
    retry: false,
    onSettled: () => refreshAfterUpload(qc),
  });
}

export const useUploadCancel = () =>
  useMutation({
    mutationFn: (pwOrderId: string) => backend.uploadCancel(pwOrderId),
  });

// ---------- Albums ----------

/** Polled only while a shown album is still downloading; the answer is heavy. */
export const useAlbums = (limit: number, offset: number) =>
  useQuery({
    queryKey: ["albums", limit, offset],
    queryFn: () => backend.albumList(limit, offset),
    refetchInterval: 5_000,
    placeholderData: (previous) => previous,
  });

/** Gives files to an order, or takes them back when no order is named. */
export function useAlbumAssign() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({
      subBarcode,
      mediaIds,
    }: {
      subBarcode?: string;
      mediaIds: string[];
    }) =>
      subBarcode
        ? backend.albumAssign(subBarcode, mediaIds)
        : backend.albumUnassign(mediaIds),
    // Stays pending until the list is redrawn, so nothing is chosen from an outdated one.
    onSettled: () =>
      Promise.all(
        ["albums", "artwork", "orderMedia"].map((key) =>
          qc.invalidateQueries({ queryKey: [key] }),
        ),
      ),
  });
}

export function useReviewLeftovers() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => backend.aiReviewLeftovers(),
    // Also on failure: what was answered before it is already saved.
    onSettled: () =>
      Promise.all(
        ["albums", "artwork"].map((key) =>
          qc.invalidateQueries({ queryKey: [key] }),
        ),
      ),
  });
}

// ---------- Library ----------

export const useLibrary = (query: LibraryQuery) =>
  useQuery({
    queryKey: ["library", "list", query],
    queryFn: () => backend.libraryList(query),
    refetchInterval: 10_000,
    placeholderData: (previous) => previous,
  });

/** A downloaded file never changes, so its preview is asked for once. */
/** `downloaded` keeps a photo that is still on its way from being remembered as having no picture. */
export const useLibraryThumbnail = (mediaId: string, downloaded = true) =>
  useQuery({
    queryKey: ["library", "thumbnail", mediaId],
    queryFn: () => backend.libraryThumbnail(mediaId),
    enabled: downloaded,
    staleTime: Infinity,
  });

export function useLibraryImport() {
  const qc = useQueryClient();
  return useMutation({
    retry: false,
    mutationFn: async (files: File[]) => {
      const result: {
        imported: number;
        failed: { name: string; reason: string }[];
      } = { imported: 0, failed: [] };
      if (files.length > 100)
        throw new BackendError("VALIDATION", "Chọn tối đa 100 ảnh mỗi lần");
      for (const file of files) {
        try {
          if (file.size === 0 || file.size > 20 * 1024 * 1024)
            throw new BackendError(
              "VALIDATION",
              "Ảnh phải có dung lượng từ 1 byte đến 20 MB",
            );
          await backend.libraryImport(file);
          result.imported += 1;
        } catch (error) {
          result.failed.push({
            name: file.name,
            reason: toBackendError(error).message,
          });
        }
      }
      return result;
    },
    onSettled: () =>
      Promise.all(
        ["library", "albums", "artwork"].map((key) =>
          qc.invalidateQueries({ queryKey: [key] }),
        ),
      ),
  });
}

export function useLibraryDelete() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (ids: string[]) => backend.libraryDelete(ids),
    onSettled: () => {
      for (const key of [
        ["library", "list"],
        ["albums"],
        ["telegram"],
        ["artwork"],
        ["orderMedia"],
      ]) {
        void qc.invalidateQueries({ queryKey: key });
      }
    },
  });
}

export function useResendApproval() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (pwOrderId: string) => backend.resendApproval(pwOrderId),
    retry: false,
    onSettled: () => refreshAfterUpload(qc),
  });
}

// ---------- Packaging photos (OrderID) ----------
export const usePackagingAlbums = (filter: string, page: number) =>
  useQuery({
    queryKey: ["packaging", filter, page],
    queryFn: () => backend.packagingList(filter, 10, (page - 1) * 10),
    // Faster while something can still be cancelled.
    refetchInterval: (query) =>
      query.state.data?.queue?.length ? 1_000 : 3_000,
    retry: false,
  });
export function usePackagingScan() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => backend.packagingScan(true),
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: ["packaging"] });
      void qc.invalidateQueries({ queryKey: ["jobs"] });
    },
  });
}
export function usePackagingSetStep() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({
      step,
      running,
    }: {
      step: PackagingStep;
      running: boolean;
    }) => backend.packagingSetStep(step, running),
    onSettled: () =>
      Promise.all(
        ["packaging", "jobs", "audit"].map((key) =>
          qc.invalidateQueries({ queryKey: [key] }),
        ),
      ),
  });
}
export function usePackagingUpload() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (input: PackagingManualInput) => backend.packagingUpload(input),
    retry: false,
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: ["packaging"] });
      void qc.invalidateQueries({ queryKey: ["audit"] });
    },
  });
}

export function useSupplementCheck() {
  return useMutation({
    mutationFn: (input: SupplementInput) => backend.supplementCheck(input),
    retry: false,
  });
}
export function useSupplementUpload(
  onSuccess?: (result: SupplementOutcome) => void,
) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (input: SupplementInput) => backend.supplementUpload(input),
    retry: false,
    ...(onSuccess ? { onSuccess } : {}),
    onSettled: () => refreshAfterUpload(qc),
  });
}

export function usePackagingReadRegion() {
  return useMutation({
    mutationFn: (input: PackagingRegionInput) =>
      backend.packagingReadRegion(input),
    retry: false,
  });
}
export function usePackagingSetIgnored() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (input: PackagingIgnoreInput) =>
      backend.packagingSetIgnored(input),
    retry: false,
    onSettled: () =>
      Promise.all(
        ["packaging", "audit"].map((key) =>
          qc.invalidateQueries({ queryKey: [key] }),
        ),
      ),
  });
}
