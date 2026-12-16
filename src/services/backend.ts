import { invoke, isTauri, type InvokeArgs, type InvokeOptions } from "@tauri-apps/api/core";
import type {
  ReviewSummary,
  DesktopSettings,
  AlbumPage,
  SupplementInput,
  SupplementPlan,
  SupplementOutcome,
  PackagingOverview,
  PackagingManualInput,
  PackagingRegionInput,
  PackagingIgnoreInput,
  PackagingStep,
  PackagingManualResult,
  AppConfig,
  AiPicks,
  AiTest,
  UploadApproval,
  UploadDryRun,
  OrderMedia,
  UploadOutcome,
  AppErrorCode,
  AppPaths,
  AuditEvent,
  ConfigUpdate,
  ConnectionTest,
  HealthReport,
  IndustryLoginInput,
  IndustrySession,
  MediaCapture,
  PendingMediaPage,
  PendingMediaQuery,
  SecureStorageCheck,
  TelegramCredentialsInput,
  TelegramStatus,
  TelegramChat,
  MonitorStatus,
  MediaListQuery,
  MediaPage,
  SystemInfo,
  JobCategory,
  JobListQuery,
  JobPage,
  QueueSummary,
  ArtworkOverview,
  ArtworkOrderPage,
  ArtworkConfirmAllInput,
  ArtworkConfirmInput,
  ArtworkRejectInput,
  LibraryDeleted,
  LibraryKind,
  LibraryPage,
  LibraryQuery,
} from "../types/api";

export class BackendError extends Error {
  readonly code: AppErrorCode;

  constructor(code: AppErrorCode, message: string) {
    super(message);
    this.name = "BackendError";
    this.code = code;
  }
}

export function toBackendError(err: unknown): BackendError {
  if (err instanceof BackendError) return err;
  if (typeof err === "object" && err !== null && "code" in err && "message" in err) {
    const e = err as { code: unknown; message: unknown };
    return new BackendError(String(e.code) as AppErrorCode, String(e.message));
  }
  return new BackendError("UNKNOWN", typeof err === "string" ? err : "Lỗi không xác định");
}

async function call<T>(cmd: string, args?: InvokeArgs, options?: InvokeOptions): Promise<T> {
  if (!isTauri()) {
    throw new BackendError(
      "NOT_IN_DESKTOP",
      "Giao diện đang chạy ngoài ứng dụng desktop; không gọi được Rust backend.",
    );
  }
  try {
    return await (options ? invoke<T>(cmd, args, options) : invoke<T>(cmd, args));
  } catch (err) {
    throw toBackendError(err);
  }
}

export const backend = {
  desktopGetSettings: () => call<DesktopSettings>("desktop_get_settings"),
  desktopUpdateSettings: (settings: DesktopSettings) => call<DesktopSettings>("desktop_update_settings", { settings }),
  packagingList: (filter: string, limit: number, offset: number) =>
    call<PackagingOverview>("packaging_list", { filter, limit, offset }),
  packagingSetIgnored: (input: PackagingIgnoreInput) => call<number>("packaging_set_ignored", { input }),
  packagingSetStep: (step: PackagingStep, running: boolean) => call<null>("packaging_set_step", { step, running }),
  packagingScan: (rescan = false) => call<boolean>("packaging_scan", { rescan }),
  packagingUpload: (input: PackagingManualInput) => call<PackagingManualResult>("packaging_upload", { input }),
  packagingReadRegion: (input: PackagingRegionInput) => call<string>("packaging_read_region", { input }),
  telegramSetChatWorkflow: (input: { chatId: string; workflow: "media" | "packaging" }) =>
    call<null>("telegram_set_chat_workflow", input),
  libraryImport: async (file: File) =>
    call<{ mediaId: string }>("library_import", new Uint8Array(await file.arrayBuffer()), {
      headers: { "x-file-name": encodeURIComponent(file.name) },
    }),
  libraryList: (query: LibraryQuery) => call<LibraryPage>("library_list", { query }),
  libraryIds: (kind: LibraryKind) => call<string[]>("library_ids", { kind }),
  libraryThumbnail: (mediaId: string) => call<string | null>("library_thumbnail", { mediaId }),
  libraryVideo: (mediaId: string) => call<ArrayBuffer>("library_video", { mediaId }),
  libraryDelete: (ids: string[]) => call<LibraryDeleted>("library_delete", { ids }),
  artworkOverview: () => call<ArtworkOverview>("artwork_overview"),
  artworkSync: () => call<boolean>("artwork_sync"),
  artworkNoteAdd: (subBarcode: string | undefined, mediaIds: string[], note: string) =>
    call<string>("artwork_note_add", { subBarcode: subBarcode ?? null, mediaIds, note }),
  artworkClean: () => call<{ answers: number; files: number }>("artwork_clean"),
  artworkRescan: () => call<null>("artwork_rescan"),
  artworkAskAiNow: () => call<null>("artwork_ask_ai_now"),
  artworkAddOrder: (code: string) => call<number>("artwork_add_order", { code }),
  artworkRemoveOrder: (code: string) => call<null>("artwork_remove_order", { code }),
  artworkOrders: (limit: number, offset: number) => call<ArtworkOrderPage>("artwork_orders", { limit, offset }),
  artworkConfirm: (input: ArtworkConfirmInput) => call<null>("artwork_confirm", { input }),
  artworkReject: (input: ArtworkRejectInput) => call<null>("artwork_reject", { input }),
  artworkRestoreRejected: (subBarcode: string) => call<null>("artwork_restore_rejected", { subBarcode }),
  artworkConfirmAll: (input: ArtworkConfirmAllInput) => call<null>("artwork_confirm_all", { input }),
  supplementCheck: (input: SupplementInput) => call<SupplementPlan>("supplement_check", { input }),
  supplementUpload: (input: SupplementInput) => call<SupplementOutcome>("supplement_upload", { input }),
  albumList: (limit: number, offset: number) => call<AlbumPage>("album_list", { limit, offset }),
  albumAssign: (subBarcode: string, mediaIds: string[]) => call<null>("album_assign", { subBarcode, mediaIds }),
  albumUnassign: (mediaIds: string[]) => call<null>("album_unassign", { mediaIds }),
  uploadCheck: (pwOrderId: string) => call<UploadDryRun>("upload_check", { pwOrderId }),
  orderMedia: (pwOrderId: string) => call<OrderMedia>("order_media", { pwOrderId }),
  resendApproval: (pwOrderId: string) => call<UploadApproval>("resend_approval", { pwOrderId }),
  uploadOrder: (pwOrderId: string, mediaIds: string[]) => call<UploadOutcome>("upload_order", { pwOrderId, mediaIds }),
  uploadCancel: (pwOrderId: string) => call<null>("upload_cancel", { pwOrderId }),
  healthCheck: () => call<HealthReport>("health_check"),
  getSystemInfo: () => call<SystemInfo>("get_system_info"),
  getAppPaths: () => call<AppPaths>("get_app_paths"),
  getConfig: () => call<AppConfig>("get_config"),
  updateConfig: (update: ConfigUpdate) => call<AppConfig>("update_config", { update }),
  aiHasKey: () => call<boolean>("ai_has_key"),
  /** Write-only: the key goes to the OS keychain and is never read back. `""` removes it. */
  aiSetKey: (key: string) => call<boolean>("ai_set_key", { key }),
  /** Paid: compares every file without an order with all designs again. */
  aiReviewLeftovers: () => call<ReviewSummary>("ai_review_leftovers"),
  aiListModels: () => call<string[]>("ai_list_models"),
  aiTest: (model: string) => call<AiTest>("ai_test", { model }),
  /** One paid call: which of the designs each product (its pictures) was made from. */
  aiPickDesign: (model: string, designs: string[], products: string[][]) =>
    call<AiPicks>("ai_pick_design", { model, designs, products }),
  /** The video goes as the raw request body; the frames come back as base64 JPEG. Free. */
  aiVideoFrames: (video: ArrayBuffer) => call<string[]>("ai_video_frames", video),
  listAuditEvents: (limit = 50, offset = 0) => call<AuditEvent[]>("list_audit_events", { limit, offset }),
  checkSecureStorage: () => call<SecureStorageCheck>("check_secure_storage"),
  industryTestConnection: () => call<ConnectionTest>("industry_test_connection"),
  /** The password goes straight to Rust for one login request; it is never kept in JS state. */
  industryLogin: (input: IndustryLoginInput) => call<IndustrySession>("industry_login", { input }),
  industryLogout: () => call<IndustrySession>("industry_logout"),
  industryGetSession: (verify: boolean) => call<IndustrySession>("industry_get_session", { verify }),
  industryListPendingMedia: (query: PendingMediaQuery) =>
    call<PendingMediaPage>("industry_list_pending_media", { query }),
  telegramGetStatus: () => call<TelegramStatus>("telegram_get_status"),
  telegramRestore: () => call<TelegramStatus>("telegram_restore"),
  telegramSaveCredentials: (input: TelegramCredentialsInput) =>
    call<TelegramStatus>("telegram_save_credentials", { input }),
  telegramClearCredentials: () => call<TelegramStatus>("telegram_clear_credentials"),
  telegramRequestCode: (phone: string) => call<TelegramStatus>("telegram_request_code", { input: { phone } }),
  telegramSubmitCode: (code: string) => call<TelegramStatus>("telegram_submit_code", { input: { code } }),
  telegramSubmitPassword: (password: string) =>
    call<TelegramStatus>("telegram_submit_password", { input: { password } }),
  telegramCancelLogin: () => call<TelegramStatus>("telegram_cancel_login"),
  telegramLogout: () => call<TelegramStatus>("telegram_logout"),
  telegramListChats: () => call<TelegramChat[]>("telegram_list_chats"),
  telegramSetChatMonitored: (input: { chatId: string; monitored: boolean; rightsConfirmed: boolean }) =>
    call<null>("telegram_set_chat_monitored", { input }),
  telegramSyncHistory: (input: { chatId: string; count: number }) => call<null>("telegram_sync_history", { input }),
  telegramMonitorStatus: () => call<MonitorStatus>("telegram_monitor_status"),
  telegramListMedia: (query: MediaListQuery) => call<MediaPage>("telegram_list_media", { query }),
  telegramRetryFailedMedia: () => call<number>("telegram_retry_failed_media"),
  jobsOverview: () => call<QueueSummary[]>("jobs_overview"),
  jobsList: (query: JobListQuery) => call<JobPage>("jobs_list", { query }),
  jobsCancel: (id: string) => call<null>("jobs_cancel", { id }),
  jobsRetry: (id: string) => call<null>("jobs_retry", { id }),
  jobsRetryFailed: (category: JobCategory | null) => call<number>("jobs_retry_failed", { category }),
  /** `category: null` applies to every queue. */
  jobsSetPaused: (input: { category: JobCategory | null; paused: boolean }) => call<null>("jobs_set_paused", input),
  industryFindMediaByBarcode: (subBarcode: string) =>
    call<MediaCapture[]>("industry_find_media_by_barcode", { subBarcode }),
};

export type Backend = typeof backend;
