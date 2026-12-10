# OrenjiNeko v1.2.0

Bản phát hành tập trung vào độ tin cậy của Discord interaction, REST và Gateway, cùng thông tin chẩn đoán khi mạng chậm hoặc bot reconnect.

## Thay đổi so với v1.1.2

### Interaction và slash command

- Tách bước xác nhận interaction (ACK) khỏi thực thi lệnh chậm, với pool riêng cho lệnh thường, AI và autocomplete. Các công việc đang chờ và đang chạy đều được giới hạn; giữ chỗ thực thi trước khi defer để tránh xác nhận rồi bỏ mất công việc.
- Tính ngân sách initial response từ tuổi snowflake và thời gian nằm trong hàng đợi, tối đa khoảng 2,5 giây để chừa biên trước hạn 3 giây của Discord. Công việc hết hạn không được tiếp tục; khi hết chỗ thực thi, bot trả lời riêng tư rằng đang bận nếu còn thời gian.
- Theo dõi vòng đời phản hồi: không gửi lại initial response khi callback timeout hoặc Discord trả `10062`/`40060`; không thực thi lệnh nếu chưa xác nhận thành công.
- Giữ đúng phạm vi công khai/riêng tư của `/ai`, `/ping`, lỗi lệnh và nút duyệt. Lỗi xử lý nút không sửa đè tin nhắn duyệt dùng chung; phản hồi công khai đã defer được hoàn tất trước khi gửi chi tiết lỗi riêng tư.

### Discord REST và HTTP

- Gửi tin nhắn kênh dùng nonce ổn định cùng `enforce_nonce` khi retry, giảm nguy cơ gửi trùng nếu kết nối timeout sau khi Discord đã nhận tin nhắn. Chỉ retry transport tối đa một lần với mã curl `28`/`56`; reaction PUT cũng được retry hữu hạn.
- Áp dụng ngân sách tổng khoảng 25 giây cho gửi tin nhắn, gồm chờ rate limit; phản hồi HTTP 429 rõ ràng được thử tối đa 5 lần trong ngân sách này. Callback dùng deadline riêng; không replay toàn bộ lượt chơi, followup, upload hay POST tuỳ ý.
- Phân biệt lỗi transport libcurl với HTTP status và mã lỗi Discord. Bổ sung các mốc thời gian DNS, TCP, TLS, first byte và tổng thời gian; log endpoint dùng nhãn đã ẩn ID/token.

### Gateway, WebSocket và vận hành

- Bổ sung trường `gateway` trong `/api/status`: số lần kết nối lại, READY/RESUMED, heartbeat, nguyên nhân ngắt kết nối gần nhất và công việc bị bỏ khi hàng đợi đầy. Các trường trạng thái cũ vẫn được giữ.
- Log có thời điểm, shard, attempt, chế độ IDENTIFY/RESUME, close code, lý do retry và backoff để phân biệt Discord chủ động reconnect, heartbeat timeout, lỗi transport, WebSocket Upgrade và REST 429.
- Cải thiện xử lý heartbeat/ACK khi liên tục nhận sự kiện; giới hạn xử lý control frame và thời gian ghi WebSocket để tránh kéo dài deadline vô hạn, đồng thời giữ close code/reason phục vụ chẩn đoán.
- Bổ sung hướng dẫn điều tra reconnect, timeout và giới hạn interaction trong README, cùng kiểm thử hồi quy cho các trường hợp trên.

## Tương thích

- **Không cần migration Supabase khi nâng từ v1.1.2.** Schema, dữ liệu trò chơi và `.env.example` không đổi; giữ nguyên `.env` hiện có.
- Không đổi danh sách slash command hoặc quy tắc nối từ/đếm số.
- Gói `orenjineko-linux-x86_64.tar.gz` dành cho Linux x86_64 với các thư viện như hướng dẫn Debian 12 trong README. Binary nằm ngay ở gốc gói, kèm tài liệu, `.env.example` và `supabase/schema.sql`; **không chứa `.env` thật**.
- Chẩn đoán `gateway` chỉ giữ bộ đếm trong vòng đời tiến trình và mẫu gần nhất, không phải lịch sử đầy đủ. Reconnect do Discord/mạng vẫn có thể xảy ra; retry hữu hạn không thay thế hàng đợi giao tin bền vững.

## Cập nhật từ v1.1.2 trên VPS Debian 12 / PM2

Thực hiện bằng tài khoản đang quản lý PM2. Lệnh bên dưới dùng thư mục `$HOME/orenjineko`, tên tiến trình `orenjineko` và cổng `3000`; thay bằng giá trị triển khai thực tế nếu khác. Tải vào thư mục tạm và kiểm tra SHA-256 **trước khi dừng bot**. Sao lưu binary để có thể quay lại bản cũ; `.env` và dữ liệu Supabase được giữ nguyên.

```bash
(
  set -eu
  cd "$HOME/orenjineko"
  release_url=https://github.com/hakolilim/orenjineko/releases/download/v1.2.0
  download_dir=$(mktemp -d "$PWD/update-v1.2.0.XXXXXX")
  (
    cd "$download_dir"
    curl -fLO "$release_url/orenjineko-linux-x86_64.tar.gz"
    curl -fLO "$release_url/orenjineko-linux-x86_64.tar.gz.sha256"
    sha256sum -c orenjineko-linux-x86_64.tar.gz.sha256
  )
  backup="$PWD/orenjineko.before-v1.2.0.$(date -u +%Y%m%dT%H%M%SZ)"
  cp -p orenjineko "$backup"
  printf 'Binary dự phòng: %s\n' "$backup"
  pm2 stop orenjineko
  tar -xzf "$download_dir/orenjineko-linux-x86_64.tar.gz" -C "$PWD"
  pm2 restart orenjineko
  pm2 logs orenjineko --lines 100 --nostream
)
```

Đợi bot kết nối Discord, rồi kiểm tra:

```bash
curl -fsS http://127.0.0.1:3000/api/status
pm2 status
```

- Xác nhận `"ready": true`; kiểm tra trường `gateway` và log READY/RESUMED. `/health` chỉ xác nhận web server còn hoạt động, không chứng minh Discord đã sẵn sàng.
- Thử `/ping`, autocomplete, một lượt nối từ/đếm số; nếu có bật AI thì thử cả phản hồi công khai và `visible:false`. Kiểm tra nút duyệt trong kênh phù hợp.
- Theo dõi log sau cập nhật: phân biệt `Discord REST transport`, `Discord REST HTTP`, `Discord REST 429` và log Gateway; không chia sẻ `.env`, token hoặc output chứa biến môi trường.
- Chạy `pm2 save` sau khi xác nhận trạng thái ổn định.

**Nhiều shard:** tải và kiểm tra gói trước, dừng tất cả tiến trình liên quan trước khi thay binary dùng chung, rồi khởi động lại đúng từng shard với `SHARD_ID`, `SHARD_COUNT` và cổng cũ. Không chạy song song bản cũ và mới cho cùng một `SHARD_ID`. Kiểm tra `/api/status` và log của từng shard; không đổi `SHARD_COUNT` trong quá trình cập nhật thông thường.

**Quay lại bản cũ nếu cập nhật lỗi:** dừng tiến trình PM2, chép binary dự phòng đã in ở trên về `$HOME/orenjineko/orenjineko`, rồi restart và kiểm tra lại trạng thái. Với nhiều shard, dừng tất cả shard liên quan trước khi khôi phục binary dùng chung. Vì schema không đổi khi nâng từ v1.1.2, không cần rollback database cho lần cập nhật này.

## Tự build từ mã nguồn

Yêu cầu Rust/Cargo 1.88+ và các thư viện hệ thống trong README. Chạy trong bản sao mã nguồn riêng, không dùng thư mục đang chứa binary triển khai:

```bash
git fetch origin --tags
git switch --detach v1.2.0
cargo build --release --locked --offline
```

Sau đó dừng bot, sao lưu và thay binary triển khai bằng `target/release/orenjineko`, giữ nguyên `.env`, rồi khởi động lại và kiểm tra như trên.

## Kiểm tra bản phát hành

- `cargo fmt --check`, Clippy với `-D warnings`, và toàn bộ **92 bài kiểm thử** đều qua; build release thành công với `--locked --offline`.
- Binary được build trên Ubuntu 24.04 x86_64; kiểm tra ABI tĩnh xác nhận toàn bộ 119 symbol động bắt buộc có trong các thư viện Debian 12. Chưa chạy kiểm thử runtime trực tiếp trên Debian 12 hoặc kiểm tra Discord/Supabase thật trong quá trình phát hành; cần thực hiện các bước xác nhận sau triển khai ở trên.

**So sánh mã nguồn:** https://github.com/hakolilim/orenjineko/compare/v1.1.2...v1.2.0
