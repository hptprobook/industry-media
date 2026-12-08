import { describe, expect, it } from "vitest";
import { formatBytes, formatDuration, percent, validateIndustryUrl } from "./format";

describe("formatBytes", () => {
  it("formats units", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(1536)).toBe("1.5 KB");
    expect(formatBytes(8 * 1024 ** 3)).toBe("8.0 GB");
    expect(formatBytes(null)).toBe("—");
    expect(formatBytes(-1)).toBe("—");
  });
});

describe("formatDuration", () => {
  it("formats in Vietnamese", () => {
    expect(formatDuration(5)).toBe("5 giây");
    expect(formatDuration(125)).toBe("2 phút 5 giây");
    expect(formatDuration(3720)).toBe("1 giờ 2 phút");
  });
});

describe("percent", () => {
  it("clamps and guards zero total", () => {
    expect(percent(1, 4)).toBe(25);
    expect(percent(5, 4)).toBe(100);
    expect(percent(1, 0)).toBe(0);
  });
});

describe("validateIndustryUrl", () => {
  it("accepts https and empty", () => {
    expect(validateIndustryUrl("")).toBeNull();
    expect(validateIndustryUrl("https://industry.example.com/api")).toBeNull();
  });
  it("rejects unsafe urls", () => {
    expect(validateIndustryUrl("http://x.com")).toMatch(/HTTPS/);
    expect(validateIndustryUrl("abc")).toMatch(/không hợp lệ/);
    expect(validateIndustryUrl("https://u:p@x.com")).toMatch(/đăng nhập/);
    expect(validateIndustryUrl("https://x.com/?t=1")).toMatch(/query/);
  });
});
