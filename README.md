# Industry Media Automation Desktop

Ứng dụng desktop local-first (Tauri 2 + Rust + React) để tự động thu thập ảnh/video Media từ Telegram,
nhận diện đơn hàng và upload vào hệ thống Industry qua HTTPS.

> **Trạng thái:** đã có Telegram, so ảnh bằng AI (ViLao), gán đơn, upload và Pending Approval.
> Có chế độ tự động theo đợt: AI duyệt 5 album cùng lúc, cứ đủ 5 đơn chắc chắn là upload luôn, phần còn lại upload khi quét xong; chưa kiểm chứng chế độ này trên server thật.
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

Việc nhận diện artwork **chỉ do AI (ViLao) làm**; máy này không chạy model so hình nào. Xem
[ADR 0019](docs/adr/0019-vilao-vision-model.md).

Prompt đọc chữ và so ảnh yêu cầu bỏ qua chú thích sản xuất trên artwork: kích thước/đường đo,
`fire-roasting`, bảng màu và mã màu. Tên, ngày tháng và chữ thực sự thuộc thiết kế vẫn phải khớp;
tên cách điệu không được đoán thành tên quen thuộc. Thay đổi prompt chỉ áp dụng cho lượt gọi AI mới,
không tự sửa kết quả đọc đã lưu.

1. Trang **Cài đặt**: nhập địa chỉ server Industry và đăng nhập; bật **AI so ảnh (ViLao)** (mục bên dưới). Video cần FFmpeg (bộ cài Windows đã kèm sẵn; gói `.deb` cho Ubuntu tự cài kèm qua `apt`; macOS và bản Linux khác phải tự cài).
2. Trang **So artwork**: bấm *Lấy đơn và so ảnh*. App tải artwork, thu nhỏ ảnh, chụp 1 khung hình mỗi video rồi hỏi AI theo thứ tự:
   - Mô tả artwork, 10 ảnh mỗi lần, chạy song song với tải ảnh Telegram.
   - Mô tả từng album ngay khi album tải đủ, không chờ gom.
   - So các mô tả (JSON) để chọn tối đa 3 artwork cho mỗi file, rồi cho AI xem hình artwork cạnh file để xác nhận. Chỉ kết quả đã xác nhận bằng hình mới được gán.
   - Đổi model hoặc prompt thì mô tả lại từ đầu (có tính phí).
3. Đơn có ứng viên được đưa lên trước; có thể bấm *Apply* hoặc *Khớp hết*. Nhãn *Cần kiểm tra chữ* là gợi ý app không đủ chắc để tự upload. Khi đã đọc được chữ hai phía và mọi artwork đều mâu thuẫn với sản phẩm, app loại gợi ý đó và chặn Apply/Khớp hết từ màn hình cũ. File đã chọn vẫn hiển thị để bỏ chọn, nhưng không tự upload khi không khớp chữ.
4. Có thể lấy một đơn ở trạng thái bất kỳ bằng ô *Lấy một đơn theo mã*.

App tự lấy lại đơn chờ Media cùng lúc bắt đầu lượt kiểm tra like Telegram, nghỉ 1 phút giữa các lượt.
Hai việc chạy song song: Telegram bị FLOOD_WAIT hoặc mất kết nối không chặn việc lấy đơn Industry.
Cần phiên đăng nhập Industry còn hạn. Đơn đã upload và dọn xong không tự quay lại; nhập mã đơn để mở lại khi cần.

### Ảnh khớp nhầm

Trong "So artwork", bấm **Cancel** trên một ảnh: ảnh đó không được gợi ý cho đơn đó nữa (cả ở trang Album), còn các đơn khác vẫn được so như cũ. **Hoàn tác** trên thẻ đơn lấy lại mọi ảnh đã báo nhầm của đơn. Nếu sau đó bạn tự gán ảnh cho đơn (ở trang Album), lựa chọn gán được ưu tiên.

### So ảnh bằng AI (ViLao)

Mặc định tắt; tắt thì không có gợi ý nào và không bật được tự động upload. Tạo API key trên [ViLao](https://vilao.ai), thêm vào key một model đọc được ảnh, rồi vào **Cài đặt → AI so ảnh (ViLao)**: lưu API key, tải danh sách model, bấm **Thử model** để xem thời gian và chữ đọc được, bật công tắc và lưu. API key nằm trong kho bảo mật của hệ điều hành, không ghi vào file cấu hình.

Ảnh/video được hỏi gộp theo thứ tự gửi (album đi cùng nhau), tối đa 30 ảnh sản phẩm và 16 artwork một lần gọi (đọc chữ cũng gộp tới 30 ảnh), chạy tối đa 3 lần gọi cùng lúc, AI trả lời riêng cho từng file. Mỗi file chỉ lấy 6 artwork có chữ hoặc chủ đề gần nhất; artwork nằm ngoài nhóm đó có thể không được xét. Để đỡ tốn lượt gọi, AI chỉ được hỏi khi đủ 30 ảnh/video đang chờ, hoặc đã chờ 5 phút, hoặc khi bấm **Hỏi AI ngay**; artwork mới cũng chưa được đọc trong lúc chờ. Mã đơn trên ảnh đóng gói chỉ do AI đọc (30 ảnh một lần gọi; ảnh không có câu trả lời được hỏi lại riêng; nhãn có thể có tên/địa chỉ khách). Chưa bật AI thì ảnh chờ quét, vẫn gõ mã tay được.

**Lưu ý:** ảnh sản phẩm và artwork, gồm cả tên khách in trên đó, được gửi ra ngoài qua ViLao, và mỗi lần gọi model đều tính tiền (kể cả nút Thử model).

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
không phụ thuộc trang đang mở. Mỗi vòng tự lấy đơn, đợi các job tải hiện tại hoàn tất, hỏi AI,
chờ AI trả lời hết rồi mới gán và chốt danh sách upload.
Nếu có media tải xong trong lúc quét, phải quét bù trước khi upload. Media đến sau khi chốt danh sách để vòng sau.

Mỗi file chưa gán được xét trên toàn bộ các đơn trong hàng chờ, lấy đơn AI tin chắc nhất. File chỉ được tự gán khi AI trả lời khớp với độ tin **từ 90%** và, nếu artwork có tên/chữ riêng, chữ AI đọc trên sản phẩm phải đúng đủ chữ đó.
Hai đơn ngang nhau, không khớp, chưa đủ chắc, hoặc file đã báo nhầm thì không tự chọn; file vẫn là gợi ý để bạn bấm tay.
Xác nhận có sẵn được giữ, nhưng đơn có file (kể cả bạn tự gán) không qua được điều kiện trên thì không tự upload, hãy upload tay. Không lan gán sang cả album; đơn lấy thủ công ngoài danh sách chờ không được tự upload.
**Rủi ro:** AI đoán sai hoặc đọc nhầm tên thành tên của đơn khác thì file bị gửi nhầm đơn; artwork không có chữ, có mẫu gần giống nhau thì chỉ dựa vào độ tin của AI. Ngưỡng 90% chưa được đo trên dữ liệu thật.

Sau khi quét xong hết, app upload từng đơn, kiểm tra lại media trùng/quyền/trạng thái, gửi Pending Approval,
like và dọn local qua cùng luồng upload tay. Đơn QC Lỗi cũng dùng luồng thay media cũ đã mô tả bên dưới.
File trùng chỉ theo dung lượng hoặc bị chặn giữ nguyên để xem lại. Lỗi một đơn được ghi lại, tiếp tục đơn kế tiếp.
Nếu quét thiếu/lỗi artwork hoặc AI trả lời lỗi, chưa upload cả đợt; sửa lỗi/xóa file lỗi rồi chạy lại.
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
| Rust | stable ≥ 1.94 (máy dev 1.100.1) | `rustup`, có `clippy`, `rustfmt` |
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

GitHub Actions (`.github/workflows/windows.yml`) build file cài NSIS khi push lên `main` (trừ khi chỉ đổi tài liệu), hoặc bấm *Run workflow*. Tải file `.exe` ở [Releases](https://github.com/hptprobook/industry-media/releases/latest) (không cần đăng nhập), hoặc ở trang lần chạy, mục *Artifacts* → `industry-media-windows`. File chưa ký số. Trên Windows, bộ cài cần Windows 10 1703 trở lên và kèm sẵn FFmpeg 8.1.2 bản LGPL (`ffmpeg/NOTICE.md` trong thư mục cài), không cần cài thêm hay chỉnh `PATH`.

## Bản cài macOS

Cùng workflow trên build file `.dmg` universal (Apple Silicon và Intel) và đính vào cùng release. App chỉ ký ad-hoc, chưa notarize: kéo vào Applications, nếu macOS chặn thì vào *System Settings → Privacy & Security* và chọn *Open Anyway*. Xử lý video cần FFmpeg (`brew install ffmpeg`).

Chưa kiểm chứng trên máy Mac thật.

## Nhận diện ảnh đóng gói

1. Tại **Telegram**, bật theo dõi group và chọn **Xử lý ảnh → Ảnh đóng gói**.
2. Đăng nhập Industry, mở **Ảnh đóng gói**. Ba bước **Tải ảnh Telegram**, **Quét mã**, **Upload** có nút Bắt đầu/Dừng riêng, kèm **Chạy tất cả** và **Dừng tất cả**. Trạng thái dừng được giữ sau khi mở lại app. Dừng không cắt ngang ảnh đang tải/quét/gửi dở; upload thủ công không bị ảnh hưởng.
3. App quét lần lượt từng album đã tải; album nào quét xong thì upload ngay trong lúc quét album tiếp theo. Trang hiển thị tiến độ quét và upload. AI đọc giá trị ở dòng OrderID (dòng đầu dưới GENERAL INFORMATION) và giữ nguyên như in, kể cả hậu tố (vd `-2`). Không thấy nhãn, không đọc được mã hoặc có nhiều mã thì giữ lại kiểm tra thủ công. App tìm đúng mã đơn thuộc Đóng gói/Vận chuyển. Chỉ cần ảnh; không yêu cầu video, không gọi Pending Approval và giữ nguyên trạng thái đơn. Sau khi Industry nhận ảnh, app đồng bộ ảnh sang CRM; CRM chưa nhận thì ảnh được giữ lại, upload lại sẽ chỉ đồng bộ chứ không gửi trùng. Khi mọi ảnh trong album đã upload (hoặc đã bị xoá trong app), app thả 👍 vào album trên Telegram.
4. Ảnh thiếu mã, mã mơ hồ, không tìm thấy đơn, sai trạng thái hoặc upload lỗi được giữ tại **Cần xử lý**. Mỗi ảnh là một đơn: nhập mã đơn ngay dưới ảnh rồi bấm **Upload**. Nếu app không đọc được mã, bấm nút khoanh cạnh ô mã, kéo khung quanh mã trên ảnh, chỉnh các góc nếu ảnh chụp lệch rồi nhấn **Enter**; chữ trong khung được điền vào ô để bạn kiểm tra trước khi upload; upload thủ công vẫn kiểm tra trạng thái đơn. **Quét lại** đọc lại các ảnh chưa upload. Trong khung khoanh mã còn có nút **Quét & Upload** để đọc mã và upload ngay. Muốn xử lý nhiều ảnh, bấm **Quét & upload liên tục**: mỗi lần hiện một ảnh, khoanh mã rồi nhấn **Enter** là đọc và upload luôn (không dừng để kiểm tra mã), thành công thì tự chuyển sang ảnh kế; lỗi thì giữ lại ảnh để sửa mã, hoặc bấm **Sau** để bỏ qua tạm.

Công tắc độc lập với tự động Media/artwork. Bật công tắc đồng thời tắt chế độ chỉ kiểm tra (dry run); cần URL và phiên đăng nhập Industry hợp lệ. Worker kiểm tra khoảng mỗi 30 giây khi app đang mở. Tắt công tắc dừng trước ảnh kế tiếp; request đã gửi có thể hoàn tất. App đối chiếu tên file theo SHA-256 để tránh gửi trùng khi thử lại. Ngay khi Industry xác nhận đã nhận, app xoá ảnh khỏi máy và khỏi danh sách (tin nhắn Telegram giữ nguyên, không tải lại); xoá lỗi thì tự thử lại. Ảnh chưa upload được giữ và không bị dọn theo reaction 👍 của luồng Media.

Bấm **Quét lại** để AI đọc lại các ảnh chưa upload (tốn thêm lượt gọi). Chưa kiểm chứng upload lên server thật hoặc chạy chức năng này trên máy Windows thật.

## Bổ sung ảnh/video còn sót sau Media / QC Pass

Tại **Album**, chọn các ảnh/video còn sót, nhập mã trong **Bổ sung ảnh/video vào đơn đã upload**, bấm **Tìm đơn để bổ sung** để xem đúng mã/trạng thái và số media đã có, rồi bấm **Upload bổ sung**. Tìm được cả đơn đã rời hàng chờ Media; cần đăng nhập Telegram/Industry và quyền upload, tắt dry-run trước khi gửi tay (không cần tắt tự động).

Chức năng bổ sung yêu cầu 1–10 file ảnh/video trong đúng một album và đơn đã có media trên Industry. Chỉ thêm file đã chọn, giữ media cũ và trạng thái Industry/CRM; có thể chỉ chọn ảnh hoặc chỉ chọn video. Đơn QC Lỗi dùng luồng xử lý QC riêng; đơn chưa có media dùng upload Media lần đầu.

File đã có tên hash trên đơn sẽ được đối chiếu để tránh gửi lại. Khi đồng bộ CRM lỗi hoặc phản hồi upload chưa rõ, giữ file và biên nhận trong album để thử lại. File được bổ sung chỉ dọn local sau khi xác nhận đồng bộ CRM, không like cả album; các file chưa chọn vẫn giữ nguyên. Nếu mã đơn/server/file thay đổi sau bước tìm, app yêu cầu tìm lại trước khi gửi.

Khi nhiều media cùng khớp nhiều đơn, từng media được chọn đích riêng; không gán toàn bộ album theo điểm của một ảnh. Điểm cao nhất bằng nhau giữa các mã đơn khác nhau thì giữ lại để xem thủ công. Gán tay/confirmation đã có và các lựa chọn “Nhầm” vẫn được giữ. Thứ tự gợi ý tại Media và Album dùng chung cách ưu tiên điểm này.

### Giới hạn bộ media artwork

Mỗi mã đơn (gộp các sub-barcode) được ghép tối đa **5 ảnh và 2 video**; chỉ auto-upload cần ít nhất 1 ảnh + 1 video để upload/Pending Approval. Không áp dụng quota này cho luồng Đóng gói hoặc Upload bổ sung.

Sau khi quét toàn bộ, app xét lại các gán tự động chưa upload. Trong cùng đơn chọn tối đa 5 ảnh/2 video AI tin chắc nhất; file gốc dư vẫn ở album, không đẩy sang đơn khác chỉ để lấp chỗ.

Lựa chọn thủ công và file đã upload/duyệt được giữ. Khi bạn chọn thủ công, app có thể nhường chỗ từ file tự gán chưa upload; nếu bộ thủ công đã đủ, cần bỏ gán file sai trước. Dữ liệu cũ vượt giới hạn không được tự upload nguyên bộ: bỏ chọn file dư.

Artwork có tên/chữ riêng phải khớp đủ chữ của một mẫu mới được tự upload; không tự sửa lỗi 1–2 ký tự của tên, các từ chung như family/home/welcome không tự xác nhận. Ảnh chụp chung nhiều mẫu hợp lệ của cùng artwork được chấp nhận khi đọc đủ từng nội dung.

**Lý do trên từng file (trang Album):** AI đọc được chữ gì, đã so bao nhiêu artwork, khớp đơn nào bao nhiêu % và vì sao chưa gán. Khi chọn artwork để hỏi, mẫu đã khớp chắc (≥ 90%) với một sản phẩm cùng mô tả (ví dụ ảnh của cùng món) được ưu tiên, để video không bị lọc mất.

**Tên lệch đúng 1 chữ:** khi AI khớp từ 90% và một từ (từ 4 chữ cái, không tính số/ngày) chỉ lệch 1 ký tự thì được coi là khớp chữ: được gán, *Khớp hết* và tự động upload như thường. Chỗ lệch vẫn hiện để kiểm tra. Tên khác nhau thật chỉ 1 chữ (Erin/Eric) cũng sẽ lọt.

**Chỉ quét đơn hoàn thiện:** đơn ở tab “QC Lỗi” không được đem so ảnh; app vẫn đọc danh sách đó để mở lại đơn đã upload, khi đơn hoàn thiện lại thì nhận media mới. Đơn thêm tay theo mã vẫn được giữ.

Đơn còn media đã gán được ưu tiên ở đầu trang Media, kể cả khi không còn trong bản danh sách hàng chờ vừa đồng bộ. Đơn giữ lại theo lựa chọn được coi là ngoài hàng chờ tự động; app không tự suy ra trạng thái hiện tại của đơn.

## Khởi động & chạy ngầm

Trong **Cài đặt → Khởi động & chạy ngầm**, bật tùy chọn rồi bấm **Lưu cài đặt chạy nền**:

- **Tiếp tục chạy khi đóng cửa sổ**: nút đóng ẩn cửa sổ; app tiếp tục tải và xử lý media. Mở lại từ biểu tượng tray Windows/menu bar macOS hoặc mở app lần nữa. Chọn **Thoát hẳn** trong menu biểu tượng để dừng app.
- **Khởi động cùng Windows/macOS**: app chạy khi đăng nhập máy. Khi bật cả hai tùy chọn, app khởi động ẩn trong tray/menu bar.

Mặc định cả hai tùy chọn tắt. Chỉ đăng ký hoặc gỡ login item khi lưu lựa chọn; app không tự bật khi khởi chạy. Một instance duy nhất xử lý dữ liệu. Nếu tray lỗi, app vẫn mở cửa sổ và cho phép đóng bình thường.

**Rà soát file còn sót** (nút ở trang Album, chạy tay, có tính phí): so lại mọi file chưa gán với toàn bộ artwork bằng model chọn ở Cài đặt → “Model rà soát” (để trống = model so ảnh). Model khác thì đọc lại chữ trên toàn bộ artwork đang chờ và các file đó (lưu lại, lần sau không trả phí đọc nữa), rồi mới so ảnh. Kết quả lưu như lượt so thường; trả lời “không khớp” không xoá kết quả khớp đã có.
