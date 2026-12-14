# Industry Media Automation Desktop

Ứng dụng desktop local-first (Tauri 2 + Rust + React) để tự động thu thập ảnh/video Media từ Telegram,
nhận diện đơn hàng và upload vào hệ thống Industry qua HTTPS.

> **Trạng thái:** đã có Telegram, OCR/XFeat, gán đơn, upload và Pending Approval.
> Có chế độ tự động theo đợt: quét toàn bộ xong mới gán và upload; chưa kiểm chứng chế độ này trên server thật.
> Xem [ROADMAP.md](ROADMAP.md).

## Có gì ở Phase 01

- Cửa sổ desktop tiếng Việt: Tổng quan, Cài đặt, Nhật ký.
- Rust core: quản lý thư mục dữ liệu theo OS, cấu hình (`config.json`) có validation, SQLite + migrations
  (WAL, foreign keys, busy timeout), structured logging JSON xoay vòng theo ngày, audit trail, abstraction
  kho bảo mật (OS keychain), lệnh health / system info.
- Mặc định an toàn: **dry-run bật**, **auto-upload tắt**. Bật tại trang Media khi cần chạy tự động.

## Telegram (Phase 03–04)

Vào trang **Telegram**: nhập API ID/hash (my.telegram.org), đăng nhập, bật theo dõi group/channel bạn có
quyền sử dụng media. Chỉ tin mới được tải; tin cũ dùng nút **Đồng bộ**. Không cần mở Telegram Desktop.

## Hàng đợi (Phase 05)

Trang **Hàng đợi** hiển thị job tải media và dọn dẹp: tiến độ, hủy, thử lại, tạm dừng/tiếp tục. Job được
lưu trong SQLite nên còn nguyên sau khi tắt ứng dụng.

Tin đã có người like 👍 thì không tải (like một ảnh tính cho cả album). App kiểm tra lúc đọc tin và lúc tải.
Khi app đang mở và Telegram đã đăng nhập, tác vụ nền còn tự kiểm tra lại media trong các group đang theo dõi,
nghỉ 1 phút giữa các lượt. Ảnh/video đã tải mà sau đó được like sẽ tự bị xoá khỏi thư viện local,
kể cả media đã xác nhận đơn, cùng thumbnail và kết quả so ảnh. Một tin được like thì dọn cả album.
Tin nhắn và media trên Telegram vẫn giữ nguyên. Media đã dọn không được tải lại khi đồng bộ lịch sử.
Lỗi mạng/tin không còn đọc được không được xem là like; FLOOD_WAIT được tôn trọng và file xoá lỗi được thử lại.

## So artwork (Phase 13)

1. Model XFeat và LighterGlue được đóng kèm trong app; không cần tải model hoặc cài Python. Video cần FFmpeg (bộ cài Windows đã kèm sẵn; gói `.deb` cho Ubuntu tự cài kèm qua `apt`; macOS và bản Linux khác phải tự cài).
2. Trang **Cài đặt**: nhập địa chỉ server Industry và đăng nhập.
3. Trang **So artwork**: bấm *Lấy đơn và so ảnh*. App đọc chữ và trích đặc trưng XFeat trên ảnh,
   bản tách nền và các frame video. Ảnh gốc luôn được giữ để so; macOS ưu tiên Vision khi tách nền,
   Windows/Linux dùng cách tách nền portable cho nền tương đối đồng màu.
4. Kết quả cập nhật mỗi 3 giây trong lúc quét; có thể bấm *Apply* hoặc *Khớp hết* ngay.
   Ưu tiên ảnh có chữ trùng với artwork; khi không khớp chữ, chỉ đề xuất ảnh có đủ điểm XFeat nhất quán
   về hình học. Nhãn *Khớp chi tiết* là số điểm bằng chứng, không phải xác suất đúng.
5. Đơn có ứng viên được đưa lên trước. Có thể lấy một đơn ở trạng thái bất kỳ bằng ô *Lấy một đơn theo mã*.
   Media tải về sau lượt quét được phân tích ở lượt tiếp theo.

App dùng XFeat + LighterGlue trên CPU, không nạp hoặc chạy DINOv2. LighterGlue chỉ đề xuất điểm; app yêu cầu bộ ghép descriptor độc lập cũng xác nhận, chỉ kiểm tra hình học trên điểm chung và đo độ phủ bằng convex hull ở cả hai ảnh; giới hạn vẫn là 512px/192 điểm. Bộ tách giá treo đối chiếu hình dáng với hai mẫu giá do xưởng cung cấp, hỗ trợ đảo trái/phải, giữ chiều trên–dưới; giá phải nằm phía trên sản phẩm. Mẫu khác cần có cả thanh đứng và tay đỡ ở phía trên; cạnh thẳng riêng lẻ không đủ để loại cả sản phẩm như mẫu mèo kính ghép. Lượt đầu sau cập nhật cần lập cache mới;
artwork thumbnail và OCR đã có được dùng lại khi có thể. Các lựa chọn xác nhận được giữ.
Cache cũ không bị xoá. Model Windows và chất lượng trên đơn thật chưa được đo đầy đủ.
Chi tiết thuật toán/cache: [ADR 0017](docs/adr/0017-conservative-artwork-consensus.md), sửa quyết định [ADR 0016](docs/adr/0016-lighterglue.md).

App tự lấy lại đơn chờ Media cùng lúc bắt đầu lượt kiểm tra like Telegram, nghỉ 1 phút giữa các lượt.
Hai việc chạy song song: Telegram bị FLOOD_WAIT hoặc mất kết nối không chặn việc lấy đơn Industry.
Cần phiên đăng nhập Industry còn hạn. Việc trích XFeat chạy qua hàng đợi riêng, tối đa một lượt đang chạy
và một lượt chờ, dùng lại cache hiện có. Đơn đã upload và dọn xong không tự quay lại; nhập mã đơn để mở lại khi cần.

### Ảnh khớp nhầm

Trong "So artwork", bấm **Cancel** trên một ảnh: ảnh đó không được gợi ý cho đơn đó nữa (cả ở trang Album), còn các đơn khác vẫn được so như cũ. **Hoàn tác** trên thẻ đơn lấy lại mọi ảnh đã báo nhầm của đơn. Nếu sau đó bạn tự gán ảnh cho đơn (ở trang Album), lựa chọn gán được ưu tiên.

### So ảnh bằng AI chạy trên máy (Ollama)

Mặc định tắt. Cài [Ollama](https://ollama.com) trên cùng máy, tải một model đọc được ảnh, rồi vào **Cài đặt → AI chạy trên máy này**: tải danh sách model, bấm **Thử model** để xem thời gian và chữ đọc được, bật công tắc và lưu.

Khi bật, AI thay OCR + XFeat ở bước so ảnh/video với artwork (đọc mã trên ảnh đóng gói giữ nguyên). AI chỉ gợi ý: người dùng chọn từng ảnh rồi mới upload, tự động gán và tự động upload ảnh sản phẩm tạm dừng. Tắt đi để trở lại cách cũ. Chỉ chấp nhận địa chỉ `127.0.0.1`/`localhost`, ảnh không rời khỏi máy.

## Ảnh & video

Bấm **Thêm ảnh từ máy** để chọn nhiều ảnh JPEG, PNG, WebP hoặc TIFF (tối đa 100 ảnh/lần, 20 MB/ảnh). App lưu bản sao và hiển thị nguồn **Ảnh từ máy**, kèm tên file gốc. Ảnh nhập dùng chung thư viện, album và luồng so artwork/gán đơn; không cần đăng nhập Telegram để nhập. Xóa trong app chỉ xóa bản sao, không đụng file gốc. File ảnh lỗi được báo riêng, các ảnh hợp lệ còn lại vẫn được thêm.

Trang **Ảnh & video** liệt kê file đã tải, lọc theo ảnh/video, xoá một hoặc nhiều. Video có nút play, bấm để xem trong app (tối đa 200 MB). Xoá là xoá hẳn file trên
máy cùng kết quả so ảnh, chữ đã đọc và xác nhận đơn của nó; app không tải lại, tin nhắn trên Telegram giữ nguyên.
Media có 👍 cũng được tự dọn theo cơ chế nền bên trên, không cần mở trang thư viện hoặc bấm xoá.

## Album (Phase 08)

Trang **Album** gom ảnh/video đã tải theo đúng nhóm gửi trên Telegram (`grouped_id`), mới nhất trước, 10 album
một trang; tin nhắn không thuộc nhóm là một album riêng. Chọn file rồi *Gán đơn* hoặc *Bỏ gán*, hoặc bấm nút
gán nhanh các file có cùng gợi ý đầu. Khi tắt tự động, app không tự gán; không lan mã đơn sang file khác trong album (một nhóm
có thể chứa sản phẩm của nhiều đơn). Lựa chọn dùng chung với trang **So artwork** và chỉ lưu trên máy: chưa
upload, không đổi gì trên Industry hay Telegram.

## Upload (Phase 09)

Chỉ **auto-upload** yêu cầu mỗi đơn có **ít nhất 1 ảnh + 1 video** trước khi upload và gửi Pending Approval.
Đơn có tên SKU chứa `neon` (không phân biệt hoa/thường) yêu cầu **ít nhất 2 ảnh + 1 video** khi auto-upload; nhận diện từ SKU của bất kỳ item nào trong đơn, không dùng ảnh/artwork.
Upload thủ công và gửi lại duyệt thủ công cho phép chỉ có ảnh hoặc chỉ có video.
Với auto-upload, đơn thường tính file được chọn cùng media đã có trên Industry; đơn QC thay media
không tính media cũ sẽ bị xóa. Thiếu một loại thì giữ cả đơn, không upload, không chuyển trạng thái/xóa media QC.
Trước Pending Approval tự động, app đọc lại media thực tế trên Industry; video chưa upload ở local không được tính.
Media trên Industry chưa rõ MIME type không được dùng làm bằng chứng đủ ảnh/video.

Upload media trực tiếp từ từng đơn hoặc album.

Ở **So artwork**, sau khi chọn ảnh đúng, mỗi đơn hiện *Media của đơn* (bỏ được từng file), các file cùng nhóm Telegram chưa gán (thêm được vào đơn) và nút *Upload đơn này*. Bấm một lần là đơn vào **Hàng đợi upload** (góc dưới phải, hiện ở mọi trang), không mở hộp thoại và không hỏi lại; có thể sang đơn khác bấm tiếp. Các đơn chạy lần lượt: kiểm tra trên Industry rồi gửi. Đơn có file *Cần xem lại* hoặc *Bị chặn* thì chưa gửi gì, bấm *Xem* để mở hộp kiểm tra và quyết định. Đơn đang chờ thì *Hủy* được. Hàng đợi mất khi đóng app (file vẫn gán cho đơn).

1. *Upload đơn này* (bấm tay, từng đơn; từ đơn hoặc album): kiểm tra lại đơn, gửi từng file, rồi gọi `PUT /media/complete` như web để đơn sang **Pending Approval** trên CRM. Không hoàn tác được từ app.
2. *Gửi lại Pending Approval*: dùng khi file đã vào nhưng CRM chưa xác nhận.

- Industry bắt buộc mỗi file đi kèm một sản phẩm; app tự lấy sản phẩm đầu tiên của đơn đã đến `finish` trở đi. Đơn nhiều sản phẩm thì media nằm ở sản phẩm đó.
- Không tự retry. Lỗi giữa chừng thì dừng các file còn lại và không chuyển Pending Approval. Mất phản hồi thì app hỏi lại Industry file đã lưu chưa.
- Tên file trên Industry là `tele_<16 ký tự đầu SHA-256>.<đuôi>`, nhờ đó nhận ra file đã upload. File upload từ web chỉ đoán được qua dung lượng (Cần xem lại).
- Bị chặn: không còn file, file rỗng / trên 128 MB / sai dung lượng / sai loại; thiếu quyền; không thấy đơn; đơn chưa đến `finish`; trùng nội dung trong cùng đơn.
- Ngay khi Industry xác nhận nhận file, app xoá bản local, thumbnail và kết quả so ảnh. File upload lỗi hoặc chưa rõ kết quả được giữ lại. Khi hết file chờ của đơn, đơn rời danh sách so ảnh và không được kéo lại ở lượt đồng bộ sau.
- Khi Industry xác nhận Pending Approval, app bấm 👍 vào bài trên Telegram (album: tin đầu tiên). Dọn file local không phụ thuộc like Telegram thành công hay không. Biên nhận upload/duyệt được giữ để xử lý lại khi cần.
- Nếu Pending Approval chưa xác nhận, hộp thoại upload của đơn cho phép gửi lại sau khi ảnh/video local đã được dọn. Nếu xoá file local lỗi, file đó vẫn hiện và được thử dọn lại ở lần kiểm tra sau.
- Album chỉ được 👍 khi mọi ảnh/video trong đó đã upload vào đơn được duyệt, hoặc đã bị bạn xóa trong app. File chưa tải được hoặc app chưa thấy cũng tính là còn chờ.
- Không 👍 khi đơn chưa được xác nhận Pending Approval, chat không còn theo dõi, hoặc Telegram đang lỗi / FLOOD_WAIT. Lỗi like không làm hỏng upload; *Gửi lại Pending Approval* sẽ thử like lại.
- Có chế độ tự động theo đợt bên dưới; mặc định tắt.

### Tự động quét hết rồi upload

Bật công tắc **Tự động quét hết rồi upload** tại trang **Media** (bật cũng tắt dry-run). App chạy trong Rust,
không phụ thuộc trang đang mở. Mỗi vòng tự lấy đơn, đợi các job tải hiện tại hoàn tất, đọc chữ và trích XFeat,
đối chiếu geometry toàn bộ ứng viên (kể cả OCR, không giới hạn top 8/shortlist), rồi mới gán và chốt danh sách upload.
Nếu có media tải xong trong lúc quét, phải quét bù trước khi upload. Media đến sau khi chốt danh sách để vòng sau.

Mỗi file chưa gán được xét trên toàn bộ các đơn trong hàng chờ: ưu tiên số điểm khớp hình học đã xác minh cao nhất. Chỉ khi không có điểm hình học mới dùng lượng chữ trùng; chữ không phá hòa giữa hai đơn có cùng điểm hình học.
Bằng chứng cao nhất ngang nhau giữa các đơn, không khớp, hoặc file đã báo nhầm thì không tự chọn đơn đó.
Xác nhận có sẵn được giữ. Không lan gán sang cả album; đơn lấy thủ công ngoài danh sách chờ không được tự upload.
Chưa có hiệu chỉnh điểm thành xác suất đúng, cũng chưa có ngưỡng tự động riêng được đo trên dữ liệu thật.

Sau khi quét xong hết, app upload từng đơn, kiểm tra lại media trùng/quyền/trạng thái, gửi Pending Approval,
like và dọn local qua cùng luồng upload tay. Đơn QC Lỗi cũng dùng luồng thay media cũ đã mô tả bên dưới.
File trùng chỉ theo dung lượng hoặc bị chặn giữ nguyên để xem lại. Lỗi một đơn được ghi lại, tiếp tục đơn kế tiếp.
Nếu quét thiếu/lỗi artwork, OCR, XFeat hoặc geometry, chưa upload cả đợt; sửa lỗi/xóa file lỗi rồi chạy lại.
Tắt tự động dừng trước đơn kế tiếp, để đơn đang gửi hoàn tất. Upload tay chạy song song với tự động (hai bên lần lượt từng đơn). Bấm **Hủy** trong hàng đợi upload (hoặc **Hủy upload**) để dừng một đơn: file đang gửi dở vẫn gửi xong, các file sau không gửi, và tự động không gửi lại đơn đó cho đến khi upload tay lại hoặc mở lại app. Nếu app gán sai đơn, gỡ gán file tại Album.

Trạng thái và số đơn/file hiện ngay trên trang Media. Nhật ký giữ quyết định gán và kết quả từng đợt.
Hủy/timeout/đóng app không tiếp tục gửi từ kết quả dở dang: lượt tiếp theo quét lại trước và reconcile file đã nhận.
Không build hoặc chạy upload thật để kiểm chứng phần tự động trong quá trình phát triển này.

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
`models/`. Cache dir: `artwork/`, `tmp/`. Đường dẫn thực tế hiển thị ở trang Tổng quan.

## Tài liệu

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- [ROADMAP.md](ROADMAP.md)
- [docs/adr/](docs/adr/)

## Bản cài Ubuntu

Cùng workflow trên build gói `.deb` (x86_64, Ubuntu 22.04 trở lên) và đính vào cùng release. Cài bằng `apt` để tự kéo theo FFmpeg và thư viện hệ thống:

```bash
sudo apt install ./<file>.deb
```

Chưa kiểm chứng trên máy Ubuntu thật.

## Bản cài Windows

GitHub Actions (`.github/workflows/windows.yml`) build file cài NSIS khi push lên `main` (trừ khi chỉ đổi tài liệu), hoặc bấm *Run workflow*. Tải file `.exe` ở [Releases](https://github.com/hptprobook/industry-media/releases/latest) (không cần đăng nhập), hoặc ở trang lần chạy, mục *Artifacts* → `industry-media-windows`. File chưa ký số. Cả macOS, Windows và Linux đọc chữ bằng PP-OCRv6 medium (PaddleOCR) đóng gói sẵn trong app, không cần Python hoặc tải model lần đầu. Apple Vision trên Mac chỉ còn dùng để tách nền sản phẩm. Model nặng 139 MB và không nằm trong git: trước khi chạy `cargo test` (mọi hệ điều hành) hoặc build trên mọi hệ điều hành, chạy `node scripts/fetch-ocr-models.mjs`. Chưa kiểm chứng OCR trên máy Windows thật; bộ cài kèm sẵn FFmpeg bản LGPL (`ffmpeg/NOTICE.md` trong thư mục cài), không cần cài thêm hay chỉnh `PATH`.

## Nhận diện ảnh đóng gói

1. Tại **Telegram**, bật theo dõi group và chọn **Xử lý ảnh → Ảnh đóng gói**.
2. Đăng nhập Industry, mở **Ảnh đóng gói**. Ba bước **Tải ảnh Telegram**, **Quét mã**, **Upload** có nút Bắt đầu/Dừng riêng, kèm **Chạy tất cả** và **Dừng tất cả**. Trạng thái dừng được giữ sau khi mở lại app. Dừng không cắt ngang ảnh đang tải/quét/gửi dở; upload thủ công không bị ảnh hưởng.
3. App quét lần lượt từng album đã tải; album nào quét xong thì upload ngay trong lúc quét album tiếp theo. Trang hiển thị tiến độ quét và upload. Chỉ nhận mã ở dòng OrderID: 10 chữ số, hoặc 2–6 chữ cái kèm 6–16 chữ số; hậu tố sau dấu gạch (vd `-SKU`) không được đọc, cần nhập tay nếu muốn giữ. Không thấy nhãn OrderID, không đọc được mã hoặc có nhiều mã thì giữ lại kiểm tra thủ công. App tìm đúng mã đơn thuộc Đóng gói/Vận chuyển. Chỉ cần ảnh; không yêu cầu video, không gọi Pending Approval và giữ nguyên trạng thái đơn. Sau khi Industry nhận ảnh, app đồng bộ ảnh sang CRM; CRM chưa nhận thì ảnh được giữ lại, upload lại sẽ chỉ đồng bộ chứ không gửi trùng. Khi mọi ảnh trong album đã upload (hoặc đã bị xoá trong app), app thả 👍 vào album trên Telegram.
4. Ảnh thiếu mã, mã mơ hồ, không tìm thấy đơn, sai trạng thái hoặc upload lỗi được giữ tại **Cần xử lý**. Mỗi ảnh là một đơn: nhập mã đơn ngay dưới ảnh rồi bấm **Upload**. Nếu app không đọc được mã, bấm nút khoanh cạnh ô mã, kéo khung quanh mã trên ảnh, chỉnh các góc nếu ảnh chụp lệch rồi nhấn **Enter**; chữ trong khung được điền vào ô để bạn kiểm tra trước khi upload; upload thủ công vẫn kiểm tra trạng thái đơn. **Quét lại** đọc lại các ảnh chưa upload. Trong khung khoanh mã còn có nút **Quét & Upload** để đọc mã và upload ngay. Muốn xử lý nhiều ảnh, bấm **Quét & upload liên tục**: mỗi lần hiện một ảnh, khoanh mã rồi nhấn **Enter** là đọc và upload luôn (không dừng để kiểm tra mã), thành công thì tự chuyển sang ảnh kế; lỗi thì giữ lại ảnh để sửa mã, hoặc bấm **Sau** để bỏ qua tạm.

Công tắc độc lập với tự động Media/artwork. Bật công tắc đồng thời tắt chế độ chỉ kiểm tra (dry run); cần URL và phiên đăng nhập Industry hợp lệ. Worker kiểm tra khoảng mỗi 30 giây khi app đang mở. Tắt công tắc dừng trước ảnh kế tiếp; request đã gửi có thể hoàn tất. App đối chiếu tên file theo SHA-256 để tránh gửi trùng khi thử lại. Ngay khi Industry xác nhận đã nhận, app xoá ảnh khỏi máy và khỏi danh sách (tin nhắn Telegram giữ nguyên, không tải lại); xoá lỗi thì tự thử lại. Ảnh chưa upload được giữ và không bị dọn theo reaction 👍 của luồng Media.

Khi chữ nhỏ bị bỏ sót, app phóng dải quanh dòng mã để đọc lại và vẫn từ chối mã mơ hồ. Phiên bản nhận diện mới tự quét lại các ảnh chưa upload; có thể bấm **Quét lại** để yêu cầu ngay. Chưa kiểm chứng upload lên server thật hoặc chạy chức năng này trên máy Windows thật.

## Artwork có nhiều mẫu trên một tấm

App giữ ảnh gốc và bản tách nền, đồng thời tách tối đa bốn vùng thiết kế khi nhận diện được nền phẳng và khoảng trống rõ giữa các mẫu. Mỗi vùng giữ nền gốc để so với thành phẩm. Các vùng mới vẫn phải qua kiểm tra điểm khớp hình học như trước.

Phiên bản cache XFeat mới sẽ tính lại artwork/media từ dữ liệu đang có khi đồng bộ/quét ở bản app mới. Bản artwork đầy đủ trong cache được ưu tiên hơn thumbnail. Sheet không có khoảng trống đủ rõ vẫn được so bằng ảnh gốc; không đảm bảo mọi bố cục đều tách được.

## Bổ sung ảnh/video còn sót sau Media / QC Pass

Tại **Album**, chọn các ảnh/video còn sót, nhập mã trong **Bổ sung ảnh/video vào đơn đã upload**, bấm **Tìm đơn để bổ sung** để xem đúng mã/trạng thái và số media đã có, rồi bấm **Upload bổ sung**. Tìm được cả đơn đã rời hàng chờ Media; cần đăng nhập Telegram/Industry và quyền upload, tắt dry-run trước khi gửi tay (không cần tắt tự động).

Chức năng bổ sung yêu cầu 1–10 file ảnh/video trong đúng một album và đơn đã có media trên Industry. Chỉ thêm file đã chọn, giữ media cũ và trạng thái Industry/CRM; có thể chỉ chọn ảnh hoặc chỉ chọn video. Đơn QC Lỗi dùng luồng xử lý QC riêng; đơn chưa có media dùng upload Media lần đầu.

File đã có tên hash trên đơn sẽ được đối chiếu để tránh gửi lại. Khi đồng bộ CRM lỗi hoặc phản hồi upload chưa rõ, giữ file và biên nhận trong album để thử lại. File được bổ sung chỉ dọn local sau khi xác nhận đồng bộ CRM, không like cả album; các file chưa chọn vẫn giữ nguyên. Nếu mã đơn/server/file thay đổi sau bước tìm, app yêu cầu tìm lại trước khi gửi.

Khi nhiều media cùng khớp nhiều đơn, từng media được chọn đích riêng; không gán toàn bộ album theo điểm của một ảnh. Điểm cao nhất bằng nhau giữa các mã đơn khác nhau thì giữ lại để xem thủ công. Gán tay/confirmation đã có và các lựa chọn “Nhầm” vẫn được giữ. Thứ tự gợi ý tại Media và Album dùng chung cách ưu tiên điểm này.

### Giới hạn bộ media artwork

Mỗi mã đơn (gộp các sub-barcode) được ghép tối đa **4 ảnh và 1 video**; chỉ auto-upload cần ít nhất 1 ảnh + 1 video để upload/Pending Approval. Không áp dụng quota này cho luồng Đóng gói hoặc Upload bổ sung.

Sau khi quét toàn bộ, app chấm lại các gán tự động chưa upload, ưu tiên nội dung chữ đã xác minh đầy đủ, sau đó đến số điểm hình học hợp lệ. Mỗi file chọn đơn có điểm cao nhất, điểm bằng nhau giữa các đơn được giữ lại để kiểm tra. Trong cùng đơn chọn tối đa 4 ảnh/1 video có điểm cao nhất; media tự gán yếu/sai có thể bị thay, nhưng file gốc vẫn ở album. Không đẩy file dư sang đơn có điểm thấp hơn chỉ để lấp chỗ. Đây là mức trần: không ghép media không đủ bằng chứng để lấy đủ 4 ảnh.

Lựa chọn thủ công và file đã upload/duyệt được giữ. Khi bạn chọn thủ công, app có thể nhường chỗ từ file tự gán chưa upload; nếu bộ thủ công đã đủ, cần bỏ gán file sai trước. Dữ liệu cũ vượt giới hạn không được tự upload nguyên bộ: bỏ chọn file dư.

Artwork có chữ cá nhân hóa phải khớp đủ nội dung chữ đã đọc của một mẫu; điểm hình học không được bù cho tên sai. Các mẫu trên sheet nhiều thiết kế được OCR riêng. Không dùng khoảng cách sửa1–2ký tự của tên làm bằng chứng xác nhận; nội dung thiếu/khác/đọc chưa rõ được giữ lại để kiểm tra. Không lấy đủ4ảnh bằng cách thêm media chưa đủ bằng chứng. Một lựa chọn thủ công vẫn giữ gán, nhưng tự upload cả bộ sẽ đợi xác minh chữ đầy đủ.

Với cụm giá treo gắn tường nhận diện được, app tách mặt biển và loại giá treo khỏi đặc trưng của artwork, ảnh và frame video; ảnh gốc vẫn dùng để xem. Không giữ một view giá treo làm bằng chứng dự phòng. Nhận ra giá nhưng chưa tách được mặt biển thì che riêng giá và giữ các phần sản phẩm khác, kể cả chi tiết nhỏ; không dùng lại ảnh nguyên có giá làm dự phòng. Cache đặc trưng mới sẽ được tính lại khi quét.

Ảnh chụp chung nhiều mẫu hợp lệ trong cùng artwork cũng được chấp nhận khi đọc được các nội dung hoàn chỉnh, tách biệt. Không xem khác tên giữa các mẫu đã có trong artwork là sai. Nội dung bị tráo tên hoặc trộn giữa các mẫu vẫn không được xác minh.

Ưu tiên chữ chỉ áp dụng cho nội dung phân biệt được sản phẩm. Các từ chung như family/home/welcome hoặc khẩu hiệu chung không tự xác nhận ảnh; cần thêm bằng chứng hình học. Tên xếp dọc đọc thành P–H–A–M được ghép lại trước khi đối chiếu; chữ đơn đọc được cũng không bị bỏ mất. Tên đọc chưa đủ thì giữ kiểm tra thủ công.


Khi hình học mạnh (ít nhất 40 inlier, tỷ lệ đồng thuận 65%, phủ 15%) nhưng OCR loại cặp, app đọc lại sát từng dòng chữ ở tối đa 5 view. Với sheet một thiết kế, OCR gốc của artwork phải được một lần đọc mới xác nhận; ảnh thành phẩm cần ít nhất hai lần đọc trùng đủ chữ, video cần đa số frame (tối thiểu hai frame) xác nhận. Không dùng edit-distance để tự sửa tên. Kết quả chỉ áp dụng cho đúng cặp artwork/media, được cache và mất hiệu lực khi OCR hoặc phiên bản model/reader đổi; không sửa OCR gốc hay tự lấy media cùng album. Sheet nhiều mẫu giữ luồng xác minh từng mẫu hiện có.


Khi chuyển từ Apple Vision sang PaddleOCR trên Mac, app bỏ cache chữ cũ và kết quả đọc lại chữ theo cặp đúng một lần. Model XFeat/điểm hình học, media đã chọn thủ công, xác nhận upload và dữ liệu album được giữ. Quét lại để đọc chữ bằng engine mới; đổi engine không tự bảo đảm mọi mẫu miss sẽ ghép được.


Video lấy hai frame ở25% và75% thời lượng, dùng chung cho OCR và so hình. Không tự lấy thêm frame. Khi đọc lại chữ theo frame, cả hai frame phải xác nhận đầy đủ chữ; chỉ giải mã được một frame thì bước đọc lại này chưa đủ để xác nhận. Bản cập nhật làm mới riêng cache video một lần, không xóa lựa chọn hay media đã upload.


Media cũng hiển thị các file đã khớp hình nhưng chưa xác minh chữ, với nhãn **Hình khớp, cần kiểm tra chữ**. Có thể chọn từng file hoặc bấm **Khớp hết** (gồm cả nhóm này); app không tự gán và không tự upload nhóm này khi bạn chưa chọn. Những file đã xác minh vẫn giữ luồng hiện có.

Đơn còn media đã gán được ưu tiên ở đầu trang Media, kể cả khi không còn trong bản danh sách hàng chờ vừa đồng bộ. Đơn giữ lại theo lựa chọn được coi là ngoài hàng chờ tự động; app không tự suy ra trạng thái hiện tại của đơn.

## Khởi động & chạy ngầm

Trong **Cài đặt → Khởi động & chạy ngầm**, bật tùy chọn rồi bấm **Lưu cài đặt chạy nền**:

- **Tiếp tục chạy khi đóng cửa sổ**: nút đóng ẩn cửa sổ; app tiếp tục tải và xử lý media. Mở lại từ biểu tượng tray Windows/menu bar macOS hoặc mở app lần nữa. Chọn **Thoát hẳn** trong menu biểu tượng để dừng app.
- **Khởi động cùng Windows/macOS**: app chạy khi đăng nhập máy. Khi bật cả hai tùy chọn, app khởi động ẩn trong tray/menu bar.

Mặc định cả hai tùy chọn tắt. Chỉ đăng ký hoặc gỡ login item khi lưu lựa chọn; app không tự bật khi khởi chạy. Một instance duy nhất xử lý dữ liệu. Nếu tray lỗi, app vẫn mở cửa sổ và cho phép đóng bình thường.
