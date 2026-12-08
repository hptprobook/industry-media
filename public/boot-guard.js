// Hiển thị lỗi khởi động thay vì cửa sổ trắng khi bundle chính không chạy được.
(function () {
  "use strict";
  var shown = false;
  function show(msg) {
    var root = document.getElementById("root");
    if (shown || !root || root.childElementCount > 0) return;
    shown = true;
    var box = document.createElement("div");
    box.style.cssText = "font:14px -apple-system,Segoe UI,sans-serif;padding:32px;color:#222";
    var h = document.createElement("h3");
    h.textContent = "Không khởi động được giao diện";
    var pre = document.createElement("pre");
    pre.style.cssText = "white-space:pre-wrap;background:#f5f5f5;padding:12px;border-radius:6px";
    pre.textContent = String(msg);
    box.appendChild(h);
    box.appendChild(pre);
    root.appendChild(box);
  }
  window.addEventListener("error", function (e) {
    show(e.message || (e.target && e.target.src ? "Không tải được " + e.target.src : "Lỗi không xác định"));
  }, true);
  window.addEventListener("unhandledrejection", function (e) {
    show(e.reason && e.reason.message ? e.reason.message : e.reason);
  });
  window.addEventListener("load", function () {
    setTimeout(function () {
      show("Bundle giao diện không render sau 8 giây (có thể bị chặn bởi CSP).");
    }, 8000);
  });
})();
