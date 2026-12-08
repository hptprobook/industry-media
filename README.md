# Industry Media Automation Desktop

Ứng dụng desktop local-first (Tauri 2 + Rust + React) để tự động thu thập ảnh/video Media từ Telegram,
nhận diện đơn hàng và upload vào hệ thống Industry qua HTTPS.

> **Trạng thái: Phase 06 và 13.** Đã có Telegram, hàng đợi, đọc barcode trên ảnh và gợi ý đơn theo artwork;
> chưa tự gán đơn và chưa upload.
> Xem [ROADMAP.md](ROADMAP.md).

## Có gì ở Phase 01

- Cửa sổ desktop tiếng Việt: Tổng quan, Cài đặt, Nhật ký.
- Rust core: quản lý thư mục dữ liệu theo OS, cấu hình (`config.json`) có validation, SQLite + migrations
  (WAL, foreign keys, busy timeout), structured logging JSON xoay vòng theo ngày, audit trail, abstraction
  kho bảo mật (OS keychain), lệnh health / system info.
- Mặc định an toàn: **dry-run bật**, **auto-upload tắt** (và không thể bật cho tới Phase 09).

## Telegram (Phase 03–04)

Vào trang **Telegram**: nhập API ID/hash (my.telegram.org), đăng nhập, bật theo dõi group/channel bạn có
quyền sử dụng media. Chỉ tin mới được tải; tin cũ dùng nút **Đồng bộ**. Không cần mở Telegram Desktop.

## Hàng đợi (Phase 05)

Trang **Hàng đợi** hiển thị job tải media và dọn dẹp: tiến độ, hủy, thử lại, tạm dừng/tiếp tục. Job được
lưu trong SQLite nên còn nguyên sau khi tắt ứng dụng.

Tin đã có người like 👍 thì không tải (like một ảnh tính cho cả album). App kiểm tra lúc đọc tin và lúc tải.
Khi app đang mở và Telegram đã đăng nhập, tác vụ nền còn tự kiểm tra lại media trong các group đang theo dõi,
nghỉ 2 phút giữa các lượt. Ảnh/video đã tải mà sau đó được like sẽ tự bị xoá khỏi thư viện local,
kể cả media đã xác nhận đơn, cùng thumbnail và kết quả nhận diện/so ảnh. Một tin được like thì dọn cả album.
Tin nhắn và media trên Telegram vẫn giữ nguyên. Media đã dọn không được tải lại khi đồng bộ lịch sử.
Lỗi mạng/tin không còn đọc được không được xem là like; FLOOD_WAIT được tôn trọng và file xoá lỗi được thử lại.

## Nhận diện (Phase 06)

Ảnh đã tải được tự quét barcode ngay trên máy. Trang **Nhận diện** hiển thị mã đọc được, ảnh bằng chứng
và thời gian quét. Chưa đối chiếu đơn hàng Industry, chưa quét video.

## So artwork (Phase 13)

1. Model XFeat được đóng kèm trong app; không cần tải model hoặc cài Python. Video cần FFmpeg (bộ cài Windows đã kèm sẵn; macOS/Linux phải tự cài).
2. Trang **Cài đặt**: nhập địa chỉ server Industry và đăng nhập.
3. Trang **So artwork**: bấm *Lấy đơn và so ảnh*. App đọc chữ và trích đặc trưng XFeat trên ảnh,
   bản tách nền và các frame video. Ảnh gốc luôn được giữ để so; macOS ưu tiên Vision khi tách nền,
   Windows/Linux dùng cách tách nền portable cho nền tương đối đồng màu.
4. Kết quả cập nhật mỗi 3 giây trong lúc quét; có thể bấm *Đúng ảnh đơn này* hoặc *Khớp hết* ngay.
   Ưu tiên ảnh có chữ trùng với artwork; khi không khớp chữ, chỉ đề xuất ảnh có đủ điểm XFeat nhất quán
   về hình học. Nhãn *Khớp chi tiết* là số điểm bằng chứng, không phải xác suất đúng.
5. Đơn có ứng viên được đưa lên trước. Có thể lấy một đơn ở trạng thái bất kỳ bằng ô *Lấy một đơn theo mã*.
   Media tải về sau lượt quét được phân tích ở lượt tiếp theo.

App dùng XFeat-only, không nạp hoặc chạy DINOv2. Lượt đầu sau cập nhật cần lập cache XFeat mới;
artwork thumbnail và OCR đã có được dùng lại khi có thể. Các lựa chọn xác nhận được giữ.
Cache cũ không bị xoá. Model Windows và chất lượng trên đơn thật chưa được đo đầy đủ.
Chi tiết thuật toán/cache: [ADR 0012](docs/adr/0012-xfeat-only.md).

App tự lấy lại đơn chờ Media cùng lúc bắt đầu lượt kiểm tra like Telegram, nghỉ 2 phút giữa các lượt.
Hai việc chạy song song: Telegram bị FLOOD_WAIT hoặc mất kết nối không chặn việc lấy đơn Industry.
Cần phiên đăng nhập Industry còn hạn. Việc trích XFeat chạy qua hàng đợi riêng, tối đa một lượt đang chạy
và một lượt chờ, dùng lại cache hiện có. Đơn đã upload và dọn xong không tự quay lại; nhập mã đơn để mở lại khi cần.

### Ảnh khớp nhầm

Trong "So artwork", bấm **Nhầm, không phải đơn này** trên một ảnh: ảnh đó không được gợi ý cho đơn đó nữa (cả ở trang Album), còn các đơn khác vẫn được so như cũ. **Hoàn tác** trên thẻ đơn lấy lại mọi ảnh đã báo nhầm của đơn. Nếu sau đó bạn tự gán ảnh cho đơn (ở trang Album), lựa chọn gán được ưu tiên.

## Ảnh & video

Trang **Ảnh & video** liệt kê file đã tải, lọc theo ảnh/video, xoá một hoặc nhiều. Video có nút play, bấm để xem trong app (tối đa 200 MB). Xoá là xoá hẳn file trên
máy cùng kết quả nhận diện, chữ đã đọc và xác nhận đơn của nó; app không tải lại, tin nhắn trên Telegram giữ nguyên.
Media có 👍 cũng được tự dọn theo cơ chế nền bên trên, không cần mở trang thư viện hoặc bấm xoá.

## Album (Phase 08)

Trang **Album** gom ảnh/video đã tải theo đúng nhóm gửi trên Telegram (`grouped_id`), mới nhất trước, 10 album
một trang; tin nhắn không thuộc nhóm là một album riêng. Chọn file rồi *Gán đơn* hoặc *Bỏ gán*, hoặc bấm nút
gán nhanh các file có cùng gợi ý đầu. App không tự gán và không lan mã đơn sang file khác trong album (một nhóm
có thể chứa sản phẩm của nhiều đơn). Lựa chọn dùng chung với trang **So artwork** và chỉ lưu trên máy: chưa
upload, không đổi gì trên Industry hay Telegram.

## Upload (Phase 09)

Trang **Upload** gom các file đã gán theo **mã đơn**.

Không cần sang trang Album hay Upload: ở **So artwork**, sau khi chọn ảnh đúng, mỗi đơn hiện *Media của đơn* (bỏ được từng file), các file cùng nhóm Telegram chưa gán (thêm được vào đơn) và nút *Upload đơn này*. Bấm một lần là đơn vào **Hàng đợi upload** (góc dưới phải, hiện ở mọi trang), không mở hộp thoại và không hỏi lại; có thể sang đơn khác bấm tiếp. Các đơn chạy lần lượt: kiểm tra trên Industry rồi gửi. Đơn có file *Cần xem lại* hoặc *Bị chặn* thì chưa gửi gì, bấm *Xem* để mở hộp kiểm tra và quyết định. Đơn đang chờ thì *Hủy* được. Hàng đợi mất khi đóng app (file vẫn gán cho đơn).

1. *Kiểm tra và dọn file đã upload*: chỉ đọc Industry, đồng thời dọn bản local đã được xác nhận upload chính xác. File chỉ trùng dung lượng được giữ lại để xem xét.
2. *Upload đơn này* (bấm tay, từng đơn; ở trang Upload có xác nhận, ở So artwork thì không): kiểm tra lại đơn, gửi từng file, rồi gọi `PUT /media/complete` như web để đơn sang **Pending Approval** trên CRM. Không hoàn tác được từ app.
3. *Gửi lại Pending Approval*: dùng khi file đã vào nhưng CRM chưa xác nhận.

- Industry bắt buộc mỗi file đi kèm một sản phẩm; app tự lấy sản phẩm đầu tiên của đơn đã đến `finish` trở đi. Đơn nhiều sản phẩm thì media nằm ở sản phẩm đó.
- Không tự retry. Lỗi giữa chừng thì dừng các file còn lại và không chuyển Pending Approval. Mất phản hồi thì app hỏi lại Industry file đã lưu chưa.
- Tên file trên Industry là `tele_<16 ký tự đầu SHA-256>.<đuôi>`, nhờ đó nhận ra file đã upload. File upload từ web chỉ đoán được qua dung lượng (Cần xem lại).
- Bị chặn: không còn file, file rỗng / trên 128 MB / sai dung lượng / sai loại; thiếu quyền; không thấy đơn; đơn chưa đến `finish`; trùng nội dung trong cùng đơn.
- Ngay khi Industry xác nhận nhận file, app xoá bản local, thumbnail và kết quả so ảnh. File upload lỗi hoặc chưa rõ kết quả được giữ lại. Khi hết file chờ của đơn, đơn rời danh sách so ảnh và không được kéo lại ở lượt đồng bộ sau.
- Khi Industry xác nhận Pending Approval, app bấm 👍 vào bài trên Telegram (album: tin đầu tiên). Dọn file local không phụ thuộc like Telegram thành công hay không. Biên nhận upload/duyệt được giữ để xử lý lại khi cần.
- Nếu Pending Approval chưa xác nhận, trang Upload giữ một mục gửi lại không có ảnh/video local. Nếu xoá file local lỗi, file đó vẫn hiện và được thử dọn lại ở lần kiểm tra sau.
- Album chỉ được 👍 khi mọi ảnh/video trong đó đã upload vào đơn được duyệt, hoặc đã bị bạn xóa trong app. File chưa tải được hoặc app chưa thấy cũng tính là còn chờ.
- Không 👍 khi đơn chưa được xác nhận Pending Approval, chat không còn theo dõi, hoặc Telegram đang lỗi / FLOOD_WAIT. Lỗi like không làm hỏng upload; *Gửi lại Pending Approval* sẽ thử like lại.
- Không có auto-upload.

### Đơn QC Lỗi

Danh sách so ảnh lấy cả đơn *Hoàn Thiện* lẫn đơn ở tab **QC Lỗi** (cùng khoảng 30 ngày), kể cả đơn đã upload từ app rồi bị QC trả về. Khi upload một đơn QC Lỗi, app làm đúng thứ tự:

1. Chuyển đơn về **Hoàn Thiện** (`force-status`, cần quyền sửa đơn).
2. Xoá **toàn bộ media cũ** của đơn trên Industry (và gỡ khỏi CRM). Không khôi phục được từ app.
3. Upload file mới, rồi gửi CRM (Pending Approval) như đơn thường.

- Nếu có file được chọn không gửi được thì không đổi trạng thái, không xoá gì.
- Bước 1 hoặc 2 lỗi thì không upload. Bấm upload lại sẽ xoá tiếp đúng những media cũ còn sót, không đụng file mới hơn.
- Upload một chạm ở So artwork cũng xoá media cũ **không hỏi lại**.

## Yêu cầu môi trường dev

| Công cụ | Phiên bản đã dùng | Ghi chú |
|---|---|---|
| Rust | stable ≥ 1.94 (RTen yêu cầu; máy dev 1.100.1) | `rustup`, có `clippy`, `rustfmt` |
| Node.js | 24.x | chỉ cần khi dev/build, **không** cần khi chạy bản đóng gói |
| pnpm | 11.x | |
| macOS | Xcode Command Line Tools | |
| Windows | MSVC Build Tools + WebView2 | chưa kiểm chứng |

Không cần Docker, database server, Python hay GPU.

## Chạy development

```bash
pnpm install
pnpm tauri dev
```

Vite dev server chạy trên `127.0.0.1:1420` (chỉ phục vụ WebView khi dev). Mở `pnpm dev` riêng trong
trình duyệt sẽ hiển thị cảnh báo "ngoài ứng dụng desktop" vì không có Rust backend.

## Kiểm tra

```bash
pnpm typecheck && pnpm lint && pnpm test          # frontend
cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
cd src-tauri && cargo test -- --ignored           # chạm OS keychain thật (có thể hiện hộp thoại hệ thống)
```

## Build release

```bash
pnpm tauri build
```

Kết quả (macOS): `src-tauri/target/release/bundle/macos/Industry Media.app` và `bundle/dmg/*.dmg`.
Build chỉ cho kiến trúc của máy đang build. Bản Apple Silicon (`--target aarch64-apple-darwin`),
universal và Windows cần build trên toolchain/máy tương ứng — **chưa kiểm chứng**.

## Dữ liệu cục bộ

Thư mục lấy từ Tauri path resolver theo identifier `io.lencraft.industry-media`:

| OS | Data | Log |
|---|---|---|
| macOS | `~/Library/Application Support/io.lencraft.industry-media/` | `~/Library/Logs/io.lencraft.industry-media/` |
| Windows | `%APPDATA%\io.lencraft.industry-media\` | `%LOCALAPPDATA%\io.lencraft.industry-media\logs\` |

Trong data dir: `config.json`, `db/app.sqlite`, `sessions/` (0700), `media/original`, `media/processed`,
`evidence/`, `models/`. Cache dir: `artwork/`, `tmp/`. Đường dẫn thực tế hiển thị ở trang Tổng quan.

## Tài liệu

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- [ROADMAP.md](ROADMAP.md)
- [docs/adr/](docs/adr/)

## Bản cài Windows

GitHub Actions (`.github/workflows/windows.yml`) build file cài NSIS khi push lên `main` (trừ khi chỉ đổi tài liệu), hoặc bấm *Run workflow*. Tải file `.exe` ở [Releases](https://github.com/hptprobook/industry-media/releases/latest) (không cần đăng nhập), hoặc ở trang lần chạy, mục *Artifacts* → `industry-media-windows`. File chưa ký số. Bản Windows tích hợp ocrs để đọc chữ Latin/English bằng model đóng gói sẵn, không cần Python hoặc tải model lần đầu. macOS vẫn dùng Vision. Chưa kiểm chứng OCR trên máy Windows thật; bộ cài kèm sẵn FFmpeg bản LGPL (`ffmpeg/NOTICE.md` trong thư mục cài), không cần cài thêm hay chỉnh `PATH`.
