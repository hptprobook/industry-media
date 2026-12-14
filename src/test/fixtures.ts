import type { AppConfig, AppPaths, AuditEvent, HealthReport, SystemInfo } from "../types/api";

export const configFixture: AppConfig = {
  version: 1,
  industryBaseUrl: null,
  dryRun: true,
  autoUploadEnabled: false,
  packagingAutoUploadEnabled: false,
  videoConcurrency: 1,
  diskQuotaMb: 20480,
  retentionDays: 30,
  logLevel: "info",
  aiEnabled: false,
  aiUrl: "http://127.0.0.1:11434",
  aiModel: null,
};

export const healthFixture: HealthReport = {
  ok: true,
  appVersion: "0.1.0",
  uptimeSeconds: 65,
  database: {
    ok: true,
    journalMode: "wal",
    foreignKeys: true,
    schemaVersion: 20261207000001,
    migrationsApplied: 1,
    migrationsKnown: 1,
  },
  databaseCheck: { ok: true, message: null },
  storageCheck: { ok: true, message: null },
  configCheck: { ok: true, message: null },
  secureStorageBackend: "macOS Keychain",
};

export const systemFixture: SystemInfo = {
  appVersion: "0.1.0",
  osName: "Darwin",
  osVersion: "26.7.1",
  kernelVersion: "25.6.0",
  arch: "x86_64",
  hostname: null,
  cpuCount: 8,
  cpuUsagePercent: 12.5,
  totalMemoryBytes: 16 * 1024 ** 3,
  usedMemoryBytes: 8 * 1024 ** 3,
  processMemoryBytes: 80 * 1024 ** 2,
  processCpuPercent: 0.4,
  dataDisk: { mountPoint: "/", totalBytes: 500 * 1024 ** 3, availableBytes: 200 * 1024 ** 3 },
  uptimeSeconds: 65,
};

export const pathsFixture: AppPaths = {
  dataDir: "/data",
  configFile: "/data/config.json",
  databaseFile: "/data/db/app.sqlite",
  sessionsDir: "/data/sessions",
  mediaOriginalDir: "/data/media/original",
  mediaProcessedDir: "/data/media/processed",
  modelsDir: "/data/models",
  cacheDir: "/cache",
  artworkCacheDir: "/cache/artwork",
  tempDir: "/cache/tmp",
  logsDir: "/logs",
};

export const auditFixture: AuditEvent[] = [
  {
    id: "1",
    occurredAt: "2026-12-07T08:00:00.000Z",
    actor: "system",
    action: "app.started",
    target: null,
    detail: null,
    correlationId: null,
  },
];
