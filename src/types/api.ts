export interface DesktopSettings {
  runInBackground: boolean;
  launchAtLogin: boolean;
}

// Mirrors Rust DTOs in src-tauri/src (serde camelCase). Keep in sync manually.

export type LogLevel = "error" | "warn" | "info" | "debug" | "trace";

export interface AppConfig {
  version: number;
  industryBaseUrl: string | null;
  dryRun: boolean;
  autoUploadEnabled: boolean;
  packagingAutoUploadEnabled: boolean;
  videoConcurrency: number;
  diskQuotaMb: number;
  retentionDays: number;
  logLevel: LogLevel;
  aiEnabled: boolean;
  aiModel: string | null;
  /** For the second look at files without an order; null uses `aiModel`. */
  aiReviewModel?: string | null;
}

/** Partial update; `industryBaseUrl: ""` clears the URL. */
export type ConfigUpdate = Partial<Omit<AppConfig, "version" | "industryBaseUrl" | "aiModel" | "aiReviewModel">> & {
  industryBaseUrl?: string;
  /** `""` clears the model. */
  aiModel?: string;
  aiReviewModel?: string;
};

export interface ReviewSummary {
  files: number;
  designs: number;
  matched: number;
  failed: number;
  items: { mediaId: string; name: string; matched: boolean; details: string[] }[];
}

export interface AiTest {
  text: string;
  elapsedMs: number;
}

export interface CheckResult {
  ok: boolean;
  message: string | null;
}

export interface DatabaseStatus {
  ok: boolean;
  journalMode: string;
  foreignKeys: boolean;
  schemaVersion: number | null;
  migrationsApplied: number;
  migrationsKnown: number;
}

export interface HealthReport {
  ok: boolean;
  appVersion: string;
  uptimeSeconds: number;
  database: DatabaseStatus | null;
  databaseCheck: CheckResult;
  storageCheck: CheckResult;
  configCheck: CheckResult;
  secureStorageBackend: string;
}

export interface DiskInfo {
  mountPoint: string;
  totalBytes: number;
  availableBytes: number;
}

export interface SystemInfo {
  appVersion: string;
  osName: string;
  osVersion: string;
  kernelVersion: string;
  arch: string;
  hostname: string | null;
  cpuCount: number;
  cpuUsagePercent: number;
  totalMemoryBytes: number;
  usedMemoryBytes: number;
  processMemoryBytes: number | null;
  /** Share of the whole machine (0-100), app and child processes, averaged. */
  processCpuPercent: number | null;
  /** Busy cores of the app and child processes. */
  processCpuCores: number | null;
  dataDisk: DiskInfo | null;
  uptimeSeconds: number;
}

export interface AppPaths {
  dataDir: string;
  configFile: string;
  databaseFile: string;
  sessionsDir: string;
  mediaOriginalDir: string;
  mediaProcessedDir: string;
  modelsDir: string;
  cacheDir: string;
  artworkCacheDir: string;
  tempDir: string;
  logsDir: string;
}

export interface AuditEvent {
  id: string;
  occurredAt: string;
  actor: "user" | "system";
  action: string;
  target: string | null;
  detail: string | null;
  correlationId: string | null;
}

export interface SecureStorageCheck {
  backend: string;
  ok: boolean;
  message: string | null;
}

export type AppErrorCode =
  | "VALIDATION"
  | "NOT_FOUND"
  | "DATABASE"
  | "MIGRATION"
  | "IO"
  | "CONFIG"
  | "SECURE_STORAGE"
  | "INTERNAL"
  | "NOT_IN_DESKTOP"
  | "UNKNOWN"
  | IndustryErrorCode
  | TelegramErrorCode;

// ---------- Industry (Phase 02) — mirrors src-tauri/src/industry ----------

export type IndustryErrorCode =
  | "INDUSTRY_NOT_CONFIGURED"
  | "INDUSTRY_INVALID_BASE_URL"
  | "INDUSTRY_INVALID_INPUT"
  | "INDUSTRY_NOT_LOGGED_IN"
  | "INDUSTRY_UNAUTHORIZED"
  | "INDUSTRY_FORBIDDEN"
  | "INDUSTRY_NOT_FOUND"
  | "INDUSTRY_REJECTED"
  | "INDUSTRY_RATE_LIMITED"
  | "INDUSTRY_SERVER_ERROR"
  | "INDUSTRY_UNEXPECTED_STATUS"
  | "INDUSTRY_TIMEOUT"
  | "INDUSTRY_TLS"
  | "INDUSTRY_NETWORK"
  | "INDUSTRY_CANCELLED"
  | "INDUSTRY_DECODE"
  | "INDUSTRY_IO";

export interface IndustryHealth {
  status: string;
  db: string | null;
}

export interface ConnectionTest {
  health: IndustryHealth;
  latencyMs: number;
}

export interface NamedRef {
  name: string | null;
  code: string | null;
}

export interface IndustryUser {
  id: string;
  email: string | null;
  fullName: string | null;
  role: NamedRef | null;
  factory: NamedRef | null;
  permission: string[];
}

/** Never contains the token. `expiresAt` is unix seconds from the JWT `exp` claim. */
export type IndustrySession =
  | { state: "notConfigured" }
  | { state: "loggedOut" }
  | { state: "expired" }
  | {
      state: "active";
      user: IndustryUser;
      expiresAt: number | null;
      canReadOrders: boolean;
      canUploadMedia: boolean;
    }
  | {
      state: "unverified";
      userId: string;
      expiresAt: number | null;
      errorCode: string;
    };

export interface IndustryLoginInput {
  email: string;
  password: string;
}

export interface PendingMediaQuery {
  pageIndex: number;
  totalItem: number;
  q?: string;
  lookbackDays?: number;
}

export interface PendingMediaItem {
  subBarcode: string;
  pwOrderId: string | null;
  status: string | null;
  sku: string | null;
  quantity: number | null;
  orderName: string | null;
  productType: string | null;
  priority: unknown;
  dateReceived: string | null;
  orderId: { id: string | null } | null;
}

export interface PendingMediaPage {
  items: PendingMediaItem[];
  total: number;
  pageIndex: number;
  totalItem: number;
}

export interface MediaCapture {
  id: string;
  subBarcode: string;
  pwOrderId: string | null;
  orderId: string | null;
  fileUrl: string | null;
  fileName: string | null;
  mimeType: string | null;
  size: number | null;
  uploadedBy: { email: string | null; fullName: string | null } | null;
  createdAt: string | null;
}

// ---------- Telegram (Phase 03) — mirrors src-tauri/src/telegram ----------

export type TelegramErrorCode =
  | "TG_NOT_CONFIGURED"
  | "TG_INVALID_CREDENTIALS"
  | "TG_INVALID_PHONE"
  | "TG_INVALID_CODE"
  | "TG_INVALID_PASSWORD"
  | "TG_WRONG_STEP"
  | "TG_FLOOD_WAIT"
  | "TG_SIGNUP_REQUIRED"
  | "TG_SESSION_REVOKED"
  | "TG_NETWORK"
  | "TG_SESSION_STORAGE"
  | "TG_REJECTED"
  | "TG_INTERNAL"
  | "TG_MEDIA_UNAVAILABLE";

export type TelegramState =
  "notConfigured" | "loggedOut" | "awaitingCode" | "awaitingPassword" | "authorized" | "offline";

export interface TelegramUser {
  /** String: Telegram ids can exceed Number.MAX_SAFE_INTEGER. */
  id: string;
  displayName: string;
  username: string | null;
  phoneMasked: string | null;
}

export interface TelegramStatus {
  state: TelegramState;
  /** Not secret. The API hash is never returned by the backend. */
  apiId: number | null;
  phoneMasked: string | null;
  passwordHint: string | null;
  user: TelegramUser | null;
  hasStoredSession: boolean;
  errorCode: string | null;
}

export interface TelegramCredentialsInput {
  apiId: number;
  apiHash: string;
}

// ---------- Telegram monitoring (Phase 04). Telegram ids are strings. ----------

export interface TelegramChat {
  chatId: string;
  kind: "group" | "supergroup" | "channel";
  title: string;
  username: string | null;
  protected: boolean;
  monitored: boolean;
  workflow: "media" | "packaging";
}

export interface MonitoredChat {
  workflow: "media" | "packaging";
  chatId: string;
  title: string;
  backfillRemaining: number;
  lastSyncedAt: string | null;
  lastErrorCode: string | null;
}

export type DownloadStatus = "pending" | "downloading" | "completed" | "failed" | "skipped";

export interface MonitorStatus {
  connected: boolean;
  pausedSeconds: number;
  lastErrorCode: string | null;
  quotaExceeded: boolean;
  chats: MonitoredChat[];
  counts: Record<DownloadStatus, number> & { completedBytes: number };
  usedBytes: number;
  quotaBytes: number;
}

export interface TelegramMedia {
  id: string;
  chatId: string;
  chatTitle: string;
  messageId: number;
  groupedId: string | null;
  messageDate: string;
  caption: string;
  mediaType: "photo" | "video" | "document";
  mimeType: string;
  fileSize: number | null;
  localFilePath: string | null;
  downloadStatus: DownloadStatus;
  errorCode: string | null;
}

export interface MediaListQuery {
  chatId: string | null;
  status: DownloadStatus | null;
  limit: number;
  offset: number;
}

export interface MediaPage {
  items: TelegramMedia[];
  total: number;
}

export type LibraryKind = "all" | "image" | "video";

export interface LibraryQuery {
  kind: LibraryKind;
  limit: number;
  offset: number;
}

export interface LibraryItem {
  id: string;
  chatTitle: string;
  messageDate: string;
  mimeType: string;
  fileSize: number | null;
  caption: string;
  confirmed: boolean;
}

export interface LibraryDeleted {
  deleted: number;
  failed: number;
}

export interface LibraryPage {
  items: LibraryItem[];
  total: number;
  totalBytes: number;
}

export type JobCategory =
  "telegram_sync" | "download" | "artwork_index" | "image_processing" | "video_processing" | "upload" | "cleanup";

export type JobState = "pending" | "running" | "completed" | "failed" | "cancelled";

export interface QueueSummary extends Record<JobState, number> {
  category: JobCategory;
  /** False for queues whose worker belongs to a later phase. */
  active: boolean;
  concurrency: number;
  paused: boolean;
}

export interface Job {
  id: string;
  category: JobCategory;
  jobType: string;
  label: string;
  priority: number;
  state: JobState;
  attempts: number;
  maxAttempts: number;
  timeoutSeconds: number;
  progress: number;
  /** What a running job is doing now, in words; the progress is for this step. */
  step?: string | null;
  /** Unix milliseconds. */
  scheduledAt: number;
  lastError: string | null;
  createdAt: number;
  updatedAt: number;
}

export interface JobListQuery {
  category: JobCategory | null;
  state: JobState | null;
  limit: number;
  offset: number;
}

export interface JobPage {
  items: Job[];
  total: number;
}

// ---------- Artwork matching (Phase 13) — mirrors src-tauri/src/commands/artwork.rs ----------

export interface ArtworkCounts {
  orders: number;
  ordersWithoutArtwork: number;
  picturesReady: number;
  picturesFailed: number;
  picturesUnsupported: number;
  picturesWaiting: number;
  lastSyncedAt: string | null;
  confirmed: number;
  confirmedTop1: number;
  confirmedTop5: number;
  mediaTotal: number;
  /** Media the active AI model was asked about. */
  mediaReady: number;
}

export interface AutomationStatus {
  phase: string;
  plannedOrders: number;
  finishedOrders: number;
  uploadedFiles: number;
  failedOrders: number;
  unmatchedFiles: number;
  ambiguousFiles: number;
  currentOrder: string | null;
  message: string | null;
}

export interface ArtworkOverview {
  ffmpegFound: boolean;
  syncing: boolean;
  syncError: string | null;
  automation: AutomationStatus;
  counts: ArtworkCounts;
  /** `[error code, number of pictures]` */
  errors: [string, number][];
  /** Media held back until there is enough to ask the AI about. */
  aiWaiting: { pictures: number; since: number } | null;
}

export interface ArtworkOrder {
  /** Fetched by code, not part of the Media queue. */
  pinned: boolean;
  subBarcode: string;
  pwOrderId: string | null;
  orderName: string | null;
  productType: string | null;
  sku: string | null;
}

export interface ArtworkPhoto {
  /** The AI's reason, when it suggested this photo. */
  aiNote?: string | null;
  needsReview?: boolean;
  /** Word read differently by one letter: [on the artwork, on the product]. */
  nearMiss?: [string, string] | null;
  mediaId: string;
  rank: number;
  /** Confidence the AI reported, 0 to 1. */
  similarity: number | null;
  /** Words of the artwork read in this media. */
  words: string[];
  picture: string | null;
  chatTitle: string;
  messageDate: string;
  mediaType: string;
  mimeType: string;
  caption: string;
  confirmed: boolean;
}

export interface ArtworkOrderMatch {
  order: ArtworkOrder;
  /** Small pictures for the list; open the full one with `artworkFull`. */
  artwork: string[];
  /** The key of each picture in `artwork`. */
  artworkKeys?: string[];
  /** Words read in the artwork. Empty when the artwork has no lettering the AI read. */
  words: string[];
  photos: ArtworkPhoto[];
  /** Media the user marked as wrong for this order. */
  rejected: number;
}

export interface ArtworkRejectInput {
  mediaId: string;
  subBarcode: string;
}

export interface ArtworkOrderPage {
  items: ArtworkOrderMatch[];
  total: number;
  /** Orders with media to show; they come first. */
  suggested?: number;
}

export interface ArtworkConfirmAllInput {
  subBarcode: string;
  picks: { mediaId: string; rank: number; similarity?: number }[];
}

export interface ArtworkConfirmInput {
  mediaId: string;
  subBarcode?: string;
  rank?: number;
  similarity?: number;
}

export interface AlbumAssigned {
  subBarcode: string;
  pwOrderId: string | null;
}

export interface AlbumSuggestion {
  needsReview?: boolean;
  /** Word read differently by one letter: [on the artwork, on the product]. */
  nearMiss?: [string, string] | null;
  subBarcode: string;
  similarity: number | null;
  words: string[];
}

export interface AlbumFile {
  supplement?: {
    pwOrderId: string;
    state: "reserved" | "uploaded" | "synced";
    error: string | null;
  } | null;
  mediaId: string;
  mimeType: string;
  assigned: AlbumAssigned | null;
  suggestions: AlbumSuggestion[];
  /** Why the file was or was not given to an order. */
  details?: string[];
}

export interface Album {
  key: string;
  chatTitle: string;
  messageDate: string;
  caption: string;
  downloading: number;
  failed: number;
  files: AlbumFile[];
}

export interface AlbumOrderChoice {
  subBarcode: string;
  pwOrderId: string | null;
  picture: string | null;
}

export interface AlbumPage {
  items: Album[];
  total: number;
  orders: AlbumOrderChoice[];
}

export type UploadVerdict = "upload" | "review" | "blocked" | "done";

export interface UploadFilePlan {
  mediaId: string;
  mimeType: string;
  size: number | null;
  verdict: UploadVerdict;
  reasons: string[];
}

export interface UploadOrderPlan {
  key: string;
  pwOrderId: string | null;
  status: string | null;
  existing: number | null;
  problem: string | null;
  /** On Industry's QC Lỗi tab: the upload moves it to Hoàn Thiện first. */
  qcError: boolean;
  /** Old media the upload deletes from Industry before sending. */
  toRemove: number;
  files: UploadFilePlan[];
}

export interface UploadOutcome {
  uploaded: string[];
  failed: { mediaId: string; reason: string }[];
  approval: UploadApproval | null;
  /** The order was moved from QC Lỗi to Hoàn Thiện. */
  reopened: boolean;
  /** Industry media deleted before sending. */
  removed: string[];
}

export interface UploadApproval {
  state: "confirmed" | "statusSkipped" | "failed";
  reason: string | null;
  /** The Telegram 👍 that follows; null when there was nothing to like. */
  like: { liked: number; notes: string[] } | null;
}

export interface UploadDryRun {
  orders: UploadOrderPlan[];
}

export interface MediaRef {
  mediaId: string;
  mimeType: string;
}

export interface OrderMedia {
  assigned: MediaRef[];
  /** Unassigned files of the same Telegram groups. */
  siblings: MediaRef[];
}

export interface PackagingIgnoreInput {
  albumKey: string;
  mediaIds: string[];
  ignored: boolean;
}
export interface PackagingPhoto {
  ignored: boolean;
  mediaId: string;
  mimeType: string;
  downloadStatus: string;
  state: "pending" | "ready" | "review" | "uploaded";
  detectedCode: string | null;
  manualCode: string | null;
  reason: string | null;
}
export interface PackagingAlbum {
  key: string;
  chatTitle: string;
  messageDate: string;
  monitored: boolean;
  photos: PackagingPhoto[];
}
export interface PackagingOverview {
  status: {
    running: boolean;
    phase: string;
    total: number;
    scanned: number;
    ready: number;
    uploaded: number;
    failed: number;
    held: number;
    message: string | null;
  };
  albums: { items: PackagingAlbum[]; total: number };
  /** Photos uploaded by hand that are still waiting or being sent. */
  queue: PackagingQueued[];
  downloading: boolean;
  scanning: boolean;
  counts: { toDownload: number; toScan: number; toUpload: number };
}
export type PackagingStep = "download" | "scan";
export interface PackagingQueued {
  mediaId: string;
  albumKey: string;
  orderCode: string;
  sending: boolean;
}
export interface PackagingManualInput {
  albumKey: string;
  orderCode: string;
  mediaIds: string[];
}
export interface PackagingManualResult {
  uploaded: string[];
  failed: [string, string][];
}

export interface SupplementInput {
  expectedFingerprint?: string;
  albumKey: string;
  pwOrderId: string;
  mediaIds: string[];
}
export interface SupplementPlan {
  fingerprint: string;
  pwOrderId: string;
  status: string;
  existing: number;
  files: UploadFilePlan[];
  problem: string | null;
}
export interface SupplementOutcome {
  uploaded: string[];
  alreadyPresent: string[];
  failed: { mediaId: string; reason: string }[];
  crmSynced: boolean;
  syncProblem: string | null;
  cleanupFailed: number;
}

/** Fractions of the photo's width and height, from its top-left corner. */
export interface PackagingPoint {
  x: number;
  y: number;
}
/** Corners of the boxed part: top-left, top-right, bottom-right, bottom-left. */
export interface PackagingRegionInput {
  mediaId: string;
  corners: PackagingPoint[];
}
