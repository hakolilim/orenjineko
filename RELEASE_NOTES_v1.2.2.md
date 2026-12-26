# OrenjiNeko v1.2.2

Bản vá sửa ngữ cảnh hội thoại AI: bot đọc lại câu hỏi và câu trả lời công khai từ embed Discord, giúp các lượt hỏi tiếp nối có ngữ cảnh đầy đủ hơn.

**So sánh mã nguồn:** https://github.com/hakolilim/orenjineko/compare/v1.2.1...v1.2.2

## Thay đổi so với v1.2.1

- Khôi phục câu hỏi và câu trả lời AI công khai trước đó từ embed do chính bot gửi, áp dụng cho cả `/ai` và mention bot.
- Sắp xếp ngữ cảnh theo thứ tự thời gian; giữ đúng thứ tự các phần của câu trả lời dài còn nằm trong lịch sử được đọc.
- Với mention, ưu tiên nội dung tin nhắn gốc khi tin đó còn trong lịch sử; chỉ khôi phục câu hỏi từ embed khi thiếu nội dung gốc, tránh lặp câu hỏi.
- Không đưa phản hồi riêng tư (`visible:false`), embed đang streaming, câu trả lời rỗng hoặc chưa hoàn tất vào ngữ cảnh. Không nhận embed từ tài khoản khác hay embed không phải câu trả lời AI của bot làm hội thoại AI.
- Giữ nguyên giới hạn tối đa **10 tin nhắn trước câu hỏi hiện tại** và **4 URL ảnh mới nhất, không trùng, trong lịch sử đó**. Không khôi phục các phần đã nằm ngoài 10 tin nhắn; đây không phải bộ nhớ hội thoại dài hạn.
- Bổ sung kiểm thử hồi quy cho việc khôi phục lịch sử công khai, câu trả lời nhiều phần, tránh lặp câu hỏi mention và loại trừ phản hồi riêng tư/chưa hoàn tất. Cập nhật README và dọn release note v1.2.0 lỗi thời.

## Tương thích và quyền riêng tư

- Nâng từ **v1.2.1 không cần migration Supabase**, không có biến môi trường hay slash command mới; giữ nguyên `.env` hiện có.
- Không thay đổi luật nối từ/đếm số, cơ chế sharding hoặc hàng đợi mention AI.
- Câu hỏi và câu trả lời AI công khai trước đó có thể được gửi tới nhà cung cấp AI trong ngữ cảnh. `visible:false` chỉ giới hạn người thấy phản hồi hiện tại trên Discord; bản thân lượt hỏi đó vẫn gửi câu hỏi và ngữ cảnh tới provider, nhưng phản hồi riêng tư không được dùng làm ngữ cảnh cho lượt sau.
- Không đưa dữ liệu nhạy cảm hoặc nội dung không có quyền chia sẻ vào câu hỏi và lịch sử kênh.
- Gói `orenjineko-linux-x86_64.tar.gz` dành cho Linux x86_64, cần libcurl 4, OpenSSL 3, Cairo, font DejaVu Sans và chứng chỉ CA. Gói chứa binary ở thư mục gốc, README, tài liệu chính sách, release note, `.env.example` và `supabase/schema.sql`; **không chứa `.env` thật hoặc khoá bí mật**.
- Hướng dẫn cài mới và quyền Discord: [README](README.md#cài-đặt-và-chạy). Các URL tải cố định dưới đây chỉ hoạt động sau khi release và asset đã được đăng.

## Cập nhật từ v1.2.1 với PM2

Dùng tài khoản đang quản lý PM2. Ví dụ dùng `$HOME/orenjineko`, tiến trình `orenjineko`, cổng `3000`; thay bằng giá trị triển khai thực tế nếu khác. **Tải, kiểm tra SHA-256 và giải nén thử trước khi dừng bot.** Không chạy bản cũ và bản mới đồng thời cho cùng shard.

```bash
(
  set -eu
  cd "$HOME/orenjineko"
  release_url=https://github.com/hakolilim/orenjineko/releases/download/v1.2.2
  download_dir=$(mktemp -d "$PWD/update-v1.2.2.XXXXXX")
  (
    cd "$download_dir"
    curl -fLO "$release_url/orenjineko-linux-x86_64.tar.gz"
    curl -fLO "$release_url/orenjineko-linux-x86_64.tar.gz.sha256"
    sha256sum -c orenjineko-linux-x86_64.tar.gz.sha256
    mkdir unpacked
    tar -xzf orenjineko-linux-x86_64.tar.gz -C unpacked
    test -x unpacked/orenjineko
    test ! -e unpacked/.env
  )
  backup="$PWD/orenjineko.before-v1.2.2.$(date -u +%Y%m%dT%H%M%SZ)"
  cp -p orenjineko "$backup"
  printf 'Binary dự phòng (giữ đường dẫn này để rollback): %s\n' "$backup"
  pm2 stop orenjineko
  cp -a "$download_dir/unpacked/." "$PWD/"
  pm2 restart orenjineko
  pm2 logs orenjineko --lines 100 --nostream
)
```

`.env` không bị ghi đè và dữ liệu trò chơi vẫn nằm trong Supabase. Nếu thay binary hoặc restart thất bại, thực hiện rollback bên dưới thay vì khởi chạy thêm instance mới.

### Nhiều shard

Tải, kiểm tra checksum và giải nén một lần như trên. Dừng **tất cả** tiến trình dùng chung binary trước khi chép gói, sau đó restart từng shard với tên PM2, `SHARD_ID`, `SHARD_COUNT` và cổng hiện có. Không đổi `SHARD_COUNT` trong lần cập nhật này. Ví dụ khi đã có đúng ba tiến trình `orenjineko-0`, `orenjineko-1`, `orenjineko-2`, thay hai lệnh stop/restart trong đoạn trên bằng:

```bash
pm2 stop orenjineko-0 orenjineko-1 orenjineko-2
# Chép gói đã kiểm tra khi cả ba shard đều đã dừng.
pm2 restart orenjineko-0 orenjineko-1 orenjineko-2
```

Đây là restart các tiến trình đã tồn tại, không phải lệnh tạo shard mới. Kiểm tra API/log của từng shard trên cổng tương ứng (`3000 + SHARD_ID` nếu `PORT` để trống).

## Kiểm tra sau deploy

```bash
curl -fsS http://127.0.0.1:3000/api/status
pm2 status
pm2 logs orenjineko --lines 100 --nostream
```

- Đợi API trả `"ready": true`; kiểm tra log READY/RESUMED và trường `gateway`. `/health` chỉ xác nhận web server hoạt động, không chứng minh Discord đã sẵn sàng.
- Thử `/ping`, một lượt nối từ/đếm số và các chức năng thường dùng.
- Nếu bật AI: hỏi công khai bằng `/ai`, sau đó hỏi tiếp dựa trên câu trả lời trước; thử tương tự bằng mention thật trong kênh test. Kiểm tra câu trả lời nhiều phần trong phạm vi lịch sử 10 tin nhắn.
- Thử `/ai visible:false`, xác nhận phản hồi vẫn riêng tư và không được dùng làm ngữ cảnh cho lượt sau. Không dùng dữ liệu nhạy cảm trong thử nghiệm.
- Với nhiều shard, kiểm tra từng tiến trình/cổng. Chạy `pm2 save` sau khi xác nhận trạng thái ổn định.

## Rollback về v1.2.1

Không cần rollback database vì schema không đổi. Dùng **đường dẫn binary dự phòng đã in khi cập nhật**, không xoá `.env` hoặc dữ liệu Supabase:

```bash
# Thay đường dẫn ví dụ bên dưới bằng file backup thực tế.
backup="$HOME/orenjineko/orenjineko.before-v1.2.2.<timestamp>"
test -f "$backup" && (
  set -eu
  pm2 stop orenjineko
  cp -p "$backup" "$HOME/orenjineko/orenjineko"
  pm2 restart orenjineko
  pm2 logs orenjineko --lines 100 --nostream
)
```

Với nhiều shard, dừng tất cả shard trước khi khôi phục binary dùng chung, rồi restart từng shard với cấu hình cũ. Sau rollback, `/ai` và mention vẫn hoạt động nhưng bản sửa khôi phục ngữ cảnh từ embed không còn.

## Tự build từ mã nguồn

Yêu cầu Rust/Cargo 1.88+ và các thư viện hệ thống trong README. Dùng bản sao mã nguồn riêng, không dùng thư mục đang chứa binary triển khai:

```bash
git clone https://github.com/hakolilim/orenjineko.git orenjineko-src
cd orenjineko-src
git fetch origin --tags
git switch --detach v1.2.2
cargo build --release --locked --offline
```

Binary nằm ở `target/release/orenjineko`. Build xong mới dừng bot, sao lưu và thay binary triển khai; giữ nguyên `.env`, không chạy hai instance của cùng shard để thử cập nhật.

## Xác minh bản phát hành

- `cargo fmt --check`: đạt.
- `cargo clippy --locked --offline --all-targets -- -D warnings`: đạt.
- `cargo test --locked --offline`: **102 bài kiểm thử đạt, 0 thất bại** (v1.2.1 có 99 bài).
- `cargo build --release --locked --offline`: thành công với Rust/Cargo 1.100.0 trên Ubuntu 24.04 x86_64; binary liên kết động tới các thư viện hệ thống.
- Chưa kiểm thử runtime trực tiếp trên Debian 12, deploy lên VPS hoặc gọi Discord/Supabase/provider AI thật trong quá trình chuẩn bị release. Cần thực hiện checklist sau deploy trên môi trường vận hành; build/test local không thay thế bước này.
